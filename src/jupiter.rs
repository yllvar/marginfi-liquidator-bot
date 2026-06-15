use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::config;
use crate::tx::{AccountMeta, LiquidationIx};

// Cache for Jupiter swap instructions keyed by (input_mint_b58, output_mint_b58).
// TTL: 5 seconds — swap routes for the same pair rarely change within that window.
fn swap_cache() -> &'static Mutex<HashMap<(String, String), (SwapCacheEntry, Instant)>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), (SwapCacheEntry, Instant)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

struct SwapCacheEntry {
    setup: Vec<LiquidationIx>,
    swap: LiquidationIx,
    cleanup: Option<LiquidationIx>,
}

/// Get swap instructions with a short-lived cache keyed by (input_mint, output_mint).
/// The quote is always fetched fresh (amount changes per liquidation), but the swap
/// route for the same pair is cached for 5 seconds — saves ~700ms on cache hits.
pub async fn get_cached_swap_instructions(
    quote_response: &Value,
    input_mint: &str,
    output_mint: &str,
    user_pubkey: &str,
) -> Result<(Vec<LiquidationIx>, LiquidationIx, Option<LiquidationIx>)> {
    let key = (input_mint.to_string(), output_mint.to_string());
    {
        let cache = swap_cache().lock().unwrap();
        if let Some((entry, ts)) = cache.get(&key) {
            if ts.elapsed() < Duration::from_secs(5) {
                tracing::debug!("Jupiter swap cache hit: {}→{}", input_mint, output_mint);
                return Ok((entry.setup.clone(), entry.swap.clone(), entry.cleanup.clone()));
            }
        }
    }
    let (setup, swap, cleanup) = get_swap_instructions(quote_response, user_pubkey).await?;
    let mut cache = swap_cache().lock().unwrap();
    cache.insert(key, (SwapCacheEntry { setup: setup.clone(), swap: swap.clone(), cleanup: cleanup.clone() }, Instant::now()));
    // Evict oldest if > 20 entries (memory bound)
    if cache.len() > 20 {
        let oldest = cache.iter().min_by_key(|(_, (_, ts))| *ts).map(|(k, _)| k.clone());
        if let Some(k) = oldest { cache.remove(&k); }
    }
    Ok((setup, swap, cleanup))
}

/// Get a Jupiter quote for input_mint → output_mint.
/// Returns the full quote JSON response.
pub async fn get_quote(
    input_mint: &str,
    output_mint: &str,
    amount: u64,
    slippage_bps: u16,
) -> Result<Value> {
    let client = config::rpc_client();

    let url = format!(
        "{}?inputMint={}&outputMint={}&amount={}&slippageBps={}",
        config::jupiter_quote_url(), input_mint, output_mint, amount, slippage_bps,
    );

    let resp = client.get(&url).send().await?;
    let json: Value = resp.json().await?;

    if json.get("error").is_some() {
        return Err(anyhow!("Jupiter quote error: {}", json));
    }

    Ok(json)
}

/// Get swap instructions from Jupiter for a given quote.
/// Returns (setup_ixs, swap_ix, cleanup_ix).
pub async fn get_swap_instructions(
    quote_response: &Value,
    user_pubkey: &str,
) -> Result<(Vec<LiquidationIx>, LiquidationIx, Option<LiquidationIx>)> {
    let client = config::rpc_client();

    let body = json!({
        "quoteResponse": quote_response,
        "userPublicKey": user_pubkey,
        "wrapAndUnwrapSol": false,
        "dynamicComputeUnitLimit": false,
        "prioritizationFeeLamports": 0,
    });

    let resp = client
        .post(config::jupiter_swap_url())
        .json(&body)
        .send()
        .await?;
    let json: Value = resp.json().await?;

    if json.get("error").is_some() {
        return Err(anyhow!("Jupiter swap error: {}", json));
    }

    let setup = json["setupInstructions"]
        .as_array()
        .map(|arr| arr.iter().map(|ix| jupiter_ix_to_liquidation_ix(ix)).collect::<Result<Vec<_>>>())
        .transpose()?
        .unwrap_or_default();

    let swap = jupiter_ix_to_liquidation_ix(&json["swapInstruction"])?;

    let cleanup = json["cleanupInstruction"]
        .as_object()
        .map(|_| jupiter_ix_to_liquidation_ix(&json["cleanupInstruction"]))
        .transpose()?;

    Ok((setup, swap, cleanup))
}

/// Convert a Jupiter instruction JSON object to our LiquidationIx format.
fn jupiter_ix_to_liquidation_ix(ix: &Value) -> Result<LiquidationIx> {
    let program_id_str = ix["programId"].as_str()
        .ok_or_else(|| anyhow!("Missing programId in Jupiter instruction"))?;
    let program_id = config::pubkey_from_b58(program_id_str)?;

    let accounts: Vec<AccountMeta> = ix["accounts"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|acct| {
                    let pk_str = acct["pubkey"].as_str()
                        .ok_or_else(|| anyhow!("Missing pubkey in Jupiter account"))?;
                    let pubkey = config::pubkey_from_b58(pk_str)?;
                    Ok(AccountMeta {
                        pubkey,
                        is_signer: acct["isSigner"].as_bool().unwrap_or(false),
                        is_writable: acct["isWritable"].as_bool().unwrap_or(false),
                    })
                })
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();

    let data_b64 = ix["data"].as_str()
        .ok_or_else(|| anyhow!("Missing data in Jupiter instruction"))?;
    let data = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        data_b64,
    )?;

    Ok(LiquidationIx {
        program_id,
        accounts,
        data,
    })
}
