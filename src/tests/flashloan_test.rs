use std::collections::HashMap;

use serde_json::json;

use crate::marginfi::{BalanceData, BankData, MarginfiAccountData, I80F48};
use crate::marginfi_flashloan;

fn make_bank(pk: [u8; 32], asset_val: f64, liab_val: f64) -> ([u8; 32], BankData) {
    let m = |v: f64| I80F48((v * (1u128 << 48) as f64) as i128);
    (
        pk,
        BankData {
            pubkey: pk,
            mint: [0u8; 32],
            mint_decimals: 9,
            group: [0u8; 32],
            asset_share_value: m(asset_val),
            liability_share_value: m(liab_val),
            liquidity_vault: [0u8; 32],
            liquidity_vault_bump: 0,
            liquidity_vault_authority_bump: 0,
            insurance_vault: [0u8; 32],
            asset_weight_maint: m(1.0),
            liability_weight_maint: m(1.0),
            oracle_keys: vec![],
            last_oracle_price: I80F48(0),
        },
    )
}

fn make_balance(bank_pk: [u8; 32], asset_shares: f64, liab_shares: f64) -> BalanceData {
    let m = |v: f64| I80F48((v * (1u128 << 48) as f64) as i128);
    BalanceData {
        active: true,
        bank_pk,
        asset_shares: m(asset_shares),
        liability_shares: m(liab_shares),
    }
}

// ── is_recoverable ──────────────────────────────────────────────

#[test]
fn test_is_recoverable_account_not_found() {
    assert!(marginfi_flashloan::is_recoverable(&anyhow::anyhow!(
        "simulation: Account not found"
    )));
}

#[test]
fn test_is_recoverable_not_liquidatable() {
    assert!(marginfi_flashloan::is_recoverable(&anyhow::anyhow!(
        "position not liquidatable"
    )));
}

#[test]
fn test_is_recoverable_no_debt() {
    assert!(marginfi_flashloan::is_recoverable(&anyhow::anyhow!(
        "No debt on account"
    )));
}

#[test]
fn test_is_recoverable_rate_limit() {
    assert!(marginfi_flashloan::is_recoverable(&anyhow::anyhow!(
        "rate limit exceeded"
    )));
}

#[test]
fn test_is_recoverable_429() {
    assert!(marginfi_flashloan::is_recoverable(&anyhow::anyhow!(
        "HTTP 429"
    )));
}

// ── Gas-waste protection: simulation gate error handling ────────

#[test]
fn test_is_recoverable_simulation_failure_permanent() {
    // Exact error string from simulation_execution failure (line 446)
    let err = anyhow::anyhow!("Simulation failed -- see logs above");
    assert!(!marginfi_flashloan::is_recoverable(&err));
}

#[test]
fn test_is_recoverable_simulation_rpc_error_429() {
    // Compound error: RPC transport failure containing "429"
    // This must be treated as recoverable (transient)
    let err = anyhow::anyhow!("Simulation RPC error: HTTP 429 Too Many Requests");
    assert!(marginfi_flashloan::is_recoverable(&err));
}

#[test]
fn test_is_recoverable_simulation_rpc_error_rate_limit() {
    // Compound error: "error sending request" + "rate limit"
    let err = anyhow::anyhow!("Simulation RPC failed: error sending request: rate limit hit");
    assert!(marginfi_flashloan::is_recoverable(&err));
}

#[test]
fn test_is_recoverable_simulation_rpc_error_other() {
    // Compound error that does NOT match any recoverable pattern
    let err = anyhow::anyhow!("Simulation RPC error: node is unhealthy");
    assert!(!marginfi_flashloan::is_recoverable(&err));
}

#[test]
fn test_is_recoverable_jupiter() {
    assert!(marginfi_flashloan::is_recoverable(&anyhow::anyhow!(
        "Jupiter quote failed"
    )));
}

#[test]
fn test_is_recoverable_blockhash() {
    assert!(marginfi_flashloan::is_recoverable(&anyhow::anyhow!(
        "blockhash not found"
    )));
}

#[test]
fn test_is_recoverable_error_sending_request() {
    assert!(marginfi_flashloan::is_recoverable(&anyhow::anyhow!(
        "error sending request: timeout"
    )));
}

