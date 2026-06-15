use std::sync::Mutex;
use solana_sdk::message::AddressLookupTableAccount;
use solana_sdk::pubkey::Pubkey;
use crate::config;

const ALT_PUBKEYS: [&str; 4] = [
    "2NQsgjsKWLghBLqnGyCuLKAPvwdvKWNtbbXE8Rjn2CBJ",
    "7LWcymtf7VJAo6CEdekghPdqavqUtqQSD73f9DjGRn5K",
    "32n7omkcBDkuv8Nbicg1uRmfXuE7XhCRx9tUFxjXPQqa",
    "5exgoTBDmaCRsZh2nWNbr6UvQVofk9PjK2H3SKo6WoBR",
];

const META_SIZE: usize = 56;

pub struct AltManager {
    accounts: Mutex<Vec<AddressLookupTableAccount>>,
}

impl AltManager {
    pub fn new() -> Self {
        Self { accounts: Mutex::new(Vec::with_capacity(4)) }
    }

    pub async fn initialize(&self) {
        let mut accounts = self.accounts.lock().unwrap();
        for alt_b58 in &ALT_PUBKEYS {
            match Self::fetch_alt(alt_b58).await {
                Ok(alt) => {
                    tracing::info!("Loaded ALT: {} ({} addresses)", alt_b58, alt.addresses.len());
                    accounts.push(alt);
                }
                Err(e) => {
                    tracing::warn!("Failed to load ALT {}: {}", alt_b58, e);
                }
            }
        }
    }

    async fn fetch_alt(alt_b58: &str) -> anyhow::Result<AddressLookupTableAccount> {
        let client = config::rpc_client();
        let body = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "getAccountInfo",
            "params": [alt_b58, {"encoding": "base64", "commitment": "confirmed"}]
        });

        // Retry up to 5 times with backoff (Helius rate limits during startup)
        let json: serde_json::Value = {
            let mut backoff = 2u64;
            let mut last_err = String::new();
            let mut result: Option<serde_json::Value> = None;
            for _ in 0..5 {
                if backoff > 1 {
                    tokio::time::sleep(std::time::Duration::from_secs(backoff)).await;
                }
                backoff *= 2;
                let resp = client.post(crate::config::helius_rpc_url()).json(&body).send().await;
                match resp {
                    Ok(r) => match r.json::<serde_json::Value>().await {
                        Ok(j) => {
                            if j.get("error").is_some() {
                                last_err = format!("{:?}", j["error"]);
                                continue;
                            }
                            if j["result"]["value"]["data"][0].as_str().is_some() {
                                result = Some(j);
                                break;
                            }
                            last_err = "ALT data not found in response".to_string();
                        }
                        Err(e) => last_err = e.to_string(),
                    },
                    Err(e) => last_err = e.to_string(),
                }
            }
            result.ok_or_else(|| anyhow::anyhow!("Failed to fetch ALT after 3 retries: {}", last_err))?
        };

        let data_b64 = json["result"]["value"]["data"][0]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("ALT data not found"))?;
        let raw = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            data_b64,
        )?;

        if raw.len() < META_SIZE {
            anyhow::bail!("ALT data too short");
        }
        let addr_bytes = &raw[META_SIZE..];
        if addr_bytes.len() % 32 != 0 {
            anyhow::bail!("ALT addresses not 32-byte aligned");
        }
        let num_addrs = addr_bytes.len() / 32;
        let mut addresses = Vec::with_capacity(num_addrs);
        for i in 0..num_addrs {
            let start = i * 32;
            addresses.push(Pubkey::new_from_array(
                addr_bytes[start..start + 32].try_into().unwrap(),
            ));
        }

        let pk_arr = config::pubkey_from_b58(alt_b58)?;
        let key = Pubkey::new_from_array(pk_arr);

        Ok(AddressLookupTableAccount { key, addresses })
    }

    pub fn get_alts(&self) -> Vec<AddressLookupTableAccount> {
        self.accounts.lock().unwrap().clone()
    }
}
