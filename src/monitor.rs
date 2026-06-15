use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use tokio::sync::mpsc;
use std::time::{Duration, Instant};

use crate::config;
use crate::MarginfiAccountInfo;

/// Run the WebSocket monitor with logsSubscribe for Marginfi program.
pub async fn run_monitor(tx: mpsc::Sender<MarginfiAccountInfo>) {
    let client = config::rpc_client();

    let mut backoff = 1u64;
    loop {
        match run_monitor_inner(tx.clone(), &client).await {
            Ok(()) => { tracing::warn!("Monitor ended"); return; }
            Err(e) => { tracing::error!("Monitor error (reconnect in {}s): {}", backoff, e); }
        }
        if tx.is_closed() { return; }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(60);
    }
}

async fn run_monitor_inner(
    tx: mpsc::Sender<MarginfiAccountInfo>,
    client: &reqwest::Client,
) -> Result<()> {
    let url = url::Url::parse(&config::helius_wss_url())?;
    let (ws, _) = connect_async(url).await?;
    let (mut write, mut read) = ws.split();

    // Subscribe to logs mentioning the Marginfi program
    let sub = json!({
        "jsonrpc": "2.0", "id": 1, "method": "logsSubscribe",
        "params": [{"mentions": [crate::marginfi::MARGINFI_PROGRAM_B58]}, {"commitment": "confirmed"}]
    });
    write.send(Message::Text(sub.to_string())).await?;
    tracing::info!("Sent logsSubscribe for Marginfi program");

    let mut sub_validated = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !sub_validated && Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), read.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                let v: serde_json::Value = serde_json::from_str(&text)?;
                if v.get("error").is_some() {
                    return Err(anyhow::anyhow!("logsSubscribe rejected: {}", text));
                }
                if v.get("result").is_some() {
                    tracing::info!("Subscribed to Marginfi logs");
                    sub_validated = true;
                }
            }
            Ok(Some(Ok(Message::Ping(p)))) => { let _ = write.send(Message::Pong(p)).await; }
            _ => {}
        }
    }
    if !sub_validated { return Err(anyhow::anyhow!("No subscription confirmation within 10s")); }

    let mut last_message = Instant::now();
    const STALE_TIMEOUT: Duration = Duration::from_secs(300);

    loop {
        match tokio::time::timeout(Duration::from_secs(30), read.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                last_message = Instant::now();
                if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
                    if parsed.get("error").is_some() { continue; }
                    if let Some(params) = parsed.get("params") {
                        if let Some(result) = params.get("result") {
                            if let Some(sig) = result.get("value").and_then(|v| v.get("signature")).and_then(|v| v.as_str()) {
                                tracing::debug!("Marginfi tx detected: {}", sig);
                                let accounts = fetch_marginfi_accounts_from_tx(client, sig).await;
                                if !accounts.is_empty() {
                                    tracing::info!("Tx {} → {} MarginfiAccounts", sig, accounts.len());
                                    for info in accounts {
                                        if tx.send(info).await.is_err() { return Ok(()); }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok(Some(Ok(Message::Ping(p)))) => { let _ = write.send(Message::Pong(p)).await; last_message = Instant::now(); }
            Ok(Some(Ok(Message::Pong(_)))) => { last_message = Instant::now(); }
            Ok(Some(Ok(_))) => { last_message = Instant::now(); }
            Ok(Some(Err(e))) => { return Err(anyhow::anyhow!("WS error: {}", e)); }
            Ok(None) => { return Err(anyhow::anyhow!("WS stream ended")); }
            Err(_) => {
                if last_message.elapsed() > STALE_TIMEOUT {
                    return Err(anyhow::anyhow!("Stale timeout"));
                }
            }
        }
    }
}

/// Decode a MarginfiAccount from raw base64 data.
fn decode_marginfi_account(raw_b64: &str, pubkey_b58: &str) -> Option<MarginfiAccountInfo> {
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, raw_b64).ok()?;
    let data = crate::marginfi::MarginfiAccountData::decode(&bytes).ok()?;
    let pk = config::pubkey_from_b58(pubkey_b58).ok()?;
    Some(MarginfiAccountInfo { pubkey: pk, data })
}

/// Extract unique pubkey strings from a transaction JSON result.
pub fn collect_pubkeys_from_tx(result: &serde_json::Value) -> Vec<String> {
    let mut pubkeys: Vec<String> = Vec::with_capacity(30);
    if let Some(keys) = result["transaction"]["message"]["accountKeys"].as_array() {
        for key in keys {
            if let Some(pk) = key.as_str() {
                pubkeys.push(pk.to_string());
            }
        }
    }
    if let Some(loaded) = result.get("meta").and_then(|m| m.get("loadedAddresses")) {
        if let Some(w) = loaded.get("writable").and_then(|a| a.as_array()) {
            for key in w { if let Some(pk) = key.as_str() { pubkeys.push(pk.to_string()); } }
        }
        if let Some(r) = loaded.get("readable").and_then(|a| a.as_array()) {
            for key in r { if let Some(pk) = key.as_str() { pubkeys.push(pk.to_string()); } }
        }
    }
    pubkeys.sort();
    pubkeys.dedup();
    pubkeys
}

/// Fetch all MarginfiAccounts referenced in a transaction.
async fn fetch_marginfi_accounts_from_tx(
    client: &reqwest::Client,
    signature: &str,
) -> Vec<MarginfiAccountInfo> {
    let tx_body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "getTransaction",
        "params": [signature, {
            "encoding": "jsonParsed",
            "maxSupportedTransactionVersion": 0,
            "commitment": "confirmed"
        }]
    });
    let resp = match client.post(config::helius_rpc_url()).json(&tx_body).send().await {
        Ok(r) => r, Err(_) => return vec![],
    };
    let json: serde_json::Value = match resp.json().await {
        Ok(j) => j, Err(_) => return vec![],
    };
    let result = match json.get("result") {
        Some(r) if !r.is_null() => r, _ => return vec![],
    };

    let pubkeys = collect_pubkeys_from_tx(result);
    if pubkeys.is_empty() { return vec![]; }

    let acct_body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "getMultipleAccounts",
        "params": [pubkeys, {"encoding": "base64", "commitment": "confirmed"}]
    });
    let acct_resp = match client.post(config::helius_rpc_url()).json(&acct_body).send().await {
        Ok(r) => r, Err(_) => return vec![],
    };
    let acct_json: serde_json::Value = match acct_resp.json().await {
        Ok(j) => j, Err(_) => return vec![],
    };
    let values = match acct_json["result"]["value"].as_array() {
        Some(v) => v, None => return vec![],
    };

    let mut result_vec = Vec::with_capacity(pubkeys.len());
    for (i, account) in values.iter().enumerate() {
        if account.is_null() { continue; }
        let raw_b64 = match account.get("data").and_then(|d| d.as_array()).and_then(|d| d.first()).and_then(|d| d.as_str()) {
            Some(s) => s, None => continue,
        };
        if let Some(info) = decode_marginfi_account(raw_b64, &pubkeys[i]) {
            result_vec.push(info);
        }
    }
    result_vec
}