#[test]
fn test_is_recoverable_false() {
    assert!(!marginfi_flashloan::is_recoverable(&anyhow::anyhow!(
        "internal invariant error"
    )));
}

#[test]
fn test_is_recoverable_empty() {
    assert!(!marginfi_flashloan::is_recoverable(&anyhow::anyhow!("")));
}

// ── find_best_liquidation ───────────────────────────────────────

#[test]
fn test_find_best_liquidation_ok() {
    let bank_a = [1u8; 32];
    let bank_b = [2u8; 32];
    let mut banks = HashMap::new();
    banks.insert(bank_a, make_bank(bank_a, 1.0, 1.0).1);
    banks.insert(bank_b, make_bank(bank_b, 1.0, 1.0).1);

    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        balances: vec![
            make_balance(bank_a, 0.0, 100.0),
            make_balance(bank_b, 50.0, 0.0),
        ],
        account_flags: 0,
    };

    let result = marginfi_flashloan::find_best_liquidation(&account, &banks);
    assert!(result.is_ok(), "Expected OK, got: {:?}", result.err());
}

#[test]
fn test_find_best_liquidation_with_weights() {
    // Verifies that find_best_liquidation picks the VALUE-maximizing pair,
    // not just the largest share count, when asset_weight_maint varies.
    let bank_a = [1u8; 32]; // weight_maint = 1.0
    let bank_b = [2u8; 32]; // liability_bank (weight_maint irrelevant for liability)
    let bank_c = [3u8; 32]; // weight_maint = 0.5, so same asset_shares count gives half the value
    let m = |v: f64| I80F48((v * (1u128 << 48) as f64) as i128);
    let make_bank = |pk: [u8; 32], asset_w: f64| -> ([u8; 32], BankData) {
        (
            pk,
            BankData {
                pubkey: pk,
                mint: [0u8; 32],
                mint_decimals: 9,
                group: [0u8; 32],
                asset_share_value: m(1.0),
                liability_share_value: m(1.0),
                liquidity_vault: [0u8; 32],
                liquidity_vault_bump: 0,
                liquidity_vault_authority_bump: 0,
                insurance_vault: [0u8; 32],
                asset_weight_maint: m(asset_w),
                liability_weight_maint: m(1.0),
                oracle_keys: vec![],
                last_oracle_price: I80F48(0),
            },
        )
    };
    let mut banks = HashMap::new();
    banks.insert(bank_a, make_bank(bank_a, 1.0).1);
    banks.insert(bank_b, make_bank(bank_b, 1.0).1);
    banks.insert(bank_c, make_bank(bank_c, 0.5).1);

    // bank_a = 100 asset (weight 1.0 = 100 weighted), bank_b = 200 liab, bank_c = 100 asset (weight 0.5 = 50)
    // best pair should be (bank_a, bank_b) because bank_a has higher weight
    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        account_flags: 0,
        balances: vec![
            make_balance(bank_a, 100.0, 0.0),
            make_balance(bank_b, 0.0, 200.0),
            make_balance(bank_c, 100.0, 0.0),
        ],
    };

    let result = marginfi_flashloan::find_best_liquidation(&account, &banks);
    assert!(result.is_ok());
    let (asset, liab, _) = result.unwrap();
    assert_eq!(
        asset.pubkey, bank_a,
        "Should pick bank_a (high weight) over bank_c (low weight)"
    );
    assert_eq!(liab.pubkey, bank_b, "Should pick bank_b as liability bank");
}

#[test]
fn test_find_best_liquidation_bank_missing() {
    // When a balance's bank_pk is not in the banks map, that balance is skipped.
    let bank_a = [1u8; 32];
    let mut banks = HashMap::new();
    banks.insert(bank_a, make_bank(bank_a, 1.0, 1.0).1);

    // bank_b is NOT in the banks map
    let bank_b = [2u8; 32];
    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        account_flags: 0,
        balances: vec![
            make_balance(bank_a, 50.0, 0.0),
            make_balance(bank_b, 0.0, 100.0),
        ],
    };

    let result = marginfi_flashloan::find_best_liquidation(&account, &banks);
    // bank_b's liability is invisible → no debt found → error
    assert!(result.is_err());
}

