#!/usr/bin/env python3
"""Phase 1: On-chain verification of Marginfi liquidation bot assumptions."""
import requests, json, base58, hashlib, struct, sys
from solders.pubkey import Pubkey as SoldersPubkey

HELIUS_KEY = "9f88005e-c4b4-4143-b8fb-51fa7ad7efff"
RPC = f"https://mainnet.helius-rpc.com/?api-key={HELIUS_KEY}"
MARGINFI_PROGRAM = "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA"
MARGINFI_GROUP = "4qp6Fx6tnZkY5Wropq9wUYgtFxXKwE6viZxFHg3rdAG8"

def rpc_call(method, params):
    resp = requests.post(RPC, json={"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
    return resp.json()

# ============================================================================
# Phase 1a: Verify vault PDA derivation
# ============================================================================
print("=" * 70)
print("Phase 1a: Vault PDA Derivation Verification")
print("=" * 70)

print("\nLoading banks...")
result = rpc_call("getProgramAccounts", [
    MARGINFI_PROGRAM,
    {"encoding": "base64", "commitment": "confirmed",
     "filters": [{"dataSize": 1864}]}  # BANK_ONCHAIN_SIZE
])

banks = result.get("result", [])
print(f"  Loaded {len(banks)} banks")

# Marginfi constants from the Rust code
LIQUIDITY_VAULT_SEED = b"liquidity_vault"
LIQUIDITY_VAULT_AUTHORITY_SEED = b"liquidity_vault_auth"

def derive_pda(seeds, program_id):
    """Derive a PDA using solders."""
    program_pk = SoldersPubkey.from_string(program_id)
    s = [SoldersPubkey.from_bytes(seed) if isinstance(seed, (bytes, bytearray)) and len(seed) == 32 else seed for seed in seeds]
    pda, bump = SoldersPubkey.find_program_address(
        [seed if isinstance(seed, (bytes, bytearray)) else bytes(seed) for seed in seeds],
        program_pk
    )
    return str(pda), bump

def decode_bank(data_b64):
    raw = base58.b58decode(data_b64) if len(data_b64) < 100 else __import__('base64').b64decode(data_b64)
    # Actually the data is base64
    raw = __import__('base64').b64decode(data_b64)
    if len(raw) < 1864:
        return None
    d = raw[8:]  # skip 8B discriminator
    
    def pk_at(off):
        return SoldersPubkey.from_bytes(d[off:off+32])
    
    mint = str(pk_at(0))
    mint_decimals = d[32]
    group = str(pk_at(33))
    liquidity_vault = str(pk_at(104))
    insurance_vault = str(pk_at(138))
    
    return {
        "mint": mint,
        "mint_decimals": mint_decimals,
        "group": group,
        "liquidity_vault": liquidity_vault,
        "insurance_vault": insurance_vault,
        "pubkey_bytes": d[0:32],
    }

mismatches = 0
checked = 0
for acct in banks[:50]:  # Check first 50 banks
    pubkey_str = acct["pubkey"]
    data_b64 = acct["account"]["data"][0]
    bank = decode_bank(data_b64)
    if not bank:
        continue
    checked += 1
    
    bank_pk = SoldersPubkey.from_string(pubkey_str)
    bank_pk_bytes = bytes(bank_pk)
    
    # Derive vault PDA using our Rust code's seeds
    seeds = [LIQUIDITY_VAULT_SEED, bank_pk_bytes]
    derived_vault, _ = SoldersPubkey.find_program_address(
        seeds,
        SoldersPubkey.from_string(MARGINFI_PROGRAM)
    )
    derived_vault_str = str(derived_vault)
    
    # Derived vault authority
    seeds_auth = [LIQUIDITY_VAULT_AUTHORITY_SEED, bank_pk_bytes]
    derived_auth, _ = SoldersPubkey.find_program_address(
        seeds_auth,
        SoldersPubkey.from_string(MARGINFI_PROGRAM)
    )
    derived_auth_str = str(derived_auth)
    
    stored_vault = bank["liquidity_vault"]
    
    if derived_vault_str != stored_vault:
        print(f"  MISMATCH bank={pubkey_str}")
        print(f"    stored vault: {stored_vault}")
        print(f"    derived vault: {derived_vault_str}")
        mismatches += 1
    elif checked <= 3:
        print(f"  OK bank={pubkey_str[:12]}... vault={stored_vault[:12]}... (matches)")

print(f"\n  Checked {checked} banks, {mismatches} mismatches")
if mismatches == 0:
    print("  ✅ Vault PDA derivation is CORRECT for all checked banks")
else:
    print(f"  ❌ FOUND {mismatches} MISMATCHES — fix derive_liquidity_vault_pda seeds")

# ============================================================================
# Phase 1b: Verify InitializeMarginfiAccount discriminator
# ============================================================================
print("\n" + "=" * 70)
print("Phase 1b: InitializeMarginfiAccount Discriminator Verification")
print("=" * 70)

INIT_DISC = bytes.fromhex("5f46289ab22ac501")
print(f"\n  Computed discriminator: {INIT_DISC.hex()} (from sha256(\"global:initialize_marginfi_account\"))")

# Look for recent txs with this discriminator
# Search tx signatures from the Marginfi program
result = rpc_call("getSignaturesForAddress", [
    MARGINFI_PROGRAM,
    {"limit": 100}
])
sigs = result.get("result", [])
print(f"  Got {len(sigs)} recent signatures")

found_init = False
for entry in sigs:
    sig = entry["signature"]
    tx_result = rpc_call("getTransaction", [
        sig,
        {"encoding": "jsonParsed", "maxSupportedTransactionVersion": 0, "commitment": "confirmed"}
    ])
    tx_data = tx_result.get("result")
    if not tx_data:
        continue
    
    # Check instructions for our discriminator
    msg = tx_data.get("transaction", {}).get("message", {})
    for ix in msg.get("instructions", []):
        if ix.get("programId") != MARGINFI_PROGRAM:
            continue
        # The data is base58 encoded in JSON parsing
        data_b58 = ix.get("data", "")
        try:
            decoded = base58.b58decode(data_b58)
        except:
            continue
        if len(decoded) >= 8 and decoded[:8] == INIT_DISC:
            print(f"  ✅ FOUND! Tx {sig} calls initialize_marginfi_account!")
            print(f"  Instruction accounts: {json.dumps(ix.get('accounts', []), indent=2)}")
            found_init = True
            break
        # Also check for the inner instructions
        inner = tx_data.get("meta", {}).get("innerInstructions", [])
        for inner_group in inner:
            for inner_ix in inner_group.get("instructions", []):
                if inner_ix.get("programId") != MARGINFI_PROGRAM:
                    continue
                inner_data_b58 = inner_ix.get("data", "")
                try:
                    inner_decoded = base58.b58decode(inner_data_b58)
                except:
                    continue
                if len(inner_decoded) >= 8 and inner_decoded[:8] == INIT_DISC:
                    print(f"  ✅ FOUND! Tx {sig} calls initialize_marginfi_account (inner ix)!")
                    found_init = True
                    break
    if found_init:
        break
    # Sleep to avoid rate limits

if not found_init:
    print("  ⚠️  Not found in 100 recent txs. Could still exist — try different ix name variants:")
    for variant in ["InitializeMarginfiAccount", "init_marginfi_account"]:
        h = hashlib.sha256(f"global:{variant}".encode()).hexdigest()[:16]
        print(f"    {variant}: {h}")
    print("  Suggestion: check the v2 source for the exact instruction function name")
    print(f"  or try to call it directly with a test instruction")

# ============================================================================
# Phase 1c: Find & parse a liquidation transaction
# ============================================================================
print("\n" + "=" * 70)
print("Phase 1c: Liquidation Tx Reconstruction")
print("=" * 70)

LIQUIDATE_DISC = bytes.fromhex("d6a997d5fba756db")
END_FLASHLOAN_DISC = bytes.fromhex("697cc96a9902089c")
WITHDRAW_DISC = bytes.fromhex("24484a13d2d2c0c0")
REPAY_DISC = bytes.fromhex("4fd1acb1de33ad97")
START_FLASHLOAN_DISC = bytes.fromhex("0e8321dc51bab46b")

print(f"\n  Searching for liquidation txs in {len(sigs)} recent sigs...")
found_flashloan = False

for entry in sigs:
    sig = entry["signature"]
    tx_result = rpc_call("getTransaction", [
        sig,
        {"encoding": "jsonParsed", "maxSupportedTransactionVersion": 0, "commitment": "confirmed"}
    ])
    tx_data = tx_result.get("result")
    if not tx_data:
        continue
    
    msg = tx_data.get("transaction", {}).get("message", {})
    acct_keys = [a for a in msg.get("accountKeys", [])]
    
    has_liquidate = False
    has_start_fl = False
    has_end_fl = False
    
    for ix in msg.get("instructions", []):
        if ix.get("programId") != MARGINFI_PROGRAM:
            continue
        data_b58 = ix.get("data", "")
        try:
            decoded = base58.b58decode(data_b58)
        except:
            continue
        if len(decoded) >= 8:
            disc = decoded[:8]
            if disc == LIQUIDATE_DISC:
                has_liquidate = True
            if disc == START_FLASHLOAN_DISC:
                has_start_fl = True
                start_fl_data = decoded
            if disc == END_FLASHLOAN_DISC:
                has_end_fl = True
    
    if has_liquidate and has_start_fl:
        print(f"\n  ✅ Found flashloan liquidation tx: {sig}")
        print(f"  Block: {tx_data.get('slot', '?')}")
        
        # Parse all instructions in detail
        print(f"\n  --- Transaction Instructions ---")
        for i, ix in enumerate(msg.get("instructions", [])):
            prog = ix.get("programId", "")
            accounts = ix.get("accounts", [])
            data_b58 = ix.get("data", "")
            try:
                decoded_data = base58.b58decode(data_b58)
            except:
                decoded_data = b""
            
            # Determine instruction type
            ix_type = prog
            if prog == MARGINFI_PROGRAM and len(decoded_data) >= 8:
                disc = decoded_data[:8]
                if disc == START_FLASHLOAN_DISC:
                    ix_type = "StartFlashloan"
                elif disc == LIQUIDATE_DISC:
                    ix_type = "Liquidate"
                elif disc == WITHDRAW_DISC:
                    ix_type = "Withdraw"
                elif disc == REPAY_DISC:
                    ix_type = "Repay"
                elif disc == END_FLASHLOAN_DISC:
                    ix_type = "EndFlashloan"
                elif disc == bytes.fromhex("5f46289ab22ac501"):
                    ix_type = "InitializeMarginfiAccount"
                else:
                    ix_type = f"Marginfi({disc.hex()})"
            elif prog == "ComputeBudget111111111111111111111111111111":
                ix_type = "ComputeBudget"
            elif prog == "JUP6LkbZbjS1jKKwapdHX74Bt5sA4niRDp6RCnSRJQ4":
                ix_type = "Jupiter"
            
            resolved = []
            for acct_idx in accounts:
                if isinstance(acct_idx, int) and acct_idx < len(acct_keys):
                    resolved.append(acct_keys[acct_idx])
                else:
                    resolved.append(f"idx={acct_idx}")
            
            print(f"\n  [{i}] {ix_type}")
            print(f"      accounts ({len(resolved)}): {', '.join(a[:16] for a in resolved)}")
            if prog == MARGINFI_PROGRAM and len(decoded_data) >= 8:
                disc = decoded_data[:8]
                rest = decoded_data[8:]
                if disc == START_FLASHLOAN_DISC and len(rest) >= 8:
                    end_idx = struct.unpack("<Q", rest[:8])[0]
                    print(f"      end_index={end_idx}")
                elif disc == LIQUIDATE_DISC and len(rest) >= 10:
                    amount = struct.unpack("<Q", rest[:8])[0]
                    liq_count = rest[8]
                    lte_count = rest[9]
                    print(f"      asset_amount={amount}, liquidator_pairs={liq_count}, liquidatee_pairs={lte_count}")
                elif disc == WITHDRAW_DISC and len(rest) >= 9:
                    amount = struct.unpack("<Q", rest[:8])[0]
                    opt_flag = rest[8]
                    withdraw_all = rest[9] if len(rest) > 9 else 0
                    print(f"      amount={amount}, opt_flag={opt_flag}, withdraw_all={withdraw_all}")
                elif disc == REPAY_DISC and len(rest) >= 9:
                    amount = struct.unpack("<Q", rest[:8])[0]
                    opt_flag = rest[8]
                    repay_all = rest[9] if len(rest) > 9 else 0
                    print(f"      amount={amount}, opt_flag={opt_flag}, repay_all={repay_all}")
        
        # Also check inner instructions for Jupiter swap
        print(f"\n  --- Inner Instructions (Jupiter swap) ---")
        inner_groups = tx_data.get("meta", {}).get("innerInstructions", [])
        for inner_group in inner_groups:
            idx = inner_group.get("index")
            for inner_ix in inner_group.get("instructions", []):
                prog = inner_ix.get("programId", "")
                if prog == "JUP6LkbZbjS1jKKwapdHX74Bt5sA4niRDp6RCnSRJQ4":
                    print(f"    Jupiter inner (post-ix {idx})")
        
        found_flashloan = True
        break

if not found_flashloan:
    print("  ⚠️  No flashloan liquidation found in 100 recent sigs")
    print("  Trying deeper search...")
    # Try more sigs
    result = rpc_call("getSignaturesForAddress", [
        MARGINFI_PROGRAM,
        {"limit": 1000}
    ])
    all_sigs = result.get("result", [])
    print(f"  Got {len(all_sigs)} total sigs, scanning for liquidations...")
    
    for entry in all_sigs[100:]:
        sig = entry["signature"]
        tx_result = rpc_call("getTransaction", [
            sig,
            {"encoding": "jsonParsed", "maxSupportedTransactionVersion": 0, "commitment": "confirmed"}
        ])
        tx_data = tx_result.get("result")
        if not tx_data:
            continue
        
        msg = tx_data.get("transaction", {}).get("message", {})
        for ix in msg.get("instructions", []):
            if ix.get("programId") != MARGINFI_PROGRAM:
                continue
            data_b58 = ix.get("data", "")
            try:
                decoded = base58.b58decode(data_b58)
            except:
                continue
            if len(decoded) >= 8 and decoded[:8] == LIQUIDATE_DISC:
                print(f"\n  ✅ Found liquidation tx: {sig}")
                print(f"  Block: {tx_data.get('slot', '?')}")
                found_flashloan = True
                break
        if found_flashloan:
            break

if not found_flashloan:
    print("\n  ❌ No liquidation txs found in recent history")
    print("  This is expected — liquidations are rare events")

print("\nDone.")
