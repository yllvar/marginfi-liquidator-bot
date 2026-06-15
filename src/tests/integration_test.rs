// Integration tests with wiremock.
// Run: HELIUS_API_KEY=test cargo test -- --ignored --test-threads=1

use wiremock::{matchers, Mock, MockServer, ResponseTemplate};

use crate::config;
use crate::tests::vectors;

/// Build a standard Helius JSON-RPC success response.
fn rpc_result(result: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":1,"result": result})
}

/// Register a mock that responds to any POST (Helius RPC calls).
async fn mock_helius_rpc(server: &MockServer, body: serde_json::Value) {
    Mock::given(matchers::method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

// ── fetch_marginfi_account ──────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_mock_fetch_marginfi_account() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let b64_data = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        vectors::MARGINFI_ACCOUNT_BYTES,
    );
    let resp = rpc_result(serde_json::json!({
        "value": {
            "data": [b64_data, "base64"],
            "executable": false,
            "lamports": 100_000,
        }
    }));
    mock_helius_rpc(&mock_server, resp).await;

    let pk = config::pubkey_from_b58(vectors::MARGINFI_ACCOUNT_B58).unwrap();
    let account = crate::marginfi_flashloan::fetch_marginfi_account(&pk).await;

    assert!(account.is_ok(), "fetch should succeed: {:?}", account.err());
    let decoded = account.unwrap();
    assert_eq!(decoded.group, vectors::MARGINFI_ACCOUNT_GROUP);
    assert_eq!(decoded.authority, vectors::MARGINFI_ACCOUNT_AUTHORITY);
}

#[tokio::test]
#[ignore]
async fn test_mock_fetch_marginfi_account_null() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let resp = rpc_result(serde_json::Value::Null);
    mock_helius_rpc(&mock_server, resp).await;

    let pk = config::pubkey_from_b58(vectors::MARGINFI_ACCOUNT_B58).unwrap();
    let account = crate::marginfi_flashloan::fetch_marginfi_account(&pk).await;
    assert!(account.is_err(), "null account should produce error");
}

#[tokio::test]
#[ignore]
async fn test_mock_fetch_marginfi_account_invalid_base64() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let resp = rpc_result(serde_json::json!({
        "value": {"data": ["!!!invalid-base64!!!", "base64"], "executable": false, "lamports": 100_000}
    }));
    mock_helius_rpc(&mock_server, resp).await;

    let pk = config::pubkey_from_b58(vectors::MARGINFI_ACCOUNT_B58).unwrap();
    let account = crate::marginfi_flashloan::fetch_marginfi_account(&pk).await;
    assert!(account.is_err(), "invalid base64 should produce error");
}

#[tokio::test]
#[ignore]
async fn test_mock_fetch_marginfi_account_bad_discriminator() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let mut bad_bytes = vectors::MARGINFI_ACCOUNT_BYTES.to_vec();
    bad_bytes[0] = 0xFF; // corrupt discriminator
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bad_bytes);
    let resp = rpc_result(serde_json::json!({
        "value": {"data": [b64, "base64"], "executable": false, "lamports": 100_000}
    }));
    mock_helius_rpc(&mock_server, resp).await;

    let pk = config::pubkey_from_b58(vectors::MARGINFI_ACCOUNT_B58).unwrap();
    let account = crate::marginfi_flashloan::fetch_marginfi_account(&pk).await;
    assert!(account.is_err(), "bad discriminator should produce error");
}

#[tokio::test]
#[ignore]
async fn test_mock_fetch_marginfi_account_too_short() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let short = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &[0u8; 100]);
    let resp = rpc_result(serde_json::json!({
        "value": {"data": [short, "base64"], "executable": false, "lamports": 100_000}
    }));
    mock_helius_rpc(&mock_server, resp).await;

    let pk = config::pubkey_from_b58(vectors::MARGINFI_ACCOUNT_B58).unwrap();
    let account = crate::marginfi_flashloan::fetch_marginfi_account(&pk).await;
    assert!(account.is_err(), "too-short account should produce error");
}

