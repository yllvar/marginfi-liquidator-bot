# Test Suite

**88 tests total** — 74 unit + 14 wiremock integration, all passing, zero compiler warnings.

## Quick Start

```bash
# Unit tests only (no env vars needed)
cargo test

# Full suite including integration (needs LIQUIDATOR_PRIVATE_KEY)
cargo test -- --ignored --test-threads=1
```

## Structure

```
src/tests/
  mod.rs                 — module declarations
  vectors.rs             — auto-generated live chain test vectors
  config_test.rs         — 7 tests: pubkey_from_b58, constants
  marginfi_test.rs       — 18 tests: I80F48, decoders, health, discriminators, PDA
  flashloan_test.rs      — 31 tests: is_recoverable, find_best_liquidation,
                           end_index patching, profitability, health boundary
  tx_test.rs             — 7 tests: CU instructions, ATA, Jito tip, program ID
  builders_test.rs       — 10 tests: all 6 marginfi instructions, pairs encoding,
                           vault_authority regression
  integration_test.rs    — 15 tests: wiremock-mocked RPC (fetch, simulate,
                           confirm, send fallback, pipeline sim gate, dry run)
```

## Test Groups

### Layer 1 — Pure functions (no mocks)

| File | Coverage | Tests |
|------|----------|-------|
| `marginfi_test.rs` | I80F48 decode (zero/non-zero/first-16), account decode (short/wrong-disc/valid), bank decode, `has_debt`, `compute_maintenance_health` (healthy/unhealthy/empty-banks), discriminators (account/bank/instructions), PDA derivations (vault/vault-authority) | 18 |
| `config_test.rs` | `pubkey_from_b58` (valid/invalid-chars/short), constants (tip/slippage/min-value/timeout) | 7 |
| `flashloan_test.rs` | `is_recoverable` (14 patterns including gas-waste edge cases), `find_best_liquidation` (ok/weights/bank-missing/no-debt/asset-only), `compute_maintenance_health` (multi-balance/zero-boundary), `validate_swap_profitability` (6 tests: normal/zero-out/high-impact/boundary-50%/non-string parse), `end_index` patching (basic/conditional-sequence) | 31 |
| `tx_test.rs` | `build_cu_limit_ix`, `build_cu_price_ix` (both data formats), `build_create_ata_ix`, `build_jito_tip_ix`, `COMPUTE_BUDGET_ID` correctness, Jito tip accounts | 7 |
| `builders_test.rs` | All 6 marginfi instructions (`static`/`initialize`/`start_flashloan`/`liquidate`/`withdraw`/`repay`/`end_flashloan`), liquidate pair count encoding, vault_authority regression (liab bank vs asset bank), repay_all variants | 10 |

### Layer 2 — Wiremock integration

| Test | What it verifies |
|------|------------------|
| `fetch_marginfi_account` x6 | Valid base64, null, not-found, invalid-base64, bad discriminator, too-short |
| `simulate_transaction` x3 | Success, failure, RPC error |
| `confirm_transaction` x2 | Confirmed, finalized |
| `send_transaction` x1 | Helius 403 → fallback chain |
| `pipeline_simulation_failure_blocks_submission` | Gas-waste gate: sim failure → Err, non-recoverable |
| `pipeline_dry_run_all_conditionals` | Full instruction pipeline with dry_run=true |
| `liquidatable_account_is_liquidatable` | Synthetic account builder produces a correctly liquidatable state |

## Gas-Waste Protection (verified)

| Scenario | Behaviour | Tests |
|----------|-----------|-------|
| Simulation execution error | Permanent blacklist (never retry) | `is_recoverable` + pipeline sim gate |
| RPC transport error (429/rate-limit) | Recoverable (retry on next loop) | `is_recoverable` x3 |
| Pipeline sim failure | Blocks submission, returns Err | `test_pipeline_simulation_failure_blocks_submission` |

## Critical Regressions (fixed + tested)

| Bug | Fix | Regression test |
|-----|-----|----------------|
| `COMPUTE_BUDGET_ID` wrong bytes | Corrected base58 decode | `test_compute_budget_id_is_correct` |
| CU data format wrong | Bincode variant indices | `test_cu_limit_ix`, `test_cu_price_ix` |
| u8 field order in liquidate ix | Swapped to on-chain order | `test_liquidate_ix_pairs_encoding` |
| vault_authority PDA from wrong bank | Use liab bank for liquidate | `test_liquidate_ix_vault_authority_is_liab_bank` |

## Dependencies

```toml
[dev-dependencies]
wiremock = "0.6"
```

## Maintain test vectors

```bash
# Fetch fresh chain data and regenerate vectors.rs
python3 scripts/fetch_test_vectors.py
```

Run this if ALTs expire or bank data changes on-chain.
