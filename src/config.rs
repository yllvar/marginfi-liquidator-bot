use std::sync::atomic::AtomicBool;
use std::sync::OnceLock;

#[cfg(test)]
use std::sync::Mutex;

fn build_helius_url(scheme: &str) -> String {
    let key = std::env::var("HELIUS_API_KEY").expect("HELIUS_API_KEY env var is required");
    format!("{}://mainnet.helius-rpc.com/?api-key={}", scheme, key)
}

fn build_helius_rpc_url() -> String {
    build_helius_url("https")
}

fn build_helius_wss_url() -> String {
    build_helius_url("wss")
}

#[cfg(test)]
static TEST_HELIUS_URL: Mutex<Option<&'static str>> = Mutex::new(None);

#[cfg(test)]
pub fn set_test_helius_url(url: String) {
    *TEST_HELIUS_URL.lock().unwrap() = Some(Box::leak(url.into_boxed_str()));
}

/// Return the Helius RPC URL, cached after first construction.
pub fn helius_rpc_url() -> &'static str {
    #[cfg(test)]
    {
        let guard = TEST_HELIUS_URL.lock().unwrap();
        if let Some(url) = *guard {
            return url;
        }
    }
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(build_helius_rpc_url)
}

/// Return the Helius WSS URL, cached after first construction.
pub fn helius_wss_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(build_helius_wss_url)
}

pub const RPC_TIMEOUT_SECS: u64 = 30;

pub const SUBMIT_COOLDOWN_MS: u64 = 1000;

/// Minimum liquidation value in USD. Skip positions below this threshold.
pub const MIN_LIQUIDATION_VALUE_USD: f64 = 1.0;

/// Global dry-run flag. Set by `--dry-run` CLI arg at startup.
pub static DRY_RUN: AtomicBool = AtomicBool::new(false);

/// Global simulate-only flag. Builds tx + simulates, but never submits.
pub static SIMULATE_ONLY: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------------------
// Jupiter API
// ---------------------------------------------------------------------------

#[cfg(test)]
static TEST_JUPITER_QUOTE_URL: Mutex<Option<&'static str>> = Mutex::new(None);
#[cfg(test)]
static TEST_JUPITER_SWAP_URL: Mutex<Option<&'static str>> = Mutex::new(None);

#[cfg(test)]
pub fn set_test_jupiter_quote_url(url: String) {
    *TEST_JUPITER_QUOTE_URL.lock().unwrap() = Some(Box::leak(url.into_boxed_str()));
}

#[cfg(test)]
pub fn set_test_jupiter_swap_url(url: String) {
    *TEST_JUPITER_SWAP_URL.lock().unwrap() = Some(Box::leak(url.into_boxed_str()));
}

/// Jupiter quote URL, overridable in tests.
pub fn jupiter_quote_url() -> &'static str {
    #[cfg(test)]
    {
        let guard = TEST_JUPITER_QUOTE_URL.lock().unwrap();
        if let Some(url) = *guard {
            return url;
        }
    }
    JUPITER_QUOTE_URL
}

/// Jupiter swap URL, overridable in tests.
pub fn jupiter_swap_url() -> &'static str {
    #[cfg(test)]
    {
        let guard = TEST_JUPITER_SWAP_URL.lock().unwrap();
        if let Some(url) = *guard {
            return url;
        }
    }
    JUPITER_SWAP_URL
}

pub const JUPITER_QUOTE_URL: &str = "https://api.jup.ag/swap/v1/quote";
pub const JUPITER_SWAP_URL: &str = "https://api.jup.ag/swap/v1/swap-instructions";
pub const JUPITER_SLIPPAGE_BPS: u16 = 100; // 1% slippage

/// Jito tip in SOL (Normal tier).
pub const JITO_TIP_SOL: f64 = 0.012;

/// Jito Block Engine bundle endpoint (reserved for future use — not currently active).
#[allow(dead_code)]
pub const JITO_BUNDLE_URL: &str = "https://mainnet.block-engine.jito.wtf/api/v1/bundles";

/// Parse a base58 pubkey string into a 32-byte array.
pub fn pubkey_from_b58(s: &str) -> anyhow::Result<[u8; 32]> {
    let bytes = bs58::decode(s).into_vec()?;
    if bytes.len() != 32 {
        return Err(anyhow::anyhow!("invalid pubkey length: {}", bytes.len()));
    }
    let mut pk = [0u8; 32];
    pk.copy_from_slice(&bytes);
    Ok(pk)
}

/// Build a reqwest client with standard timeout.
pub fn rpc_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(RPC_TIMEOUT_SECS))
                .build()
                .expect("reqwest client build")
        })
        .clone()
}