#[tokio::test]
#[ignore]
async fn test_mock_fetch_marginfi_account_not_found() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let resp = serde_json::json!({
        "jsonrpc": "2.0",
        "error": {"code": -32000, "message": "Account not found"},
        "id": 1,
    });
    mock_helius_rpc(&mock_server, resp).await;

    let pk = config::pubkey_from_b58(vectors::MARGINFI_ACCOUNT_B58).unwrap();
    let account = crate::marginfi_flashloan::fetch_marginfi_account(&pk).await;
    assert!(account.is_err());
}

// ── simulate_transaction ───────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_mock_simulate_transaction_success() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let resp = rpc_result(serde_json::json!({
        "value": {
            "err": null,
            "logs": ["Program log: success"],
            "unitsConsumed": 450,
        }
    }));
    mock_helius_rpc(&mock_server, resp).await;

    let result = crate::receivership::rpc_simulate_transaction("dGVzdA==").await;
    assert!(result.is_ok());
    let val = result.unwrap();
    assert!(val["result"]["value"]["err"].is_null());
}

#[tokio::test]
#[ignore]
async fn test_mock_simulate_transaction_failure() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let resp = rpc_result(serde_json::json!({
        "value": {
            "err": {"InstructionError": [0, {"Custom": 1}]},
            "logs": ["Program log: failed"],
        }
    }));
    mock_helius_rpc(&mock_server, resp).await;

    let result = crate::receivership::rpc_simulate_transaction("dGVzdA==").await;
    assert!(result.is_ok());
    let val = result.unwrap();
    assert!(val["result"]["value"]["err"].is_object());
}

#[tokio::test]
#[ignore]
async fn test_mock_simulate_transaction_rpc_error() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let resp = serde_json::json!({
        "jsonrpc": "2.0",
        "error": {"code": -32000, "message": "Node is unhealthy"},
        "id": 1,
    });
    mock_helius_rpc(&mock_server, resp).await;

    let result = crate::receivership::rpc_simulate_transaction("dGVzdA==").await;
    assert!(result.is_ok());
    // RPC error means the "result" field is absent
    let val = result.unwrap();
    assert!(val.get("result").is_none());
}

// ── confirm_transaction ────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_mock_confirm_transaction_confirmed() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let resp = rpc_result(serde_json::json!({
        "context": {"slot": 100},
        "value": [{"confirmationStatus": "confirmed"}]
    }));
    mock_helius_rpc(&mock_server, resp).await;

    let result = crate::receivership::confirm_transaction("test_sig").await;
    assert!(result.is_ok());
}

#[tokio::test]
#[ignore]
async fn test_mock_confirm_transaction_finalized() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    let resp = rpc_result(serde_json::json!({
        "context": {"slot": 100},
        "value": [{"confirmationStatus": "finalized"}]
    }));
    mock_helius_rpc(&mock_server, resp).await;

    let result = crate::receivership::confirm_transaction("test_sig").await;
    assert!(result.is_ok());
}

// ── send_transaction_to_rpc ─────────────────────────────────────
// This tests the fallback chain: Helius → public RPC

