use crate::config;

#[test]
fn test_pubkey_from_b58_valid() {
    let pk = config::pubkey_from_b58("Bg8FWQCSB7nwHS6RKamhBJwSkUaPYdfBJo6ZN75MZieW").unwrap();
    assert_eq!(pk.len(), 32);
    let pk2 = config::pubkey_from_b58("11111111111111111111111111111111").unwrap();
    assert_eq!(pk2, [0u8; 32]);
}

#[test]
fn test_pubkey_from_b58_too_short() {
    let err = config::pubkey_from_b58("short").unwrap_err();
    assert!(err.to_string().contains("length") || err.to_string().contains("invalid"));
}

#[test]
fn test_pubkey_from_b58_invalid_chars() {
    let err = config::pubkey_from_b58("!!!invalid!!!").unwrap_err();
    assert!(err.to_string().contains("invalid") || err.to_string().contains("base58"));
}

#[test]
fn test_rpc_timeout_const() {
    assert_eq!(config::RPC_TIMEOUT_SECS, 30);
}

#[test]
fn test_min_liquidation_value() {
    assert_eq!(config::MIN_LIQUIDATION_VALUE_USD, 50.0);
}

#[test]
fn test_jito_tip_sol() {
    assert_eq!(config::JITO_TIP_SOL, 0.012);
}

#[test]
fn test_jupiter_slippage() {
    assert_eq!(config::JUPITER_SLIPPAGE_BPS, 100);
}
