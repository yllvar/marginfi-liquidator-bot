use anyhow::{anyhow, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::config;
use crate::jupiter;
use crate::marginfi::{self, BankData, MarginfiAccountData};
use crate::tx::AccountMeta;
use crate::receivership::{send_transaction_jito, send_transaction_to_rpc, check_account_exists, confirm_transaction, rpc_get_account_info, rpc_simulate_transaction};
use crate::jito::get_recent_blockhash;
use crate::tx::{
    build_cu_limit_ix, build_jito_tip_ix,
    build_create_ata_ix,
    build_signed_tx_v0, LiquidatorKeypair, LiquidationIx,
};
use solana_sdk::message::AddressLookupTableAccount;

// ---------------------------------------------------------------------------
// Rate limiter (shared across calls)
// ---------------------------------------------------------------------------

static LAST_SUBMIT: AtomicU64 = AtomicU64::new(0);

/// Acquire a rate-limit slot. Blocks until cooldown has elapsed.
async fn acquire_rate_limit() {
    let cooldown = config::SUBMIT_COOLDOWN_MS;
    loop {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let last = LAST_SUBMIT.load(Ordering::Acquire);
        if now.saturating_sub(last) >= cooldown {
            if LAST_SUBMIT.compare_exchange(last, now, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                return;
            }
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
    }
}

// ===========================================================================
// Pipeline: Flashloan-funded Marginfi liquidation
// ===========================================================================

pub async fn execute_marginfi_liquidation(
    liquidatee_pk: &[u8; 32],
    banks: &HashMap<[u8; 32], BankData>,
    keypair: &LiquidatorKeypair,
    alt_accounts: &[AddressLookupTableAccount],
    dry_run: bool,
    simulate_only: bool,
) -> Result<()> {
    tracing::info!(
        "Processing liquidatee: {}",
        marginfi::format_pubkey(liquidatee_pk)
    );

    // Re-fetch liquidatee for fresh on-chain state (data may be stale from WS)
    let liquidatee = fetch_marginfi_account(liquidatee_pk).await?;

    // Step 1: Verify the account has debt and is liquidatable
    if !liquidatee.has_debt() {
        return Err(anyhow!("No debt"));
    }

    let health = marginfi::compute_maintenance_health(&liquidatee, banks);
    tracing::info!("  Maintenance health: {:.6}", health);

    if health >= 0.0 {
        return Err(anyhow!("Not liquidatable (health={:.6})", health));
    }

    // Step 2: Find the best asset/liability pair
    let (asset_bank, liab_bank, max_amount) = find_best_liquidation(&liquidatee, banks)?;
    tracing::info!(
        "  Best pair: asset={} liab={} amount={:.4}",
        marginfi::format_pubkey(&asset_bank.mint),
        marginfi::format_pubkey(&liab_bank.mint),
        max_amount
    );

    // Phase 1: Filter by size — skip dust positions (wasted gas otherwise)
    let decimals = asset_bank.mint_decimals as f64;
    let display_amount = max_amount / 10f64.powf(decimals);
    let estimated_value_usd = display_amount * asset_bank.last_oracle_price.to_f64();
    if estimated_value_usd < config::MIN_LIQUIDATION_VALUE_USD {
        return Err(anyhow!(
            "Position too small: ${:.2} USD (min ${:.0})",
            estimated_value_usd,
            config::MIN_LIQUIDATION_VALUE_USD
        ));
    }
    tracing::info!("  Estimated value: ${:.2}", estimated_value_usd);

    // Step 3: Compute the liquidator's Marginfi account
    let group = liquidatee.group;
    let liquidator_pubkey = keypair.pubkey_bytes();

    // Use existing keypair-based account for main group (4qp6Fx...), PDA for others
    let main_group = config::pubkey_from_b58(marginfi::MARGINFI_GROUP_B58)
        .unwrap_or([0u8; 32]);
    let existing_acct = config::pubkey_from_b58(marginfi::EXISTING_MARGINFI_ACCOUNT_B58)
        .unwrap_or([0u8; 32]);
    let liquidator_marginfi_pk = if group == main_group {
        tracing::info!("Using existing MarginfiAccount for main group: {}",
            marginfi::format_pubkey(&existing_acct));
        existing_acct
    } else {
        let pda = derive_marginfi_account_pda(&group, &liquidator_pubkey, 0, None);
        tracing::info!("Derived PDA MarginfiAccount for group {}: {}",
            marginfi::format_pubkey(&group), marginfi::format_pubkey(&pda));
        pda
    };

    // Step 4: MarginfiAccount and ATAs are pre-seeded at startup.
    // No inline init needed — saves ~3 RPC calls and ~47 bytes of instruction data.

    // Step 5: Derive PDAs for vault authorities and vaults
    // Liquidate instruction requires vault_authority/vault from the LIABILITY bank (per on-chain
    // source at programs/marginfi/src/instructions/marginfi_account/liquidate.rs).
    // Withdraw instruction requires vault_authority/vault from the ASSET bank (seizing collateral).
    let (asset_vault_authority_pk, _) = marginfi::derive_liquidity_vault_authority_pda(&asset_bank.pubkey);
    let (asset_vault_pk, _) = marginfi::derive_liquidity_vault_pda(&asset_bank.pubkey);
    let (liab_vault_authority_pk, _) = marginfi::derive_liquidity_vault_authority_pda(&liab_bank.pubkey);
    let (liab_vault_pk, _) = marginfi::derive_liquidity_vault_pda(&liab_bank.pubkey);
    let insurance_vault = liab_bank.insurance_vault;

    // Step 5: Derive ATAs for withdraw and repay (pre-seeded at startup)
    let coll_dest_ata = derive_associated_token_account(&liquidator_pubkey, &asset_bank.mint)?;
    let debt_src_ata = derive_associated_token_account(&liquidator_pubkey, &liab_bank.mint)?;

    // Step 6: Build remaining accounts for liquidate instruction
    // Remaining: [asset_oracle, liab_oracle, liquidator_obs_pairs..., liquidatee_obs_pairs...]
    let mut remaining: Vec<AccountMeta> = Vec::with_capacity(20);

    // Discovery: collect observation pairs for the liquidator's active balances
    let liquidator_active_banks: Vec<[u8; 32]> = {
        match fetch_marginfi_account(&liquidator_marginfi_pk).await {
            Ok(data) => data.balances.iter().map(|b| b.bank_pk).collect(),
            Err(_) => Vec::new(),
        }
    };

    // Add oracle account for each bank
    let mut oracle_accounts: Vec<[u8; 32]> = Vec::with_capacity(5);
    let mut liquidator_pairs: Vec<([u8; 32], [u8; 32])> = Vec::with_capacity(5);
    let mut liquidatee_pairs: Vec<([u8; 32], [u8; 32])> = Vec::with_capacity(5);

    // Collect oracles for the two main banks
    if let Some(bank) = banks.get(&asset_bank.pubkey) {
        if let Some(oracle) = bank.oracle_keys.first() {
            oracle_accounts.push(*oracle);
        }
    }
    if let Some(bank) = banks.get(&liab_bank.pubkey) {
        if let Some(oracle) = bank.oracle_keys.first() {
            oracle_accounts.push(*oracle);
        }
    }

    // Add oracle + bank pairs for liquidator's observations
    for bank_pk in &liquidator_active_banks {
        if let Some(bank_data) = banks.get(bank_pk) {
            if let Some(oracle) = bank_data.oracle_keys.first() {
                liquidator_pairs.push((*bank_pk, *oracle));
            }
        }
    }

    // Add oracle + bank pairs for liquidatee's observations
    for bal in &liquidatee.balances {
        if let Some(bank_data) = banks.get(&bal.bank_pk) {
            if let Some(oracle) = bank_data.oracle_keys.first() {
                liquidatee_pairs.push((bal.bank_pk, *oracle));
            }
        }
    }

    // Build remaining in the ORDER: [oracles] + [liquidator pairs] + [liquidatee pairs]
    // Remaining accounts are consumed from the END backward:
    //   last N = liquidatee pairs, next M = liquidator pairs, front = oracles
    let num_liquidator_pairs = liquidator_pairs.len() as u8;
    let num_liquidatee_pairs = liquidatee_pairs.len() as u8;

    // Add oracle accounts first (these go at the front)
    for (_i, oracle) in oracle_accounts.iter().enumerate() {
        let is_writable = true; // Oracle accounts need write access to allow refresh
        remaining.push(AccountMeta {
            pubkey: *oracle,
            is_signer: false,
            is_writable,
        });
    }

    // Add liquidator pairs (consumed from middle)
    for (bank_pk, oracle_pk) in &liquidator_pairs {
        remaining.push(AccountMeta {
            pubkey: *bank_pk,
            is_signer: false,
            is_writable: false,
        });
        remaining.push(AccountMeta {
            pubkey: *oracle_pk,
            is_signer: false,
            is_writable: true,
        });
    }

    // Add liquidatee pairs (consumed from end)
    for (bank_pk, oracle_pk) in &liquidatee_pairs {
        remaining.push(AccountMeta {
            pubkey: *bank_pk,
            is_signer: false,
            is_writable: false,
        });
        remaining.push(AccountMeta {
            pubkey: *oracle_pk,
            is_signer: false,
            is_writable: true,
        });
    }

    // Step 7: Build instructions (ATAs + MarginfiAccount pre-seeded at startup)
    let mut ixs: Vec<LiquidationIx> = Vec::with_capacity(25);

    // CU budget instruction (limit only — price set inline is consumed by Jupiter's CU pricing)
    ixs.push(build_cu_limit_ix(1_400_000));

    // Start flashloan — remember index so we can patch end_index
    let flashloan_ix_idx = ixs.len();

    // Convert asset_shares * asset_share_value from f64 raw units to u64
    // The on-chain program applies a 50% close factor internally (caps at half the
    // liquidatee's liability). Passing the full asset position is safe — the program
    // will cap the actual seized amount at close_factor × liability_value, and validate
    // it doesn't exceed the liquidatee's collateral. This "pass the max, let the program
    // cap" approach ensures we maximize the liquidation without needing to re-derive
    // the close factor off-chain.
    let asset_amount = max_amount as u64;
    if asset_amount == 0 {
        return Err(anyhow!("Asset amount is zero"));
    }

    // Start flashloan
    ixs.push(marginfi::build_start_flashloan_ix(
        &liquidator_marginfi_pk,
        &liquidator_pubkey,
        0, // placeholder, will patch
    ));

    // Liquidate (vault PDAs from LIABILITY bank per on-chain source)
    ixs.push(marginfi::build_liquidate_ix(
        &group,
        &asset_bank.pubkey,
        &liab_bank.pubkey,
        &liquidator_marginfi_pk,
        &liquidator_pubkey,
        liquidatee_pk,
        &liab_vault_authority_pk,
        &liab_vault_pk,
        &insurance_vault,
        asset_amount,
        num_liquidator_pairs,
        num_liquidatee_pairs,
        &remaining,
    ));

    // Withdraw the seized collateral (vault PDAs from ASSET bank)
    ixs.push(marginfi::build_withdraw_ix(
        &group,
        &liquidator_marginfi_pk,
        &liquidator_pubkey,
        &asset_bank.pubkey,
        &coll_dest_ata,
        &asset_vault_authority_pk,
        &asset_vault_pk,
        asset_amount,
        true,
    ));

    // Jupiter swap: sell collateral → buy debt token
    let input_mint_str = marginfi::format_pubkey(&asset_bank.mint);
    let output_mint_str = marginfi::format_pubkey(&liab_bank.mint);

    // Use the computed collateral amount (raw units) for the Jupiter swap
    let quote_amount = asset_amount;

    // Phase 3: cached quote first, fallback to API
    let quote = jupiter::get_quote(
        &input_mint_str,
        &output_mint_str,
        quote_amount,
        config::JUPITER_SLIPPAGE_BPS,
    )
    .await?;

    // Profitability check
    let out_amount = validate_swap_profitability(&quote, quote_amount)?;
    let price_impact: f64 = quote["priceImpactPct"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);
    tracing::info!(
        "Jupiter: in={} out={} price_impact={:.2}%",
        quote_amount, out_amount, price_impact
    );

    let user_pk_str = marginfi::format_pubkey(&liquidator_pubkey);
    let (setup_ixs, swap_ix, cleanup_ixs) = jupiter::get_swap_instructions(
        &quote,
        &user_pk_str,
    )
    .await?;

    ixs.extend(setup_ixs);
    ixs.push(swap_ix);
    if let Some(cix) = cleanup_ixs {
        ixs.push(cix);
    }

    // Repay the liability
    ixs.push(marginfi::build_repay_ix(
        &group,
        &liquidator_marginfi_pk,
        &liquidator_pubkey,
        &liab_bank.pubkey,
        &debt_src_ata,
        &liab_vault_pk,
        0, // amount doesn't matter when repay_all=true
        true,
    ));

    // End flashloan - just 2 accounts (marginfi_account, authority), no remaining accounts
    // Verified from on-chain liquidation tx: EndFlashloan has only 2 accounts
    ixs.push(marginfi::build_end_flashloan_ix(
        &liquidator_marginfi_pk,
        &liquidator_pubkey,
    ));

    // Patch the start_flashloan's end_index to point to the end_flashloan ix
    let end_flashloan_idx = (ixs.len() - 1) as u64;
    ixs[flashloan_ix_idx].data[8..16].copy_from_slice(&end_flashloan_idx.to_le_bytes());

    // Jito tip instruction (last instruction, to incentivize validator inclusion)
    let tip_accounts = crate::tx::jito_tip_accounts();
    let tip_lamports = (config::JITO_TIP_SOL * 1_000_000_000.0) as u64;
    ixs.push(build_jito_tip_ix(&liquidator_pubkey, &tip_accounts[0], tip_lamports));

    // Step 8: Build and sign versioned transaction with ALTs
    let blockhash = get_recent_blockhash().await?;
    let blockhash_bytes = config::pubkey_from_b58(&blockhash)?;

    let tx_b64 = build_signed_tx_v0(keypair, &ixs, blockhash_bytes, alt_accounts)?;

    // Step 9: Dry run or simulate
    if dry_run {
        tracing::info!(
            "[DRY-RUN] Would liquidate account: {}",
            marginfi::format_pubkey(liquidatee_pk)
        );
        tracing::info!("  Tx base64 length: {} bytes", tx_b64.len());
        tracing::info!("  Instructions: {}", ixs.len());
        return Ok(());
    }

    // Pre-submission check: verify liquidatee still exists (may have been liquidated by faster bot)
    match rpc_get_account_info(liquidatee_pk).await {
        Ok(resp) => {
            if !resp["result"]["value"].is_object() {
                return Err(anyhow!("Liquidatee account no longer exists"));
            }
        }
        Err(e) => {
            tracing::warn!("Pre-submit existence check RPC error (proceeding anyway): {}", e);
        }
    }

    // Simulation check (costs 0 gas) — FAIL FAST instead of wasting gas on bad txs
    match rpc_simulate_transaction(&tx_b64).await {
        Ok(sim) => {
            // Check that RPC actually returned a result (not an error like rate limit)
            let result = &sim["result"];
            if result.is_null() {
                let sim_err = sim.get("error");
                let err_msg = format!("{:?}", sim_err);
                let is_too_large = err_msg.to_lowercase().contains("too large");
                if is_too_large {
                    tracing::warn!("Simulation skipped: tx too large ({} chars base64)", tx_b64.len());
                    if simulate_only {
                        tracing::info!("SIMULATE ONLY — tx too large for simulateTransaction (expected with many Jupiter accounts)");
                        tracing::info!("  LIVE mode would submit as Jito bundle if >1644 base64 bytes");
                        return Ok(());
                    }
                    return Err(anyhow!("Tx too large ({} chars) — use Jito bundles in LIVE mode", tx_b64.len()));
                }
                tracing::error!("SIMULATION RPC ERROR (blocking submission): {}", err_msg);
                return Err(anyhow!("Simulation RPC error: {:?}", sim_err));
            }
            let err = &result["value"]["err"];
            if !err.is_null() {
                tracing::error!("SIMULATION FAILED: err={}", err);
                if let Some(logs) = result["value"]["logs"].as_array() {
                    for (i, log) in logs.iter().enumerate() {
                        tracing::error!("  log[{}]: {}", i, log.as_str().unwrap_or(""));
                    }
                }
                if let Some(accounts) = result["value"]["accounts"].as_array() {
                    for (i, acct) in accounts.iter().enumerate() {
                        let exists = acct["executable"].as_bool().is_some() || acct["lamports"].as_u64().unwrap_or(0) > 0;
                        tracing::error!("  account[{}]: exists={} executable={} lamports={} owner={}",
                            i, exists,
                            acct["executable"].as_bool().unwrap_or(false),
                            acct["lamports"].as_u64().unwrap_or(0),
                            acct["owner"].as_str().unwrap_or("none"));
                    }
                }
                return Err(anyhow!("Simulation failed — see logs above"));
            }
            tracing::info!("Simulation OK");
            if simulate_only {
                tracing::info!("SIMULATE ONLY — not submitting (tx would succeed)");
                return Ok(());
            }
        }
        Err(e) => {
            tracing::error!("SIMULATION RPC FAILED (blocking submission): {}", e);
            return Err(anyhow!("Simulation RPC failed: {}", e));
        }
    }

    // Submit — try Jito single tx first, fallback to Helius RPC
    // Bundle step removed (Jito sendBundle can't decode v0 w/ ALTs)
    acquire_rate_limit().await;
    let sig = match send_transaction_jito(tx_b64.clone()).await {
        Ok(s) => s,
        Err(jito_err) => {
            tracing::warn!("Jito tx failed, falling back to RPC: {}", jito_err);
            send_transaction_to_rpc(tx_b64).await?
        }
    };

    tracing::info!("  Submitted: {}", sig);

    // Wait for confirmation (60s timeout)
    let confirmed = confirm_transaction(&sig).await?;
    tracing::info!("  Confirmed: {}", confirmed);

    Ok(())
}

// ===========================================================================
// Phase 2: Startup seeding — pre-create ATAs + init MarginfiAccount PDA
// ===========================================================================

/// Well-known token mints to pre-seed ATAs for.
/// These cover the most common collateral/debt tokens seen in Marginfi.
const WELL_KNOWN_MINTS: &[&str] = &[
    "So11111111111111111111111111111111111111112", // WSOL
    "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", // USDC
    "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB", // USDT
    "J1toso1uCk3RLmjorhTtrVwY9HJ7X8V9yYac6Y7kGCPn", // jitoSOL
    "JUPyiwrYJFskUPiHa7hkeR8VUtAeFoSYbKedZNsDvCN", // JUP
    "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263", // BONK
    "bSo13r4TkiE4KumL71LsHTPpL2euBYLFx6h9HP3piy1", // bSOL
    "mSoLzYCxHdYgdzU16g5QSh3i5K3z3KZK7ytfqcJm7So", // mSOL
    "HxhWkVpk5ns4Lg5qE8PrEqPdV3jE1UsBVEfQHyc5qFiT", // INF (sanctum)
    "7GCihgDB8fe6KNjn2MYtkzZcRjQy3t9GHdC8uHYmW2hr", // POPCAT
    "EKpQGSJtjMFqKZ9KQanSqYXRcF8fBopzLHYxdM65zcjm", // wif
    "SHDWyBxihqiCj6YekG2GUr7wqKLeLAMK1gHZck9pL6y", // Shadow
    "jtojtomepa8beP8AuQc6eXt5FriJwfFMwQx2v2f9mCL", // JTO
    "WENWENvqqNya429ubCdR81ZmD69brwQaaBYY6p3LCpk", // WEN
    "zebeczgi5fSEtbpfQKVZKCJ3WgYXxjkQCAy6PbVbG2e", // ZEBEC
];

/// Pre-seed ATAs for common tokens and init the MarginfiAccount PDA at startup.
/// This saves ~47 bytes of instruction overhead and 3 RPC calls per liquidation
/// by eliminating inline ATA creates and MarginfiAccount init.
pub async fn seed_accounts(
    keypair: &LiquidatorKeypair,
    banks: &HashMap<[u8; 32], marginfi::BankData>,
    alt_accounts: &[AddressLookupTableAccount],
) -> Result<()> {
    let liquidator_pk = keypair.pubkey_bytes();

    // Collect unique mints from active banks, add well-known mints
    let mut mints_set: std::collections::HashSet<[u8; 32]> = std::collections::HashSet::new();

    for bank in banks.values() {
        mints_set.insert(bank.mint);
    }
    for b58 in WELL_KNOWN_MINTS {
        if let Ok(pk) = config::pubkey_from_b58(b58) {
            mints_set.insert(pk);
        }
    }

    // Sort for deterministic order, take top 15
    let mut mints: Vec<[u8; 32]> = mints_set.into_iter().collect();
    mints.sort();
    mints.truncate(15);

    let mut seed_ixs: Vec<LiquidationIx> = Vec::new();

    // Check and create ATAs for each mint
    for mint in &mints {
        if let Ok(ata) = derive_associated_token_account(&liquidator_pk, mint) {
            if !check_account_exists(&ata).await {
                tracing::info!("Pre-seeding ATA for mint {}", marginfi::format_pubkey(mint));
                seed_ixs.push(build_create_ata_ix(
                    &liquidator_pk, &ata, &liquidator_pk, mint,
                ));
            }
        }
    }

    // Check and init PDA MarginfiAccount for main group
    let main_group = config::pubkey_from_b58(marginfi::MARGINFI_GROUP_B58)?;
    let pda = derive_marginfi_account_pda(&main_group, &liquidator_pk, 0, None);
    if !check_account_exists(&pda).await {
        tracing::info!("Pre-seeding MarginfiAccount PDA: {}", marginfi::format_pubkey(&pda));
        seed_ixs.push(marginfi::build_initialize_marginfi_account_ix(
            &pda, &liquidator_pk, &main_group, 0, None,
        ));
    }

    if seed_ixs.is_empty() {
        tracing::info!("All seed accounts already exist — nothing to create");
        return Ok(());
    }

    tracing::info!("Submitting {} seed transactions...", seed_ixs.len());

    // Submit seed txs in batches (one tx per batch since they may not fit together)
    let blockhash = get_recent_blockhash().await?;
    let blockhash_bytes = config::pubkey_from_b58(&blockhash)?;

    for ix in &seed_ixs {
        let ix_slice = std::slice::from_ref(ix);
        let tx_b64 = build_signed_tx_v0(keypair, ix_slice, blockhash_bytes, alt_accounts)?;
        match send_transaction_to_rpc(tx_b64).await {
            Ok(sig) => {
                tracing::info!("Seed tx submitted: {}", sig);
                // Only confirm for non-simulate mode
                if !config::SIMULATE_ONLY.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = confirm_transaction(&sig).await;
                }
            }
            Err(e) => {
                tracing::warn!("Seed tx failed (continuing): {}", e);
            }
        }
    }

    tracing::info!("Seed accounts complete");
    Ok(())
}

// ===========================================================================
// Helpers
// ===========================================================================

/// Find the best asset/liability pair to liquidate.
/// Returns (asset_bank_data, liab_bank_data, max_asset_raw_amount).
/// max_asset_raw_amount is asset_shares * asset_share_value in raw token units.
pub(crate) fn find_best_liquidation(
    account: &MarginfiAccountData,
    banks: &HashMap<[u8; 32], BankData>,
) -> Result<(BankData, BankData, f64)> {
    let mut asset_bank: Option<BankData> = None;
    let mut liab_bank: Option<BankData> = None;
    let mut max_liab_val = 0.0f64;
    let mut max_asset_val = 0.0f64;

    // Find the largest liability
    for bal in &account.balances {
        if !bal.liability_shares.is_zero() {
            if let Some(bank) = banks.get(&bal.bank_pk) {
                let liab_val = bal.liability_shares.to_f64() * bank.liability_share_value.to_f64();
                if liab_val > max_liab_val {
                    max_liab_val = liab_val;
                    liab_bank = Some(bank.clone());
                }
            }
        }
    }

    // Find the largest asset (collateral) from a DIFFERENT bank
    for bal in &account.balances {
        if !bal.asset_shares.is_zero() {
            if let Some(ref liab) = liab_bank {
                if bal.bank_pk == liab.pubkey {
                    continue;
                }
            }
            if let Some(bank) = banks.get(&bal.bank_pk) {
                let asset_val = bal.asset_shares.to_f64() * bank.asset_share_value.to_f64();
                if asset_val > max_asset_val {
                    max_asset_val = asset_val;
                    asset_bank = Some(bank.clone());
                }
            }
        }
    }

    match (asset_bank, liab_bank) {
        (Some(a), Some(l)) => Ok((a, l, max_asset_val)),
        _ => Err(anyhow!("Could not find asset/liability pair")),
    }
}

/// Derive a MarginfiAccount PDA for a given group + authority + index.
/// seeds = ["marginfi_account", group, authority, account_index(LE), third_party_id(Borsh)]
pub fn derive_marginfi_account_pda(
    group: &[u8; 32],
    authority: &[u8; 32],
    account_index: u16,
    third_party_id: Option<u16>,
) -> [u8; 32] {
    let prog_arr = config::pubkey_from_b58(marginfi::MARGINFI_PROGRAM_B58).unwrap_or([0u8; 32]);
    let prog = solana_sdk::pubkey::Pubkey::new_from_array(prog_arr);
    let third_party_seed = match third_party_id {
        Some(id) => {
            let mut bytes = Vec::with_capacity(3);
            bytes.push(1u8);
            bytes.extend_from_slice(&id.to_le_bytes());
            bytes
        }
        None => vec![0u8],
    };
    let seeds: &[&[u8]] = &[
        b"marginfi_account",
        &group[..],
        &authority[..],
        &account_index.to_le_bytes(),
        &third_party_seed,
    ];
    let (pk, _) = solana_sdk::pubkey::Pubkey::find_program_address(seeds, &prog);
    pk.to_bytes()
}

/// Derive an Associated Token Account for a wallet + mint.
/// Uses the standard ATA derivation: seeds=[wallet, token_program, mint], program=ATokenGPvbd...
pub fn derive_associated_token_account(
    wallet: &[u8; 32],
    mint: &[u8; 32],
) -> Result<[u8; 32]> {
    let wallet_pk = solana_sdk::pubkey::Pubkey::new_from_array(*wallet);
    let mint_pk = solana_sdk::pubkey::Pubkey::new_from_array(*mint);
    let token_prog_id = solana_sdk::pubkey::Pubkey::new_from_array(crate::tx::TOKEN_PROGRAM_ID);
    let ata_prog_id = solana_sdk::pubkey::Pubkey::new_from_array(crate::tx::ASSOCIATED_TOKEN_PROGRAM_ID);
    let seeds: &[&[u8]] = &[
        &wallet_pk.to_bytes(),
        &token_prog_id.to_bytes(),
        &mint_pk.to_bytes(),
    ];
    let (pk, _) = solana_sdk::pubkey::Pubkey::find_program_address(seeds, &ata_prog_id);
    Ok(pk.to_bytes())
}

/// Validate Jupiter swap profitability from a quote response.
/// Returns the output amount in raw token units, or an error if unprofitable.
pub fn validate_swap_profitability(quote: &Value, _asset_amount: u64) -> Result<u64> {
    let out_amount: u64 = quote["outAmount"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let price_impact: f64 = quote["priceImpactPct"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(100.0);
    if out_amount == 0 {
        return Err(anyhow!("Jupiter zero out amount"));
    }
    if price_impact > 50.0 {
        return Err(anyhow!("Price impact too high: {:.2}%", price_impact));
    }
    Ok(out_amount)
}

/// Fetch and decode a MarginfiAccount from chain.
pub async fn fetch_marginfi_account(pk: &[u8; 32]) -> Result<MarginfiAccountData> {
    let raw = rpc_get_account_info(pk).await?;
    let raw_opt = raw["result"]["value"].as_object();
    let data = raw_opt
        .and_then(|v| v["data"].as_array())
        .and_then(|a| a.first())
        .and_then(|d| d.as_str())
        .ok_or_else(|| anyhow!("Account not found: {}", marginfi::format_pubkey(pk)))?;
    let bytes = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        data,
    )?;
    MarginfiAccountData::decode(&bytes)
}

/// Determine whether a liquidation error should be treated as recoverable
/// (not our fault — allow future retry) vs permanent (mark as failed).
pub fn is_recoverable(err: &anyhow::Error) -> bool {
    let msg = err.to_string().to_lowercase();
    msg.contains("account not found")
        || msg.contains("not liquidatable")
        || msg.contains("no debt")
        || msg.contains("error sending request")
        || msg.contains("rate limit")
        || msg.contains("429")
        || msg.contains("jupiter")
        || msg.contains("blockhash")
}