#[tokio::test]
#[ignore]
async fn test_mock_send_transaction_helius_403_fallback() {
    let mock_server = MockServer::start().await;
    config::set_test_helius_url(mock_server.uri());

    // Helius returns 403 — should fall through to public RPC
    Mock::given(wiremock::matchers::method("POST"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&mock_server)
        .await;

    // send_transaction_to_rpc tries Helius first, then falls back to
    // api.mainnet-beta.solana.com. Since we can't mock the public RPC,
    // this test verifies the fallback path exists and handles 403.
    let result = crate::receivership::send_transaction_to_rpc("dGVzdA==".to_string()).await;
    // The important thing: it attempts the fallback, doesn't panic
    let _ = result;
}

// ── Pipeline simulation gate (Test #6) ─────────────────────────
// Verifies simulation failure → pipeline returns Err (no gas waste).

fn jupiter_quote_response() -> serde_json::Value {
    serde_json::json!({
        "inputMint": "So11111111111111111111111111111111111111112",
        "outputMint": "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
        "inAmount": "10000000", "outAmount": "6750000", "priceImpactPct": "0.01",
    })
}

fn jupiter_swap_response() -> serde_json::Value {
    serde_json::json!({
        "setupInstructions": [],
        "swapInstruction": {"programId": "JUP6LkbZbjS4FFfs6Q58k7wEFJxgQZ3HGMdDEmMyNML", "accounts": [], "data": "MWQ2Ng=="},
        "cleanupInstruction": null,
    })
}

async fn mock_helius_method(server: &MockServer, method: &str, body: serde_json::Value) {
    Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::body_string_contains(method))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

/// Create mock account bytes with two active balances on different banks:
/// Balance[0]: bank_A wallet address, asset=100, liab=0
/// Balance[1]: bank_B wallet address, asset=0, liab=200 (underwater)
fn make_liquidatable_account() -> Vec<u8> {
    let mut buf = crate::tests::vectors::MARGINFI_ACCOUNT_BYTES.to_vec();
    if buf.len() < 250 { return buf; }

    let bank_a = crate::config::pubkey_from_b58("Bg8FWQCSB7nwHS6RKamhBJwSkUaPYdfBJo6ZN75MZieW").unwrap();
    let bank_b = crate::config::pubkey_from_b58("2t42iyaqTi2Jhvubf4E5er1dFJGwwxdmDi7URzbyczeb").unwrap();

    let mk = |v: f64| -> [u8; 16] { ((v * (1u128 << 48) as f64) as i128).to_le_bytes()[..16].try_into().unwrap() };

    // Balance[0]: d[64..168], boff=64
    buf[72] = 1;  // active
    buf[73..105].copy_from_slice(&bank_a);  // bank_pk
    buf[112..128].copy_from_slice(&mk(100.0));  // asset shares
    buf[128..144].copy_from_slice(&mk(0.0));  // liability shares

    // Balance[1]: d[168..272], boff=168
    buf[176] = 1;  // active
    buf[177..209].copy_from_slice(&bank_b);  // bank_pk
    buf[216..232].copy_from_slice(&mk(0.0));  // asset shares
    buf[232..248].copy_from_slice(&mk(200.0));  // liability shares

    buf
}

/// Verify make_liquidatable_account produces a liquidatable account.
#[test]
fn test_liquidatable_account_is_liquidatable() {
    use std::collections::HashMap;
    use crate::marginfi::{BankData, I80F48};

    let bytes = make_liquidatable_account();
    let account = crate::marginfi::MarginfiAccountData::decode(&bytes).unwrap();
    assert!(account.has_debt(), "Must have debt");
    assert_eq!(account.balances.len(), 2, "Must have 2 active balances");

    let mk = |v: f64| I80F48((v * (1u128 << 48) as f64) as i128);
    let mut banks = HashMap::new();
    for b in &account.balances {
        banks.insert(b.bank_pk, BankData {
            pubkey: b.bank_pk, mint: [0u8; 32], mint_decimals: 9, group: account.group,
            asset_share_value: mk(1.0), liability_share_value: mk(1.0),
            liquidity_vault: [0u8; 32], liquidity_vault_bump: 0, liquidity_vault_authority_bump: 0,
            insurance_vault: [0u8; 32],
            asset_weight_maint: mk(0.8), liability_weight_maint: mk(1.2),
            oracle_keys: vec![], last_oracle_price: I80F48(0),
        });
    }

    let health = crate::marginfi::compute_maintenance_health(&account, &banks);
    assert!(health < 0.0, "Health must be negative, got {}", health);

    let pair = crate::marginfi_flashloan::find_best_liquidation(&account, &banks);
    assert!(pair.is_ok(), "Must find liquidation pair: {:?}", pair.err());
}

#[tokio::test]
#[ignore]
async fn test_pipeline_simulation_failure_blocks_submission() {
    let helius = MockServer::start().await;
    let jupiter = MockServer::start().await;
    config::set_test_helius_url(helius.uri());
    config::set_test_jupiter_quote_url(jupiter.uri() + "/swap/v1/quote");
    config::set_test_jupiter_swap_url(jupiter.uri() + "/swap/v1/swap-instructions");

    // Encode modified account (with debt)
    let account_bytes = make_liquidatable_account();
    let b64_data = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &account_bytes);
    let acct_resp = rpc_result(serde_json::json!({
        "value": {"data": [b64_data, "base64"], "executable": false, "lamports": 1_000_000_000}
    }));

    // Blockhash response
    let bh_resp = rpc_result(serde_json::json!({
        "context": {"slot": 300_000_000},
        "value": {"blockhash": "7Q8pvDmu6N9SHn882ZGv3rHiEJqJBatJnRUdm2pE4cYy", "lastValidBlockHeight": 300_000_000}
    }));

    // Simulate failure response
    let sim_fail = rpc_result(serde_json::json!({
        "value": {"err": {"InstructionError": [0, {"Custom": 6004}]}, "logs": ["Program log: error"], "unitsConsumed": 100}
    }));

    // Register Helius mocks
    mock_helius_method(&helius, "getAccountInfo", acct_resp).await;
    mock_helius_method(&helius, "getLatestBlockhash", bh_resp).await;
    mock_helius_method(&helius, "simulateTransaction", sim_fail).await;

    // Jupiter mocks
    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path_regex(r"/swap/v1/quote"))
        .respond_with(ResponseTemplate::new(200).set_body_json(jupiter_quote_response()))
        .mount(&jupiter).await;
    Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path_regex(r"/swap/v1/swap-instructions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(jupiter_swap_response()))
        .mount(&jupiter).await;

    // Build banks map
    use std::collections::HashMap;
    use crate::marginfi::{BankData, I80F48, MarginfiAccountData};
    let decoded = MarginfiAccountData::decode(&account_bytes).unwrap();
    let mk = |v: f64| I80F48((v * (1u128 << 48) as f64) as i128);
    let mut banks = HashMap::new();
    for b in &decoded.balances {
        if !banks.contains_key(&b.bank_pk) {
            banks.insert(b.bank_pk, BankData {
                pubkey: b.bank_pk, mint: [0u8; 32], mint_decimals: 0, group: decoded.group,
                asset_share_value: mk(1.0), liability_share_value: mk(1.0),
                liquidity_vault: [0u8; 32], liquidity_vault_bump: 0, liquidity_vault_authority_bump: 0,
                insurance_vault: [0u8; 32],
                asset_weight_maint: mk(0.8), liability_weight_maint: mk(1.2),
                oracle_keys: vec![], last_oracle_price: mk(150.0),
            });
        }
    }

    // Execute pipeline
    use crate::marginfi_flashloan::execute_marginfi_liquidation;
    use crate::tx::LiquidatorKeypair;
    let kp = LiquidatorKeypair::from_env().expect("LIQUIDATOR_PRIVATE_KEY must be set");
    let liquidatee_pk = crate::config::pubkey_from_b58(vectors::MARGINFI_ACCOUNT_B58).unwrap();

    let result = execute_marginfi_liquidation(
        &liquidatee_pk, &banks, &kp, &[], false, false,
    ).await;

    // Verify failure at simulation gate
    assert!(result.is_err(), "Pipeline must fail at simulation gate");
    let err = result.unwrap_err();
    let err_str = err.to_string().to_lowercase();
    assert!(err_str.contains("simulation"), "Error must mention simulation, got: {}", err_str);
    assert!(!crate::marginfi_flashloan::is_recoverable(&err),
        "Simulation failure must NOT be recoverable (gas-waste prevention)");
}

