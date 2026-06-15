use anyhow::{anyhow, Result};
use serde_json::json;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::config;

static BLOCKHASH_CACHE: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// Fetch a recent blockhash (cached for 30s to avoid RPC overhead).
/// Valid blockhashes last ~60s, so 30s cache gives a safety margin.
pub async fn get_cached_blockhash() -> Result<String> {
    {
        let cache = BLOCKHASH_CACHE.lock().unwrap();
        if let Some((bh, ts)) = cache.as_ref() {
            if ts.elapsed() < Duration::from_secs(30) {
                return Ok(bh.clone());
            }
        }
    }
    let bh = get_recent_blockhash().await?;
    let mut cache = BLOCKHASH_CACHE.lock().unwrap();
    *cache = Some((bh.clone(), Instant::now()));
    Ok(bh)
}

/// Fetch a recent blockhash from Helius (fallback to public RPC).
async fn get_recent_blockhash() -> Result<String> {
    let client = config::rpc_client();
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "getLatestBlockhash",
        "params": [{"commitment": "finalized"}]
    });

    let urls: [&str; 2] = [
        config::helius_rpc_url(),
        "https://api.mainnet-beta.solana.com",
    ];
    let mut last_err: Option<anyhow::Error> = None;
    for &url in &urls {
        let mut delay_ms = 500u64;
        for _retry in 1..=3 {
            match client.post(url).json(&body).send().await {
                Ok(resp) => {
                    let json: serde_json::Value = match resp.json().await {
                        Ok(j) => j,
                        Err(e) => {
                            if _retry < 3 {
                                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                                delay_ms *= 2;
                                continue;
                            }
                            last_err = Some(anyhow!("JSON parse: {}", e));
                            break;
                        }
                    };
                    if let Some(bh) = json["result"]["value"]["blockhash"].as_str() {
                        if url.ends_with("solana.com") {
                            tracing::info!("Using public RPC blockhash (Helius was stale)");
                        }
                        return Ok(bh.to_string());
                    }
                    last_err = Some(anyhow!("No blockhash: {}", json));
                    if _retry < 3 {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        delay_ms *= 2;
                        continue;
                    }
                }
                Err(e) => {
                    last_err = Some(anyhow!("HTTP: {}", e));
                    if _retry < 3 {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        delay_ms *= 2;
                        continue;
                    }
                }
            }
        }
    }
    Err(anyhow!("Blockhash fetch exhausted: {}", last_err.as_ref().map(|e| format!("{:#}", e)).unwrap_or_default()))
}
