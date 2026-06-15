"""
Live snapshot: count currently liquidatable Marginfi accounts.
Uses share ratios directly (no bank share price needed — cancel out when same bank).
"""
import requests, time, base64, base58, json

HELIUS_RPC = "https://mainnet.helius-rpc.com/?api-key=9f88005e-c4b4-4143-b8fb-51fa7ad7efff"
MARGINFI_PROGRAM = "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA"
MARGINFI_DISC = bytes([0x43, 0xb2, 0x82, 0x6d, 0x7e, 0x72, 0x1c, 0x2a])
MAX_BALANCES = 27
BALANCE_SIZE = 64

# For USD estimation, use Jupiter price API
JUPITER_PRICE = "https://quote-api.jup.ag/v6/price?ids=SOL,USDC,USDT"

def rpc(method, params):
    resp = requests.post(HELIUS_RPC, json={
        "jsonrpc": "2.0", "id": 1, "method": method, "params": params
    }, timeout=300)
    data = resp.json()
    if "error" in data:
        raise Exception(f"RPC error: {data['error']}")
    return data.get("result")

def get_prices():
    prices = {"SOL": 75.0, "USDC": 1.0}
    try:
        resp = requests.get(JUPITER_PRICE, timeout=10)
        data = resp.json()
        for token, info in data.get("data", {}).items():
            if token in prices:
                prices[token] = info.get("price", prices[token])
        print(f"  Jupiter prices: SOL=${prices['SOL']:.2f}, USDC=${prices['USDC']:.4f}")
    except Exception as e:
        print(f"  Jupiter API: {e}, using defaults $75/$1")
    return prices

def main():
    print("Marginfi Liquidation Snapshot (Share-Ratio Mode)")
    print("=" * 55)
    t0 = time.time()

    print("\n[1/3] Prices...")
    prices = get_prices()

    print("\n[2/3] Fetching Marginfi accounts...")
    t1 = time.time()
    accts = rpc("getProgramAccounts", [MARGINFI_PROGRAM, {
        "encoding": "base64",
        "filters": [{"dataSize": 2312}]
    }])
    print(f"  Received {len(accts):,} accounts in {time.time() - t1:.0f}s")

    total = len(accts)
    with_debt = 0
    liquidatable = 0
    multi_bank_liq = 0  # liquidatable but multi-bank
    seen = 0

    # Distribution tracking
    debt_buckets = {}
    collateral_buckets = {}
    hf_buckets = {}

    for i, a in enumerate(accts):
        if i % 100000 == 0 and i > 0:
            print(f"  Progress: {i:,}/{total:,} ({100*i//total}%)...")

        raw = base64.b64decode(a["account"]["data"][0])
        if raw[:8] != MARGINFI_DISC:
            continue

        flags = int.from_bytes(raw[1800:1808], "little", signed=False)
        if flags & 16:
            continue

        # Extract balances
        balances = []
        for j in range(MAX_BALANCES):
            off = 72 + j * BALANCE_SIZE
            bid = raw[off:off + 32]
            if bid == b'\x00' * 32:
                continue
            a_sh = int.from_bytes(raw[off + 32:off + 48], "little", signed=False)
            l_sh = int.from_bytes(raw[off + 48:off + 64], "little", signed=False)
            balances.append((bid, a_sh, l_sh))

        if not any(li > 0 for _, _, li in balances):
            continue
        with_debt += 1

        # Compute health factor using share ratio
        # For positions using the SAME bank for asset and liability, this is exact.
        total_asset_shares = sum(a_s for _, a_s, _ in balances)
        total_liab_shares = sum(l_s for _, _, l_s in balances)
        
        if total_liab_shares == 0:
            continue

        # Track number of unique banks
        unique_banks = set(bid for bid, a_s, _ in balances if a_s > 0)
        unique_banks |= set(bid for bid, _, l_s in balances if l_s > 0)
        
        # Share-ratio HF (exact when same bank for all, approximate otherwise)
        if total_asset_shares > total_liab_shares:
            continue  # HF > 1.0 (not liquidatable)
        
        hf = total_asset_shares / total_liab_shares
        
        if hf >= 1.0:
            continue

        liquidatable += 1
        is_multi = len(unique_banks) > 1
        if is_multi:
            multi_bank_liq += 1

        # Sample: get liability token estimate using first bank's share value
        if liquidatable <= 100:
            for bid, a_s, l_s in balances:
                if l_s > 0:
                    # bucketing by liability shares magnitude
                    bucket = 10 ** (len(str(l_s)) - 1)
                    if bucket < 10: bucket = 1
                    if bucket > 10**38: bucket = 10**38
                    debt_buckets[bucket] = debt_buckets.get(bucket, 0) + 1
                    break  # first liability only

        if seen < 10:
            auth = base58.b58encode(raw[40:72]).decode()[:12]
            banks_str = f"{len(unique_banks)} banks" if is_multi else "1 bank"
            print(f"    [#{liquidatable:>5}] HF={hf:.4f}  a_sh={total_asset_shares:>20}  "
                  f"l_sh={total_liab_shares:>20}  {banks_str}  {auth}")
            seen += 1
        elif seen == 10:
            print(f"    ... (suppressing detail)")
            seen += 1

    elapsed = time.time() - t0
    print("\n" + "=" * 55)
    print(f"RESULTS ({elapsed:.0f}s)")
    print("=" * 55)
    print(f"  Total Marginfi accounts:    {total:>8,}")
    print(f"  With debt:                  {with_debt:>8,} ({100*with_debt/total:.1f}%)")
    print(f"  LIQUIDATABLE (ratio HF<1):  {liquidatable:>8,}")
    if multi_bank_liq > 0:
        print(f"    of which multi-bank:      {multi_bank_liq:>8,} ({100*multi_bank_liq/liquidatable:.1f}%)")
    print(f"  NOT liquidatable:           {with_debt - liquidatable:>8,}")
    if debt_buckets:
        print(f"\n  Liability share buckets (first 100 liquidatable):")
        for bucket in sorted(debt_buckets.keys()):
            print(f"    ~10^{len(str(bucket-1))} range: {debt_buckets[bucket]} positions")

if __name__ == "__main__":
    main()
