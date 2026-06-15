# Test Suite Implementation Plan

## Structure

```
src/tests/
  common.rs       — shared helpers, test vector definitions
  marginfi_test.rs — Layer 1: decoders, health, I80F48
  config_test.rs   — Layer 1: pubkey_from_b58
  flashloan_test.rs — Layer 1: find_best_liquidation, is_recoverable, ATA, PDA
  tx_test.rs      — Layer 2: instruction builders, keypair
  builders_test.rs — Layer 2: marginfi instruction builders
  integration_test.rs — Layer 4: mocked HTTP (wiremock feature-gated)
```

No Layer 5/6 files needed — they use existing `--test-cu-only` and `--dry-run`.

---

## Pre-flight: Collect test vectors from live chain

Before any test code, fetch real on-chain blobs once (they're public data):

- [ ] `2t42iyaqTi2Jhvubf4E5er1dFJGwwxdmDi7URzbyczeb` — MarginfiAccount base64
- [ ] 1 bank from `getProgramAccounts` — BankData base64
- [ ] 1 valid blockhash (base58 string)
- [ ] Jupiter quote response (any SOL→USDC, saved as JSON)
- [ ] ALT `2NQsgjsKWLghBLqnGyCuLKAPvwdvKWNtbbXE8Rjn2CBJ` base64
- [ ] Record known PDA outputs for derive_liquidity_vault_pda/authority

These go in `common.rs` as `&[u8]` slices.

---

## Layer 1 — Pure function tests (no HTTP, no mocks)

### I80F48 (marginfi_test.rs)
- [ ] from_le_bytes: zero input → 0.0
- [ ] from_le_bytes: read first 16 bytes of multi-byte slice
- [ ] to_f64: known i128 value → expected f64
- [ ] is_zero: 0 → true, non-zero → false

### pubkey_from_b58 (config_test.rs)
- [ ] valid 44-char base58 → correct decoder
- [ ] short input → Err
- [ ] invalid chars → Err

### MarginfiAccountData::decode (marginfi_test.rs)
- [ ] data too short (< 2312) → Err
- [ ] wrong discriminator (not ACCOUNT_DISCRIMINATOR_ACCOUNT) → Err
- [ ] valid blob from live chain → group matches known, authority matches known, balances correct count, has_debt matches expected

### BankData::decode (marginfi_test.rs)
- [ ] data too short (< 1864) → Err
- [ ] wrong discriminator (not ACCOUNT_DISCRIMINATOR_BANK) → Err
- [ ] valid blob from live chain → mint/decimals/group/weights match known

### compute_maintenance_health (marginfi_test.rs)
- [ ] healthy account (asset > liability) → positive
- [ ] underwater account (liability > asset) → negative
- [ ] account with active flag false on all balances → zero
- [ ] account referencing missing bank → treat zero

### has_debt (marginfi_test.rs)
- [ ] all zero liability_shares → false
- [ ] any non-zero liability_shares → true

### Discriminator constants (marginfi_test.rs)
- [ ] Every DISC_ value matches known hex
- [ ] ACCOUNT_DISCRIMINATOR_BANK matches known value
- [ ] ACCOUNT_DISCRIMINATOR_ACCOUNT matches known value

### find_best_liquidation (flashloan_test.rs)
- [ ] account with one asset + one liability in different banks → returns (asset_bank, liab_bank)
- [ ] account with no debt → Err("no debt")
- [ ] account with asset+liability in same bank → returns (same asset, only different liab pairs)
- [ ] account with multi-bank balances → picks largest pair

### is_recoverable (flashloan_test.rs)
- [ ] msg containing "account not found" → true
- [ ] msg containing "not liquidatable" → true
- [ ] msg containing "no debt" → true
- [ ] msg containing "error sending request" → true
- [ ] msg containing "rate limit" → true
- [ ] msg containing "429" → true
- [ ] msg containing "jupiter" → true
- [ ] msg containing "blockhash" → true
- [ ] msg containing none of the above → false

### derive_associated_token_account (flashloan_test.rs)
- [ ] known wallet + known mint → expected ATA

---

## Layer 2 — Instruction builder tests (no HTTP, no mocks)

### CU instructions (tx_test.rs)
- [ ] build_cu_limit_ix: program_id == COMPUTE_BUDGET_ID, data[0..4] == 2u32, data[4..8] == units
- [ ] build_cu_price_ix: program_id == COMPUTE_BUDGET_ID, data[0..4] == 3u32, data[4..12] == price
- [ ] zero accounts always

### ATA instruction (tx_test.rs)
- [ ] build_create_ata_ix: 6 accounts, correct ordering, correct program_id
- [ ] each account is_signer/is_writable flag correct

### Jito tip instruction (tx_test.rs)
- [ ] build_jito_tip_ix: data[0..4] == 2u32 (SystemProgram Transfer), 2 accounts
- [ ] lamports in data matches input

### Keypair (tx_test.rs)
- [ ] LIQUIDATOR_PRIVATE_KEY env not set → Err
- [ ] invalid base58 → Err
- [ ] valid key → pubkey_bytes matches `Bg8FWQCSB7nwHS6RKamhBJwSkUaPYdfBJo6ZN75MZieW`
- [ ] round-trip: sign message → verify

### Marginfi instruction builders (builders_test.rs)

- [ ] build_initialize_marginfi_account_ix: 6 accounts, DISC_INITIALIZE_ACCOUNT_PDA, account_index in data
- [ ] build_start_flashloan_ix: 3 accounts, DISC_START_FLASHLOAN, end_index in data
- [ ] build_liquidate_ix: 10 fixed + N remaining accounts, DISC_LIQUIDATE, amount + pair counts in data
- [ ] build_withdraw_ix: 8 accounts, DISC_WITHDRAW, amount + withdraw_all encoding
- [ ] build_repay_ix: 7 accounts, DISC_REPAY, amount + repay_all encoding
- [ ] build_end_flashloan_ix: 2 accounts, DISC_END_FLASHLOAN, no data beyond discriminator

---

## Layer 3 — PDA derivation tests

### Liquidity vault PDA (marginfi_test.rs)
- [ ] known bank_pk → expected vault PDA

### Liquidity vault authority PDA (marginfi_test.rs)
- [ ] known bank_pk → expected vault authority PDA

### MarginfiAccount PDA (flashloan_test.rs)
- [ ] group `4qp6Fx6tnZkY5Wropq9wUYgtFxXKwE6viZxFHg3rdAG8` + authority Bg8FWQ... + index 0 → `5ZnGhA45C1adxG6BhGfLMKusCWMsuC5ajgkc1qSKCYPG`

---

## Layer 4 — Integration tests (HTTP mock)

### fetch_marginfi_account (mock Helius getAccountInfo)
- [ ] valid base64 response → MarginfiAccountData parsed
- [ ] null account → Err

### rpc_simulate_transaction (mock Helius simulateTransaction)
- [ ] success response (null err) → Ok with JSON
- [ ] failure (non-null err) → simulation failure path
- [ ] RPC-level error (no result) → RPC error path

### send_transaction_to_rpc (mock Helius + fallback)
- [ ] Helius 200 → returns signature
- [ ] Helius 403 → fallback to public RPC → success
- [ ] both fail → Err

### confirm_transaction (mock getSignatureStatuses)
- [ ] confirmed within timeout → Ok(sig)
- [ ] timeout → Err

### fetch_all_banks (mock getProgramAccounts)
- [ ] 2 banks returned → HashMap with 2 entries
- [ ] empty → empty HashMap

### Jupiter quote / swap (mock Jupiter API)
- [ ] quote response → parsed, cached
- [ ] swap instructions response → (setup, swap, cleanup) instructions

### ALT fetch (mock Helius getAccountInfo)
- [ ] valid ALT response → AddressLookupTableAccount

---

## Layer 5 — Existing smoke test
- [ ] `cargo run -- --test-cu-only` must pass after all changes

---

## Layer 6 — End-to-end dry run
- [ ] `cargo run -- --dry-run` against a known liquidatable account
  - Not automated in CI (needs live RPC + real keys)
  - Manual step: run and verify pipeline reaches simulation

---

## Implementation order

1. Pre-flight: Fetch all test vectors, write to `common.rs`
2. Layer 1: I80F48 + pubkey_from_b58 (pure, trivially testable)
3. Layer 1: Decoders (marginfi.rs) — need test vectors from step 1
4. Layer 1: Health + has_debt + find_best_liquidation + is_recoverable
5. Layer 2: Instruction builders (tx.rs + marginfi.rs)
6. Layer 3: PDA derivations (easy with known inputs)
7. Layer 4: Integration tests (add wiremock to Cargo.toml)
8. Layer 5: Verify --test-cu-only still passes
9. Layer 6: Manual dry-run verification

---

## Dependencies

```toml
[dev-dependencies]
wiremock = "0.6"
```

No rstest — use standard `#[test]` with helper functions for data setup.

Run with: `cargo test`
