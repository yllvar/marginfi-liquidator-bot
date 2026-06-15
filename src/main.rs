use anyhow::Result;
use clap::Parser;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::Duration;
use tokio::sync::mpsc;

mod alt_manager;
mod config;
mod jito;
mod jupiter;
mod marginfi;
mod marginfi_flashloan;
mod monitor;
mod receivership;
mod tx;

#[cfg(test)]
mod tests;

/// A decoded MarginfiAccount with its pubkey, sent through channels.
struct MarginfiAccountInfo {
    pubkey: [u8; 32],
    data: marginfi::MarginfiAccountData,
}

/// One-account-one-shot tracking.
/// - processed: accounts successfully liquidated (never cleared)
/// - failed:    accounts where liquidation was attempted but failed (never cleared)
/// - in_flight: accounts currently being processed (prevents concurrent attempts)
struct DedupSet {
    processed: Mutex<HashSet<[u8; 32]>>,
    failed:    Mutex<HashSet<[u8; 32]>>,
    in_flight: Mutex<HashSet<[u8; 32]>>,
}

impl DedupSet {
    /// Try to acquire the right to process this account.
    /// Returns false if already processed, already failed, or already in-flight.
    fn try_acquire(&self, pk: &[u8; 32]) -> bool {
        // Must acquire in_flight lock first since the others are never released
        {
            let mut in_flight = self.in_flight.lock().unwrap();
            if in_flight.contains(pk) {
                return false;
            }
            in_flight.insert(*pk);
        }
        // Now check processed/failed — these never change, safe to hold briefly
        if self.processed.lock().unwrap().contains(pk) {
            self.in_flight.lock().unwrap().remove(pk);
            return false;
        }
        if self.failed.lock().unwrap().contains(pk) {
            self.in_flight.lock().unwrap().remove(pk);
            return false;
        }
        true
    }

    /// Mark an account as successfully processed.
    fn mark_success(&self, pk: &[u8; 32]) {
        self.processed.lock().unwrap().insert(*pk);
        self.in_flight.lock().unwrap().remove(pk);
    }

    /// Mark an account as failed — never retry.
    fn mark_failed(&self, pk: &[u8; 32]) {
        self.failed.lock().unwrap().insert(*pk);
        self.in_flight.lock().unwrap().remove(pk);
    }

    /// Release an account from in_flight without permanent marking.
    /// Used for recoverable errors (stale data, healthy account, etc.)
    fn release(&self, pk: &[u8; 32]) {
        self.in_flight.lock().unwrap().remove(pk);
    }
}

#[derive(Parser, Debug)]
#[command(name = "marginfi-liquidator")]
struct Args {
    #[arg(long, default_value_t = false)]
    dry_run: bool,
    #[arg(long, default_value_t = false)]
    simulate_only: bool,
}

/// Maximum recent signatures to scan in backfill. Each signature produces one tx with ~10-44 accounts.
const BACKFILL_SIG_LIMIT: usize = 50;