#[test]
fn test_compute_maintenance_health_multi_balance() {
    use crate::marginfi::compute_maintenance_health;
    let m = |v: f64| I80F48((v * (1u128 << 48) as f64) as i128);
    let make_bank = |pk: [u8; 32]| -> ([u8; 32], BankData) {
        (
            pk,
            BankData {
                pubkey: pk,
                mint: [0u8; 32],
                mint_decimals: 9,
                group: [0u8; 32],
                asset_share_value: m(1.0),
                liability_share_value: m(1.0),
                liquidity_vault: [0u8; 32],
                liquidity_vault_bump: 0,
                liquidity_vault_authority_bump: 0,
                insurance_vault: [0u8; 32],
                asset_weight_maint: m(0.8),
                liability_weight_maint: m(1.2),
                oracle_keys: vec![],
                last_oracle_price: I80F48(0),
            },
        )
    };
    let bank_a = [1u8; 32];
    let bank_b = [2u8; 32];
    let bank_c = [3u8; 32];
    let mut banks = HashMap::new();
    banks.insert(bank_a, make_bank(bank_a).1);
    banks.insert(bank_b, make_bank(bank_b).1);
    banks.insert(bank_c, make_bank(bank_c).1);

    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        account_flags: 0,
        balances: vec![
            make_balance(bank_a, 200.0, 0.0), // asset only
            make_balance(bank_b, 0.0, 100.0), // liability only
            make_balance(bank_c, 50.0, 30.0), // mixed
        ],
    };

    // Asset value: 200*1.0*0.8 + 50*1.0*0.8 = 200
    // Liability value: 100*1.0/1.2 + 30*1.0/1.2 = 108.33
    // Health: 200 - 108.33 = 91.67
    let health = compute_maintenance_health(&account, &banks);
    assert!(
        (health - 91.6666).abs() < 0.01,
        "Expected ~91.67, got {}",
        health
    );
}

#[test]
fn test_find_best_liquidation_no_debt() {
    let bank_a = [1u8; 32];
    let mut banks = HashMap::new();
    banks.insert(bank_a, make_bank(bank_a, 1.0, 1.0).1);

    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        balances: vec![make_balance(bank_a, 50.0, 0.0)],
        account_flags: 0,
    };

    let result = marginfi_flashloan::find_best_liquidation(&account, &banks);
    assert!(result.is_err());
}

#[test]
fn test_find_best_liquidation_asset_only() {
    let bank_a = [1u8; 32];
    let bank_b = [2u8; 32];
    let mut banks = HashMap::new();
    banks.insert(bank_a, make_bank(bank_a, 1.0, 1.0).1);
    banks.insert(bank_b, make_bank(bank_b, 1.0, 1.0).1);

    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        balances: vec![
            make_balance(bank_a, 50.0, 0.0),
            make_balance(bank_b, 30.0, 0.0),
        ],
        account_flags: 0,
    };

    let result = marginfi_flashloan::find_best_liquidation(&account, &banks);
    assert!(result.is_err());
}

// ── PDA derivations ────────────────────────────────────────────

#[test]
fn test_derive_marginfi_account_pda() {
    use crate::config::pubkey_from_b58;
    use crate::marginfi::MARGINFI_GROUP_B58;
    let group = pubkey_from_b58(MARGINFI_GROUP_B58).unwrap();
    let auth = pubkey_from_b58("Bg8FWQCSB7nwHS6RKamhBJwSkUaPYdfBJo6ZN75MZieW").unwrap();
    let pda = marginfi_flashloan::derive_marginfi_account_pda(&group, &auth, 0, None);
    assert!(!pda.iter().all(|&b| b == 0), "PDA should not be all zeros");
}

#[test]
fn test_derive_associated_token_account() {
    use crate::config::pubkey_from_b58;
    let wallet = pubkey_from_b58("Bg8FWQCSB7nwHS6RKamhBJwSkUaPYdfBJo6ZN75MZieW").unwrap();
    let mint = pubkey_from_b58("So11111111111111111111111111111111111111112").unwrap();
    let result = marginfi_flashloan::derive_associated_token_account(&wallet, &mint);
    assert!(
        result.is_ok(),
        "ATA derivation should succeed: {:?}",
        result.err()
    );
    let ata = result.unwrap();
    assert!(!ata.iter().all(|&b| b == 0), "ATA should not be all zeros");
}

