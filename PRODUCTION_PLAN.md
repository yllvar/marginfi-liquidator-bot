# Marginfi Liquidation Bot — Production Status & Diagnostics

## Current State

**Bot is STOPPED** — 0 replicas, all deployments manually deleted. All 4 known root-cause bugs (Bug A-D) have been fixed and verified via regression tests.

### What Was Found & Fixed

| Bug | Root Cause | Impact | Fixed |
|-----|-----------|--------|-------|
| **Bug A** | `COMPUTE_BUDGET_ID` constant (`tx.rs:178`) had wrong bytes — decoded to `dWsMqxb...` instead of `ComputeBudget1111...` | Every CU budget instruction targeted a non-existent program → `ProgramAccountNotFound` at tx validation. **52+ txs failed at validation before any instruction executed.** | ✅ Corrected bytes to match `ComputeBudget111111111111111111111111111111` |
| **Bug B** | CU instruction data used single-byte discriminators (0x00, 0x01) instead of bincode 4-byte variant indices (2u32, 3u32) | Would have triggered `InvalidInstructionData` from ComputeBudget at runtime if Bug A were fixed alone. Data lengths were also wrong (5B/9B instead of 8B/12B). | ✅ Changed to use `variant_index.to_le_bytes()` + payload (8B for CU limit, 12B for CU price) |
| **Bug C** | u8 field order swapped in `build_liquidate_ix` — liquidator pairs pushed before liquidatee pairs | On-chain expects liquidatee accounts first → every liquidation would decode oracle counts incorrectly | ✅ Fields reordered to match on-chain source |
| **Bug D** | vault_authority PDA derived from asset bank, but on-chain derives from liability bank | Every liquidate instruction used wrong vault PDAs | ✅ Changed to derive all liquidate vault PDAs from liab bank |

### Verification

All bugs verified via targeted regression tests:

```
cargo test -- test_build_liquidate_ix test_cu_limit_ix test_cu_price_ix \
               test_liquidate_ix_vault_authority_is_liab_bank
```

### Remaining Unknowns

| Issue | Status |
|-------|--------|
| ATA creation in pipeline | ✅ TESTED via wiremock integration (pipeline dry_run with one ATA existing, one missing) + builder unit test |
| MarginfiAccount init path | ✅ TESTED via builder unit test (`build_initialize_marginfi_account_ix` with correct discriminator) |
| Jupiter swap pipeline | ✅ TESTED via wiremock integration (full pipeline with mocked quote + swap instructions) |
| Flashloan pipeline | ✅ TESTED via wiremock integration (full 15-step pipeline with dry_run=true exercises all instruction building) |
| Profitability check | ✅ TESTED via 6 unit tests (`validate_swap_profitability`: normal, zero-out, high-impact, boundary, malformed JSON) |
| end_index patching | ✅ TESTED via 2 unit tests (basic and conditional-sequence variants) |
| Health = 0 boundary | ✅ TESTED via unit test (asset = liability → health = 0.0) |
| Race conditions | ⚠️ UNTESTED — Front-running, stale blockhash, bank cache staleness, concurrent liquidations. |
| Real liquidation value | ⚠️ UNTESTED — Bot has never successfully liquidated. Actual profitability unknown. |

## Diagnostic Plan

### Next Steps

1. **Set `DRY_RUN=true`**, deploy, start bot at 1 replica
2. Wait for a liquidatable Marginfi account (polling fallback fires every 5 min)
3. Check `SIMULATION FAILED` or `Simulation OK` logs
4. If simulation fails: pipeline will dump diagnostic info for the failing instruction
5. If simulation passes: examine the built tx, evaluate if real submission would succeed
6. Fix any new issues found, test with `--test-cu-only` or dry-run
7. Only then consider LIVE mode

## Configuration Reference

### Tip Tiers

| Tier | Value (SOL) | When to Use |
|------|-------------|-------------|
| Economy | 0.010 | Low competition |
| Normal | 0.012 | Default — currently used |
| Aggressive | 0.035 | Competitive |
| Maximum | 0.080 | Maximum priority |

### Constants

| Constant | Value | Notes |
|----------|-------|-------|
| `MIN_LIQUIDATION_VALUE_USD` | 50.0 | Skip dust positions |
| `SUBMIT_COOLDOWN_MS` | 1000 | Rate limit |
| `RPC_TIMEOUT_SECS` | 30 | HTTP timeout |
| CU limit | 1,400,000 | Per tx |
| CU price | 10,000 microlamports/CU | 0.01 SOL per 1M CU |

## Quick Reference

```bash
# Run unit tests (no env vars needed)
cargo test

# Run full test suite (needs LIQUIDATOR_PRIVATE_KEY)
cargo test -- --ignored --test-threads=1

# Dry-run (no gas, builds tx but doesn't submit)
cargo run -- --dry-run

# Deploy new code
railway up

# Start bot (1 replica us-east)
railway scale us-east=1

# Stop bot (all regions)
railway scale us-east=0 us-west=0

# Follow logs
railway logs -f

# Set env vars
railway variables set KEY=VALUE
```

## Resources

- Wallet: `Bg8FWQCSB7nwHS6RKamhBJwSkUaPYdfBJo6ZN75MZieW` (~1.525 SOL)
- Project (Railway): `marginfi-liquidator` (ID: c9bcf598)
- Service: `marginfi-liquidator` (ID: 04102fe8)
- Marginfi program: `MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA`
- Existing MarginfiAccount: `2t42iyaqTi2Jhvubf4E5er1dFJGwwxdmDi7URzbyczeb`