async fn run_backfill_scan(tx: mpsc::Sender<MarginfiAccountInfo>) {
    let client = config::rpc_client();

    tracing::info!("Backfill: scanning recent Marginfi signatures...");

    // Fetch recent signatures
    let sigs_body = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "getSignaturesForAddress",
        "params": [marginfi::MARGINFI_PROGRAM_B58, {"limit": BACKFILL_SIG_LIMIT}]
    });
    let resp = match client.post(config::helius_rpc_url()).json(&sigs_body).send().await {
        Ok(r) => r,
        Err(e) => { tracing::warn!("Backfill sigs failed: {}", e); return; }
    };
    let json: serde_json::Value = match resp.json().await {
        Ok(j) => j,
        Err(e) => { tracing::warn!("Backfill parse failed: {}", e); return; }
    };
    let sigs = match json["result"].as_array() {
        Some(a) => a,
        None => { tracing::warn!("Backfill: no result array"); return; }
    };

    let total_sigs = sigs.len();
    tracing::info!("Backfill: {} signatures to scan", total_sigs);

    let mut accounts_seen: HashSet<[u8; 32]> = HashSet::new();

    for (_i, sig_entry) in sigs.iter().enumerate() {
        let sig = match sig_entry["signature"].as_str() { Some(s) => s, None => continue };

        let tx_body = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "getTransaction",
            "params": [sig, {"encoding": "jsonParsed", "maxSupportedTransactionVersion": 0, "commitment": "confirmed"}]
        });
        let tx_resp = match client.post(config::helius_rpc_url()).json(&tx_body).send().await {
            Ok(r) => r, Err(_) => continue,
        };
        let tx_json: serde_json::Value = match tx_resp.json().await {
            Ok(j) => j, Err(_) => continue,
        };
        let result = match tx_json.get("result") {
            Some(r) if !r.is_null() => r, _ => continue,
        };

        // Collect all pubkeys from this tx
        let pubkeys = crate::monitor::collect_pubkeys_from_tx(result);
        if pubkeys.is_empty() { continue; }

        // Batch fetch account data
        let acct_body = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "getMultipleAccounts",
            "params": [pubkeys, {"encoding": "base64", "commitment": "confirmed"}]
        });
        let acct_resp = match client.post(config::helius_rpc_url()).json(&acct_body).send().await {
            Ok(r) => r, Err(_) => continue,
        };
        let acct_json: serde_json::Value = match acct_resp.json().await {
            Ok(j) => j, Err(_) => continue,
        };
        let values = match acct_json["result"]["value"].as_array() {
            Some(v) => v, None => continue,
        };

        for (j, account) in values.iter().enumerate() {
            if account.is_null() { continue; }
            let raw_b64 = match account.get("data").and_then(|d| d.as_array()).and_then(|d| d.first()).and_then(|d| d.as_str()) {
                Some(s) => s, None => continue,
            };
            let raw = match base64::Engine::decode(&base64::engine::general_purpose::STANDARD, raw_b64) {
                Ok(b) => b, Err(_) => continue,
            };
            if raw.len() != marginfi::MARGINFI_ACCOUNT_ONCHAIN_SIZE { continue; }
            if raw[..8] != marginfi::ACCOUNT_DISCRIMINATOR_ACCOUNT { continue; }

            let pk = match config::pubkey_from_b58(&pubkeys[j]) {
                Ok(pk) => pk,
                Err(_) => continue,
            };
            if !accounts_seen.insert(pk) { continue; }

            if let Ok(decoded) = marginfi::MarginfiAccountData::decode(&raw) {
                let info = MarginfiAccountInfo { pubkey: pk, data: decoded };
                let _ = tx.send(info).await;
            }
        }
    }
    tracing::info!("Backfill complete: scanned {} sigs, found {} MarginfiAccounts", total_sigs, accounts_seen.len());
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    if args.dry_run || std::env::var("DRY_RUN").map(|v| v == "true").unwrap_or(false) {
        config::DRY_RUN.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if args.simulate_only || std::env::var("SIMULATE_ONLY").map(|v| v == "true").unwrap_or(false) {
        config::SIMULATE_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    tracing_subscriber::fmt()
        .with_env_filter("marginfi_liquidator=debug,tokio_tungstenite=warn")
        .init();

    let mode = if config::SIMULATE_ONLY.load(std::sync::atomic::Ordering::Relaxed) { "SIMULATE ONLY" }
               else if config::DRY_RUN.load(std::sync::atomic::Ordering::Relaxed) { "DRY RUN" }
               else { "LIVE" };
    eprintln!("Starting Marginfi Liquidation Bot ({})", mode);
    tracing::info!("Starting Marginfi Liquidation Bot ({})", mode);

    let keypair = match tx::LiquidatorKeypair::from_env() {
        Ok(kp) => {
            let pk = kp.pubkey_bytes();
            tracing::info!("Liquidator wallet: {}", bs58::encode(&pk).into_string());
            Some(kp)
        }
        Err(e) => {
            tracing::warn!("No keypair loaded: {}", e);
            None
        }
    };

    let (ws_tx, mut ws_rx) = mpsc::channel::<MarginfiAccountInfo>(256);
    let (bf_tx, mut bf_rx) = mpsc::channel::<MarginfiAccountInfo>(256);

    let tx_ws = ws_tx.clone();
    let monitor_handle = tokio::spawn(async move {
        monitor::run_monitor(tx_ws).await;
    });

    let tx_bf = bf_tx.clone();
    tokio::spawn(async move { run_backfill_scan(tx_bf).await });

    let tx_poll = ws_tx.clone();

    drop(ws_tx);
    drop(bf_tx);
    tokio::time::sleep(Duration::from_secs(2)).await;

    let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let term = async {
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .ok()?.recv().await; Some(())
        };
        tokio::select! { _ = tokio::signal::ctrl_c() => {} _ = term => {} }
        tracing::info!("Shutdown signal received, flushing stats...");
        let _ = shutdown_tx.send(());
    });

    let mut accounts_processed: u64 = 0;
    let mut backfill_done = false;
    let mut candidates: Vec<MarginfiAccountInfo> = Vec::with_capacity(50);

    let dedup = Arc::new(DedupSet {
        processed: Mutex::new(HashSet::new()),
        failed:    Mutex::new(HashSet::new()),
        in_flight: Mutex::new(HashSet::new()),
    });

    // Fetch banks once and cache them
    tracing::info!("Fetching bank data...");
    let banks = Arc::new(RwLock::new(fetch_all_banks().await.unwrap_or_default()));
    tracing::info!("Loaded {} banks", banks.read().unwrap().len());

    // Background bank refresh every 5 minutes (keeps oracle prices current)
    let banks_ref = banks.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            tracing::info!("Refreshing bank data...");
            match fetch_all_banks().await {
                Ok(fresh) => {
                    if let Ok(mut w) = banks_ref.write() {
                        *w = fresh;
                        tracing::info!("Banks refreshed: {} banks", w.len());
                    }
                }
                Err(e) => tracing::warn!("Bank refresh failed: {}", e),
            }
        }
    });

    // Spawn polling fallback with banks (for health pre-filtering)
    let poll_tx = tx_poll;
    let poll_banks = banks.clone();
    tokio::spawn(async move { monitor::run_polling_fallback(poll_tx, poll_banks).await; });

    // Pause for rate limit to recover before ALT fetches
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;

    // Fetch address lookup tables for versioned transactions
    let alt_manager = alt_manager::AltManager::new();
    alt_manager.initialize().await;
    let alt_accounts = alt_manager.get_alts();
    tracing::info!("Loaded {} ALTs for versioned transactions", alt_accounts.len());

    // Pre-seed ATAs + MarginfiAccount PDA at startup
    // (reduces tx size by ~47 bytes and saves 3 RPC calls per liquidation)
    if let Some(ref kp) = keypair {
        let banks_guard = banks.read().unwrap();
        if let Err(e) = marginfi_flashloan::seed_accounts(kp, &banks_guard, &alt_accounts).await {
            tracing::warn!("Seed accounts failed (continuing): {}", e);
        }
    } else {
        tracing::warn!("Skipping seed: no keypair available");
    }

    async fn process_one(
        info: &MarginfiAccountInfo,
        source: &str,
        keypair: Option<&tx::LiquidatorKeypair>,
        dedup: &DedupSet,
        banks: &Arc<RwLock<HashMap<[u8; 32], marginfi::BankData>>>,
        alt_accounts: &[solana_sdk::message::AddressLookupTableAccount],
    ) {
        if !info.data.has_debt() {
            return;
        }
        if !dedup.try_acquire(&info.pubkey) {
            tracing::debug!("Account {} — skipped (already processed, failed, or in-flight)",
                bs58::encode(&info.pubkey).into_string());
            return;
        }
        let pk_b58 = bs58::encode(&info.pubkey).into_string();
        tracing::info!("Account {} has debt! source={}", pk_b58, source);

        if let Some(kp) = keypair {
            let dry_run = config::DRY_RUN.load(std::sync::atomic::Ordering::Relaxed);
            let simulate_only = config::SIMULATE_ONLY.load(std::sync::atomic::Ordering::Relaxed);
            let banks_guard = banks.read().unwrap();
            let result = marginfi_flashloan::execute_marginfi_liquidation(
                &info.pubkey,
                &*banks_guard,
                kp,
                alt_accounts,
                dry_run,
                simulate_only,
            ).await;
            match result {
                Ok(_) => {
                    tracing::info!("LIQUIDATION SUBMITTED for {}", pk_b58);
                    dedup.mark_success(&info.pubkey);
                    marginfi_flashloan::invalidate_liquidator_cache();
                }
                Err(e) => {
                    if marginfi_flashloan::is_recoverable(&e) {
                        tracing::warn!("LIQUIDATION RELEASED for {}: {}", pk_b58, e);
                        dedup.release(&info.pubkey);
                    } else {
                        tracing::error!("LIQUIDATION FAILED for {}: {}", pk_b58, e);
                        dedup.mark_failed(&info.pubkey);
                    }
                }
            }
        }
    }

    let kp_ref = keypair.as_ref();

    'main: loop {
        loop {
            match ws_rx.try_recv() {
                Ok(info) => {
                    accounts_processed += 1;
                    process_one(&info, "ws", kp_ref, &dedup, &banks, &alt_accounts).await;
                }
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => { break; }
            }
        }

        if !backfill_done {
            tokio::select! {
                biased;
                Some(info) = ws_rx.recv() => {
                    accounts_processed += 1;
                    process_one(&info, "ws", kp_ref, &dedup, &banks, &alt_accounts).await;
                }
                info_opt = bf_rx.recv() => {
                    let info = match info_opt {
                        Some(i) => i,
                        None => {
                            backfill_done = true;
                            tracing::info!("Backfill done: {} accounts", accounts_processed);
                            continue;
                        }
                    };
                    accounts_processed += 1;
                    candidates.push(info);
                }
                _ = &mut shutdown_rx => { break 'main; }
            }
        } else {
            if candidates.is_empty() {
                tracing::info!("No candidates — waiting for WS events");
                tokio::select! {
                    Some(info) = ws_rx.recv() => {
                    accounts_processed += 1;
                    process_one(&info, "ws", kp_ref, &dedup, &banks, &alt_accounts).await;
                    }
                    _ = &mut shutdown_rx => { break 'main; }
                    else => { break 'main; }
                }
                continue;
            }

            let dry_run = config::DRY_RUN.load(std::sync::atomic::Ordering::Relaxed);
            let max_candidates = if dry_run { 50 } else { candidates.len() };
            for i in 0..max_candidates {
                if i >= candidates.len() { break; }
                let info = candidates.remove(0);
                let pk_b58 = bs58::encode(&info.pubkey).into_string();
                tracing::info!("Processing candidate {}/{}: {}", i+1, max_candidates, pk_b58);
                process_one(&info, "backfill", kp_ref, &dedup, &banks, &alt_accounts).await;
                if dry_run && i >= max_candidates - 1 {
                    tracing::info!("Dry-run: processed {} candidates, shutting down", i+1);
                    break 'main;
                }
            }

            tokio::select! {
                Some(info) = ws_rx.recv() => {
                    accounts_processed += 1;
                    process_one(&info, "ws", kp_ref, &dedup, &banks, &alt_accounts).await;
                }
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                _ = &mut shutdown_rx => { break 'main; }
            }
        }
    }

    monitor_handle.abort();
    tracing::info!("Bot stopped.");
    Ok(())
}

/// Fetch all Banks from the Marginfi program.
async fn fetch_all_banks() -> Result<std::collections::HashMap<[u8; 32], marginfi::BankData>> {
    let client = config::rpc_client();

    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "getProgramAccounts",
        "params": [
            marginfi::MARGINFI_PROGRAM_B58,
            {
                "encoding": "base64",
                "commitment": "confirmed",
                "filters": [
                    {"dataSize": marginfi::BANK_ONCHAIN_SIZE}
                ]
            }
        ]
    });

    let resp = client.post(config::helius_rpc_url()).json(&body).send().await?;
    let json: serde_json::Value = resp.json().await?;
    let accounts = json["result"].as_array().ok_or_else(|| anyhow::anyhow!("No banks found"))?;

    let mut banks = std::collections::HashMap::new();
    for acct in accounts {
        let pubkey_str = match acct["pubkey"].as_str() { Some(s) => s, None => continue };
        let data_b64 = match acct["account"]["data"][0].as_str() { Some(s) => s, None => continue };
        let raw = match base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data_b64) {
            Ok(b) => b, Err(_) => continue,
        };
        let pk = match config::pubkey_from_b58(pubkey_str) {
            Ok(pk) => pk,
            Err(_) => continue,
        };
        if let Ok(mut bank) = marginfi::BankData::decode(&raw) {
            bank.pubkey = pk;
            banks.insert(pk, bank);
        }
    }
    Ok(banks)
}