/// Polling fallback: every 5 min, scan all MarginfiAccounts and skip healthy ones.
pub async fn run_polling_fallback(
    tx: mpsc::Sender<MarginfiAccountInfo>,
    banks: std::sync::Arc<std::sync::RwLock<std::collections::HashMap<[u8; 32], crate::marginfi::BankData>>>,
) {
    let client = config::rpc_client();

    loop {
        tokio::time::sleep(Duration::from_secs(300)).await;
        tracing::info!("Polling fallback: scanning all MarginfiAccounts...");
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "getProgramAccounts",
            "params": [crate::marginfi::MARGINFI_PROGRAM_B58, {
                "encoding": "base64", "commitment": "confirmed",
                "filters": [{"dataSize": crate::marginfi::MARGINFI_ACCOUNT_ONCHAIN_SIZE}]
            }]
        });
        let resp = match client.post(config::helius_rpc_url()).json(&body).send().await {
            Ok(r) => r, Err(e) => { tracing::warn!("Poll RPC failed: {}", e); continue; }
        };
        let json: serde_json::Value = match resp.json().await {
            Ok(j) => j, Err(e) => { tracing::warn!("Poll parse failed: {}", e); continue; }
        };
        let accounts = match json["result"].as_array() {
            Some(a) => a, None => { tracing::warn!("Poll: no result"); continue; }
        };

        let mut sent = 0usize;
        for acct in accounts {
            let pk_str = match acct["pubkey"].as_str() { Some(s) => s, None => continue };
            let raw_b64 = match acct["account"]["data"][0].as_str() { Some(s) => s, None => continue };
            if let Some(info) = decode_marginfi_account(raw_b64, pk_str) {
                if !info.data.has_debt() {
                    continue;
                }
                // Skip over-collateralized accounts — only send underwater ones
                {
                    let banks_snapshot = banks.read().unwrap();
                    if banks_snapshot.len() > 0 {
                        let health = crate::marginfi::compute_maintenance_health(&info.data, &banks_snapshot);
                        if health >= 0.0 {
                            continue;
                        }
                    }
                }
                if tx.send(info).await.is_err() { return; }
                sent += 1;
            }
        }
        tracing::info!("Poll: sent {} MarginfiAccounts with debt", sent);
    }
}