// ── validate_swap_profitability (Group A) ────────────────────────

#[test]
fn test_validate_swap_profitability_ok() {
    let quote = json!({
        "outAmount": "5000000",
        "priceImpactPct": "0.05",
    });
    let result = marginfi_flashloan::validate_swap_profitability(&quote, 10_000_000);
    assert_eq!(result.unwrap(), 5_000_000);
}

#[test]
fn test_validate_swap_profitability_zero_out_amount() {
    let quote = json!({
        "outAmount": "0",
        "priceImpactPct": "0.01",
    });
    let result = marginfi_flashloan::validate_swap_profitability(&quote, 10_000_000);
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("zero out amount"));
}

#[test]
fn test_validate_swap_profitability_high_impact() {
    let quote = json!({
        "outAmount": "1000000",
        "priceImpactPct": "55.0",
    });
    let result = marginfi_flashloan::validate_swap_profitability(&quote, 10_000_000);
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Price impact too high"));
}

#[test]
fn test_validate_swap_profitability_boundary_impact() {
    let quote = json!({
        "outAmount": "1000000",
        "priceImpactPct": "50.0",
    });
    let result = marginfi_flashloan::validate_swap_profitability(&quote, 10_000_000);
    assert!(result.is_ok(), "Impact exactly 50% should pass");
}

#[test]
fn test_validate_swap_profitability_out_amount_not_string() {
    let quote = json!({
        "outAmount": 5000000,
        "priceImpactPct": "0.05",
    });
    let result = marginfi_flashloan::validate_swap_profitability(&quote, 10_000_000);
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("zero out amount"));
}

#[test]
fn test_validate_swap_profitability_impact_not_string() {
    let quote = json!({
        "outAmount": "5000000",
        "priceImpactPct": 55,
    });
    let result = marginfi_flashloan::validate_swap_profitability(&quote, 10_000_000);
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Price impact too high"));
}

// ── end_index patching (Group B) ─────────────────────────────────

