use anyhow::Result;
use serde_json::json;
use std::time::Duration;

use crate::config;

/// Submit a transaction via Jito Block Engine for MEV protection.
/// Uses the `/api/v1/transactions` endpoint (single tx, not bundle).
pub async fn send_transaction_jito(tx_b64: String) -> Result<String> {
    let client = config::rpc_client();

    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "sendTransaction",
        "params": [tx_b64, { "encoding": "base64" }]
    });

    let url = "https://mainnet.block-engine.jito.wtf/api/v1/transactions";
    let resp = client.post(url).json(&body).send().await?;
    let json: serde_json::Value = resp.json().await?;

    if let Some(err) = json.get("error") {
        return Err(anyhow::anyhow!("Jito error: {}", err));
    }
    if let Some(sig) = json["result"].as_str() {
        tracing::info!("Submitted via Jito: {}", sig);
        return Ok(sig.to_string());
    }
    Err(anyhow::anyhow!("Jito: no result in response"))
}

/// Submit an atomic bundle of transactions via Jito Block Engine.
/// Uses the `/api/v1/bundles` endpoint. All txs in the bundle execute atomically
/// in sequence within a single block. Supports v0 transactions with ALTs.
#[allow(dead_code)]
pub async fn send_bundle_via_jito(txs: Vec<String>) -> Result<String> {
    let client = config::rpc_client();

    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "sendBundle",
        "params": [txs]
    });

    let resp = client.post(config::JITO_BUNDLE_URL).json(&body).send().await?;
    let json: serde_json::Value = resp.json().await?;

    if let Some(err) = json.get("error") {
        return Err(anyhow::anyhow!("Jito bundle error: {}", err));
    }
    if let Some(id) = json["result"].as_str() {
        tracing::info!("Submitted Jito bundle: {} ({} txs)", id, txs.len());
        return Ok(id.to_string());
    }
    Err(anyhow::anyhow!("Jito bundle: no result in response"))
}

/// Submit a transaction to the Solana RPC (standard sendTransaction).
/// Tries Helius first, falls back to public Solana RPC.
pub async fn send_transaction_to_rpc(tx_b64: String) -> Result<String> {
    let client = config::rpc_client();

    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "sendTransaction",
        "params": [tx_b64, {
            "encoding": "base64",
            "skip_preflight": true,
            "max_retries": 5
        }]
    });

    let urls: [&str; 2] = [
        config::helius_rpc_url(),
        "https://api.mainnet-beta.solana.com",
    ];
    let mut last_err: Option<String> = None;

    for &url in &urls {
        let resp = match client.post(url).json(&body).send().await {
            Ok(r) => r,
            Err(e) => {
                last_err = Some(format!("HTTP: {}", e));
                continue;
            }
        };
        let json: serde_json::Value = match resp.json().await {
            Ok(j) => j,
            Err(e) => {
                last_err = Some(format!("JSON: {}", e));
                continue;
            }
        };
        if let Some(err) = json.get("error") {
            let err_msg = format!("{}", err);
            if url.contains("helius") && (err_msg.contains("BlockhashNotFound") || err_msg.contains("-32002")) {
                last_err = Some(err_msg);
                continue;
            }
            return Err(anyhow::anyhow!("RPC error: {}", err));
        }
        if let Some(sig) = json["result"].as_str() {
            return Ok(sig.to_string());
        }
        last_err = Some(format!("No result: {}", json));
    }

    Err(anyhow::anyhow!("All RPC endpoints failed: {}", last_err.unwrap_or_default()))
}

/// Simulate a transaction (costs 0 gas). Returns the simulation result including any error.
pub async fn rpc_simulate_transaction(tx_b64: &str) -> Result<serde_json::Value> {
    let client = config::rpc_client();

    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "simulateTransaction",
        "params": [
            tx_b64,
            {
                "encoding": "base64",
            }
        ]
    });

    let body_str = serde_json::to_string(&body).unwrap();
    tracing::debug!("simulate request body (first 200 chars): {} (tx len: {})", &body_str[..std::cmp::min(200, body_str.len())], tx_b64.len());

    let resp: serde_json::Value = client
        .post(config::helius_rpc_url())
        .json(&body)
        .send()
        .await?
        .json()
        .await?;

    tracing::debug!("simulate response: {}", serde_json::to_string(&resp).unwrap());

    Ok(resp)
}

/// Fetch raw account info from RPC.
pub async fn rpc_get_account_info(pubkey: &[u8; 32]) -> Result<serde_json::Value> {
    let client = config::rpc_client();

    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "getAccountInfo",
        "params": [
            bs58::encode(pubkey).into_string(),
            {"encoding": "base64", "commitment": "confirmed"}
        ]
    });

    let resp: serde_json::Value = client
        .post(config::helius_rpc_url())
        .json(&body)
        .send()
        .await?
        .json()
        .await?;

    Ok(resp)
}

/// Poll for transaction confirmation. Times out after 60s.
/// Returns Ok(sig) when `confirmationStatus` reaches "confirmed" or "finalized".
pub async fn confirm_transaction(sig: &str) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;

    let start = tokio::time::Instant::now();
    let timeout = Duration::from_secs(60);

    loop {
        if start.elapsed() >= timeout {
            return Err(anyhow::anyhow!(
                "Tx {} not confirmed within 60s",
                sig
            ));
        }

        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getSignatureStatuses",
            "params": [[sig]]
        });

        let json: serde_json::Value = match client
            .post(config::helius_rpc_url())
            .json(&body)
            .send()
            .await
        {
            Ok(resp) => match resp.json().await {
                Ok(v) => v,
                Err(_) => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
            },
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };

        if let Some(statuses) = json["result"]["value"].as_array() {
            if let Some(status) = statuses.first() {
                if status.is_null() {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
                if !status["err"].is_null() {
                    return Err(anyhow::anyhow!("Tx {} failed: {:?}", sig, status["err"]));
                }
                let conf = status["confirmationStatus"].as_str().unwrap_or("");
                if conf == "confirmed" || conf == "finalized" {
                    tracing::info!("Tx confirmed: {}", sig);
                    return Ok(sig.to_string());
                }
            }
        }

        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Check if an account exists on-chain.
pub async fn check_account_exists(pubkey: &[u8; 32]) -> bool {
    match rpc_get_account_info(pubkey).await {
        Ok(resp) => resp["result"]["value"].is_object(),
        Err(_) => false,
    }
}
