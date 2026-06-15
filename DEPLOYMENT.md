# Marginfi Liquidation Bot — Deployment & Operations

**Status: STOPPED** — 0 replicas across all regions. All deployments manually deleted.

## What's Deployed

**Service**: `marginfi-liquidator` on project `marginfi-liquidator` (ID: `c9bcf598`).

### Infrastructure

| Component | Detail |
|-----------|--------|
| Runtime | Multi-stage Docker image (`rust:slim-bookworm` → `debian:bookworm-slim`), ~22s release build |
| Hosting | Railway Metal builder, deployed via `railway up` from `marginfi-liquidator/` |
| Source | Tarball upload (no GitHub repo connection — avoids root Dockerfile conflict) |
| Builder | DOCKERFILE (Railway auto-detects it in the uploaded archive) |
| Restart | ON_FAILURE, 3 retries |
| Reference source | Marginfi v2 repo: `https://github.com/0dotxyz/marginfi-v2` |

### Monitoring Flow

```
                         ┌─ Backfill getSignaturesForAddress (50 sigs, ~2s)
                         │      
Helius WSS ──→ logsSubscribe ──→ main.rs ──→ marginfi_flashloan::execute()
                    ↑                          │
              Polling fallback          SimulateTransaction (0 gas)
              (every 5 min,             Jito tx → Helius RPC (fallback)
               getProgramAccounts)              
                                         Confirm (60s timeout)
```

- **WebSocket channel**: Helius `logsSubscribe` for real-time Marginfi program log mentions. Drained before backfill in each loop iteration.
- **Polling fallback**: `getProgramAccounts` scans ALL Marginfi accounts every 5 min, decodes each, computes maintenance health, and sends underwater accounts to the pipeline.
- **Backfill**: Scans 50 most recent Marginfi signatures via `getSignaturesForAddress`, extracts account pubkeys, batch-decodes MarginfiAccounts via `getMultipleAccounts`. Completes in ~2s.
- **Bank cache**: 430 banks decoded from on-chain data (1864 bytes each), refreshed every 5 min.
- **Jupiter quotes**: Fetched live via `get_quote()` + `get_swap_instructions()` — no cache layer.
- **Jito tip**: Normal tier (0.012 SOL). 4 tip tiers defined (Economy=0.010, Normal=0.012, Aggressive=0.035, Maximum=0.080).

### Dedup Strategy

| State | Behaviour |
|-------|-----------|
| `processed` | Account successfully liquidated — never retried (never cleared) |
| `failed` | Account had non-recoverable error — never retried (never cleared) |
| `in_flight` | Account currently being processed — prevents concurrent attempts (released on completion) |

Recoverable errors (healthy account, stale data, zero debt, etc.) release the account from `in_flight`. Non-recoverable errors (simulation failure, submission failure) mark as `failed`.

### Pipeline (13 steps)

| Step | Operation | What It Does |
|------|-----------|-------------|
| 1 | Re-fetch | `getAccountInfo` for fresh on-chain liquidatee state |
| 2 | Health check | `maintenance_health < 0` required |
| 3 | Best pair | Find asset/liability pair with max liquidatable amount |
| 4 | Size filter | Skip if estimated value < $50 USD |
| 5 | MarginfiAccount | Use existing `2t42iyaq...` for main group, derive PDA for others |
| 6 | ATA check | Derive + verify collateral & debt ATAs via `getAccountInfo` |
| 7 | Remaining | Build oracle + observation pair account list |
| 8 | Jupiter quote | Fetch swap quote for collateral → debt token via Jupiter API |
| 9 | Profitability check | `validate_swap_profitability`: skip if zero out-amount or price impact > 50% |
| 10 | Assemble | CU budget → [ATA create] → [MarginfiAccount init] → StartFlashloan → Liquidate → Withdraw → Jupiter swap (setup ×N, swap, cleanup) → Repay → EndFlashloan → Jito tip. Patches `end_index` in StartFlashloan. |
| 11 | Build v0 tx | `try_compile` with 4 ALTs, sign |
| 12 | Pre-submit | Liquidatee `getAccountInfo` (detect front-running) |
| 13 | Simulate | `simulateTransaction` (0 gas). Logs all accounts on failure, skips submission |
| 14 | Submit | Jito tx → Helius RPC (fallback chain) |
| 15 | Confirm | `getSignatureStatuses` polling up to 60s |