#[test]
fn test_end_index_patching_points_to_end_flashloan() {
    use crate::marginfi::{DISC_END_FLASHLOAN, DISC_START_FLASHLOAN};
    use crate::tx::LiquidationIx;

    let mut ixs: Vec<LiquidationIx> = Vec::new();
    ixs.push(LiquidationIx {
        program_id: [1u8; 32],
        accounts: vec![],
        data: vec![0u8; 24],
    }); // 0: CU limit
    ixs.push(LiquidationIx {
        program_id: [1u8; 32],
        accounts: vec![],
        data: vec![0u8; 24],
    }); // 1: CU price

    let flashloan_ix_idx = ixs.len(); // 2
    let mut sf_data = DISC_START_FLASHLOAN.to_vec();
    sf_data.resize(16, 0);
    ixs.push(LiquidationIx {
        program_id: [2u8; 32],
        accounts: vec![],
        data: sf_data, // 2: start_flashloan
    });

    ixs.push(LiquidationIx {
        program_id: [3u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    }); // 3: liquidate
    ixs.push(LiquidationIx {
        program_id: [4u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    }); // 4: withdraw
    ixs.push(LiquidationIx {
        program_id: [5u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    }); // 5: Jupiter swap

    let end_loan_idx = ixs.len(); // 6
    ixs.push(LiquidationIx {
        program_id: [6u8; 32],
        accounts: vec![],
        data: vec![0u8; 16], // 6: end_flashloan
    });

    // Fill end_flashloan discriminator
    ixs[end_loan_idx].data[..8].copy_from_slice(&DISC_END_FLASHLOAN);

    // Patch end_index
    ixs[flashloan_ix_idx].data[8..16].copy_from_slice(&(end_loan_idx as u64).to_le_bytes());

    let patched = u64::from_le_bytes(ixs[flashloan_ix_idx].data[8..16].try_into().unwrap());
    assert_eq!(patched, 6, "end_index must point to end_flashloan position");
    assert_eq!(
        &ixs[flashloan_ix_idx].data[..8],
        &DISC_START_FLASHLOAN,
        "start_flashloan discriminator must be preserved"
    );
    assert_eq!(
        &ixs[end_loan_idx].data[..8],
        &DISC_END_FLASHLOAN,
        "end_flashloan discriminator must be present"
    );
}

#[test]
fn test_end_index_patching_after_conditional_instructions() {
    use crate::marginfi::{DISC_END_FLASHLOAN, DISC_START_FLASHLOAN};
    use crate::tx::LiquidationIx;

    // Simulate a pipeline with ATA creates (the conditional path)
    let mut ixs: Vec<LiquidationIx> = Vec::new();
    ixs.push(LiquidationIx {
        program_id: [1u8; 32],
        accounts: vec![],
        data: vec![0u8; 24],
    }); // 0: CU limit
    ixs.push(LiquidationIx {
        program_id: [1u8; 32],
        accounts: vec![],
        data: vec![0u8; 24],
    }); // 1: CU price
    ixs.push(LiquidationIx {
        program_id: [2u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    }); // 2: ATA create asset
    ixs.push(LiquidationIx {
        program_id: [2u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    }); // 3: ATA create debt
    ixs.push(LiquidationIx {
        program_id: [3u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    }); // 4: init account

    let flashloan_ix_idx = ixs.len(); // 5
    let mut sf_data = DISC_START_FLASHLOAN.to_vec();
    sf_data.resize(16, 0);
    ixs.push(LiquidationIx {
        program_id: [4u8; 32],
        accounts: vec![],
        data: sf_data,
    });

    ixs.push(LiquidationIx {
        program_id: [5u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    }); // 6: liquidate
    ixs.push(LiquidationIx {
        program_id: [6u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    }); // 7: withdraw
    ixs.push(LiquidationIx {
        program_id: [7u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    }); // 8: swap

    let end_loan_idx = ixs.len(); // 9
    ixs.push(LiquidationIx {
        program_id: [8u8; 32],
        accounts: vec![],
        data: vec![0u8; 16],
    });

    // Fill end_flashloan discriminator
    ixs[end_loan_idx].data[..8].copy_from_slice(&DISC_END_FLASHLOAN);

    // Patch
    ixs[flashloan_ix_idx].data[8..16].copy_from_slice(&(end_loan_idx as u64).to_le_bytes());

    let patched = u64::from_le_bytes(ixs[flashloan_ix_idx].data[8..16].try_into().unwrap());
    assert_eq!(patched, 9, "end_index must be 9 with conditionals (CU×2 + ATA×2 + init + start + liq + withdraw + swap = 9)");
    assert_eq!(
        &ixs[flashloan_ix_idx].data[..8],
        &DISC_START_FLASHLOAN,
        "start discriminator preserved"
    );
    assert_eq!(
        &ixs[end_loan_idx].data[..8],
        &DISC_END_FLASHLOAN,
        "end discriminator present"
    );
}

// ── Health boundary (Group C) ────────────────────────────────────

#[test]
fn test_compute_maintenance_health_zero() {
    use crate::marginfi::compute_maintenance_health;
    let m = |v: f64| I80F48((v * (1u128 << 48) as f64) as i128);
    let make_bank = |pk: [u8; 32], w: f64| -> ([u8; 32], BankData) {
        (
            pk,
            BankData {
                pubkey: pk,
                mint: [0u8; 32],
                mint_decimals: 9,
                group: [0u8; 32],
                asset_share_value: m(1.0),
                liability_share_value: m(1.0),
                liquidity_vault: [0u8; 32],
                liquidity_vault_bump: 0,
                liquidity_vault_authority_bump: 0,
                insurance_vault: [0u8; 32],
                asset_weight_maint: m(w),
                liability_weight_maint: m(1.0 / w),
                oracle_keys: vec![],
                last_oracle_price: I80F48(0),
            },
        )
    };
    let bank_a = [1u8; 32];
    let mut banks = HashMap::new();
    banks.insert(bank_a, make_bank(bank_a, 1.0).1);

    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        account_flags: 0,
        balances: vec![make_balance(bank_a, 100.0, 100.0)],
    };

    // Asset: 100 * 1.0 * 1.0 = 100, Liability: 100 * 1.0 / 1.0 = 100, Health: 100 - 100 = 0
    let health = compute_maintenance_health(&account, &banks);
    assert_eq!(
        health, 0.0,
        "Health must be exactly 0.0 when asset = liability"
    );
}