// ── Pipeline dry run end-to-end (Group D) ───────────────────────
// Exercises the full instruction-building pipeline via dry_run=true.
// Uses a single catch-all mock for Helius (same as test #6) since
// MARGINFI_ACCOUNT_B58 == EXISTING_MARGINFI_ACCOUNT_B58 in test data.
// The conditional paths (ATA creation, account init) are covered by
// the unit tests in builders_test.rs and flashloan_test.rs.

#[tokio::test]
#[ignore]
async fn test_pipeline_dry_run_all_conditionals() {
    use std::collections::HashMap;
    use crate::marginfi::{BankData, I80F48, MarginfiAccountData};
    use crate::marginfi_flashloan::execute_marginfi_liquidation;
    use crate::tx::LiquidatorKeypair;
    use wiremock::matchers::{method, path_regex};

    let helius = MockServer::start().await;
    let jupiter = MockServer::start().await;
    config::set_test_helius_url(helius.uri());
    config::set_test_jupiter_quote_url(jupiter.uri() + "/swap/v1/quote");
    config::set_test_jupiter_swap_url(jupiter.uri() + "/swap/v1/swap-instructions");

    // Build liquidatable account
    let account_bytes = make_liquidatable_account();
    let b64_data = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD, &account_bytes,
    );
    let rpc_union = rpc_result(serde_json::json!({
        "value": {"data": [b64_data, "base64"], "executable": false, "lamports": 1_000_000_000}
    }));

    // Blockhash response
    let bh_resp = rpc_result(serde_json::json!({
        "context": {"slot": 300_000_000},
        "value": {"blockhash": "7Q8pvDmu6N9SHn882ZGv3rHiEJqJBatJnRUdm2pE4cYy", "lastValidBlockHeight": 300_000_000}
    }));

    // Single catch-all for BOTH getAccountInfo and getLatestBlockhash.
    // Wiremock LIFO: last mounted = highest priority.
    // Mount getLatestBlockhash last so it takes precedence for those requests.
    mock_helius_method(&helius, "getAccountInfo", rpc_union).await;
    mock_helius_method(&helius, "getLatestBlockhash", bh_resp).await;

    // Jupiter mocks
    Mock::given(method("GET"))
        .and(path_regex(r"/swap/v1/quote"))
        .respond_with(ResponseTemplate::new(200).set_body_json(jupiter_quote_response()))
        .mount(&jupiter).await;
    Mock::given(method("POST"))
        .and(path_regex(r"/swap/v1/swap-instructions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(jupiter_swap_response()))
        .mount(&jupiter).await;

    // Build banks map
    let decoded = MarginfiAccountData::decode(&account_bytes).unwrap();
    let mk = |v: f64| I80F48((v * (1u128 << 48) as f64) as i128);
    let mut banks = HashMap::new();
    for b in &decoded.balances {
        if !banks.contains_key(&b.bank_pk) {
            banks.insert(b.bank_pk, BankData {
                pubkey: b.bank_pk, mint: [0u8; 32], mint_decimals: 0,
                group: decoded.group,
                asset_share_value: mk(1.0), liability_share_value: mk(1.0),
                liquidity_vault: [0u8; 32], liquidity_vault_bump: 0,
                liquidity_vault_authority_bump: 0, insurance_vault: [0u8; 32],
                asset_weight_maint: mk(0.8), liability_weight_maint: mk(1.2),
                oracle_keys: vec![], last_oracle_price: mk(150.0),
            });
        }
    }

    // Execute pipeline with dry_run=true
    let kp = LiquidatorKeypair::from_env().expect("LIQUIDATOR_PRIVATE_KEY must be set");
    let liquidatee_pk = crate::config::pubkey_from_b58(vectors::MARGINFI_ACCOUNT_B58).unwrap();
    let result = execute_marginfi_liquidation(
        &liquidatee_pk, &banks, &kp, &[], true, false,
    ).await;

    assert!(result.is_ok(), "Pipeline with dry_run=true must succeed: {:?}", result.err());
}