### Key Addresses

| Address | Purpose |
|---------|---------|
| `MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA` | Marginfi Program |
| `4qp6Fx6tnZkY5Wropq9wUYgtFxXKwE6viZxFHg3rdAG8` | Main Marginfi Group |
| `2t42iyaqTi2Jhvubf4E5er1dFJGwwxdmDi7URzbyczeb` | Existing MarginfiAccount (keypair-based, main group) |
| `5ZnGhA45C1adxG6BhGfLMKusCWMsuC5ajgkc1qSKCYPG` | PDA MarginfiAccount (for non-main groups) |
| `Bg8FWQCSB7nwHS6RKamhBJwSkUaPYdfBJo6ZN75MZieW` | Liquidator wallet (~1.525 SOL) |
| `JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4` | Jupiter Aggregator (swap program) |

### ALTs (Address Lookup Tables)

4 ALTs loaded at startup for v0 transactions (797 combined addresses):

| ALT Pubkey | Addresses |
|------------|-----------|
| `2NQsgjsKWLghBLqnGyCuLKAPvwdvKWNtbbXE8Rjn2CBJ` | 252 |
| `7LWcymtf7VJAo6CEdekghPdqavqUtqQSD73f9DjGRn5K` | 242 |
| `32n7omkcBDkuv8Nbicg1uRmfXuE7XhCRx9tUFxjXPQqa` | 51 |
| `5exgoTBDmaCRsZh2nWNbr6UvQVofk9PjK2H3SKo6WoBR` | 252 |

### Operations

```bash
# Deploy new code
railway up

# Start the bot (1 replica us-east)
railway scale us-east=1

# Stop the bot (all regions)
railway scale us-east=0 us-west=0

# View logs
railway logs -f

# Set env vars
railway variables set KEY=VALUE
```

### Environment Variables

| Variable | Required | Description |
|----------|----------|-------------|
| `HELIUS_API_KEY` | Yes | Helius RPC/WS API key |
| `LIQUIDATOR_PRIVATE_KEY` | Yes | Base58-encoded private key |
| `DRY_RUN` | No | Set to `true` to enable dry-run mode (builds tx but doesn't submit) |

### Running Tests

```bash
cargo test                    # unit tests only (no env vars needed)
cargo test -- --ignored --test-threads=1  # full suite (needs LIQUIDATOR_PRIVATE_KEY)
```

88 tests total (74 unit + 14 integration). Integration tests use wiremock (no live RPC).

### Known Issues

1. ~~**All 50 failed txs (ProgramAccountNotFound):**~~ **FIXED.** Root cause was two bugs in `tx.rs`:
   - **Bug A**: `COMPUTE_BUDGET_ID` constant contained wrong bytes (decoded to `dWsMqxbAdJUw...` instead of `ComputeBudget111111111111111111111111111111`). Every CU budget instruction targeted a non-existent program → `ProgramAccountNotFound` at validation.
   - **Bug B**: CU instruction data used wrong format (single-byte discriminators instead of 4-byte bincode variant indices). Would have caused `InvalidInstructionData` if Bug A were fixed in isolation.
   - Verified by regression tests in `tx_test.rs`.
2. **Wallet balance:** 1.5256 SOL. Gas lost: ~0.00026 SOL across 52+ failed submissions (all pre-fix).
3. **Test suite:** 88 tests (74 unit + 14 integration), all passing, zero compiler warnings, 13 Clippy style suggestions.

### Verifying Deployment

```bash
railway logs | grep "Starting Marginfi"
# Expected: "Starting Marginfi Liquidation Bot (LIVE)"

railway logs | grep "Liquidator wallet"
# Expected: "Liquidator wallet: Bg8FWQCSB7nwHS6RKamhBJwSkUaPYdfBJo6ZN75MZieW"

railway logs | grep "Loaded"
# Expected: "Loaded 430 banks", "Loaded 4 ALTs"
```
