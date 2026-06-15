"""
Empirically find I80F48 share value offsets in Marginfi bank data.
Scans ALL banks, finds where consecutive I80F48 values are most consistent.
"""
import requests, base64, base58, time

HELIUS_RPC = "https://mainnet.helius-rpc.com/?api-key=9f88005e-c4b4-4143-b8fb-51fa7ad7efff"
MARGINFI_PROGRAM = "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA"
BANK_DISC = bytes([0x5f, 0x74, 0x17, 0x84, 0x59, 0xd2, 0xf5, 0xa2])
SOL_MINT = base58.b58decode("So11111111111111111111111111111111111111112")
USDC_MINT = base58.b58decode("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v")
SCALE = 2 ** 48

def rpc(method, params):
    resp = requests.post(HELIUS_RPC, json={
        "jsonrpc": "2.0", "id": 1, "method": method, "params": params
    }, timeout=120)
    data = resp.json()
    if "error" in data:
        raise Exception(f"RPC error: {data['error']}")
    return data.get("result")

print("Fetching banks...")
t0 = time.time()
accts = rpc("getProgramAccounts", [MARGINFI_PROGRAM, {
    "encoding": "base64",
    "filters": [{"dataSize": 520}]
}])
print(f"  {len(accts)} banks in {time.time()-t0:.0f}s\n")

# Decode banks and check I80F48 values at all 16-byte offsets (8 to 504)
# We also check offsets starting at non-aligned positions (every 8 bytes) for robustness
print("Scanning all 16-byte windows for I80F48 candidates...")
results = {}  # offset -> [list of I80F48 values near 1.0]
bank_count = 0

for a in accts:
    raw = base64.b64decode(a["account"]["data"][0])
    if raw[:8] != BANK_DISC:
        continue
    
    pk = base58.b58decode(a["pubkey"])
    mint = raw[48:80]
    bank_count += 1
    
    # Check every 16-byte offset from 8 to 504
    for off in range(8, 505, 16):
        if off + 31 > len(raw):
            break
        v1 = int.from_bytes(raw[off:off+16], "little", signed=True)
        v2 = int.from_bytes(raw[off+16:off+32], "little", signed=True)
        
        if v1 == 0 or v2 == 0:
            continue
        
        s1 = v1 / SCALE
        s2 = v2 / SCALE
        
        # I80F48 share values should be:
        # - Positive (near 1.0, slowly increasing with interest)
        # - Asset and liability share values are very close to each other
        # - Range: usually 1.0 to ~2.0 (over year+ of interest)
        ratio = s1 / s2 if s2 != 0 else 999
        
        if 0.5 < s1 < 10.0 and 0.5 < s2 < 10.0 and 0.5 < ratio < 2.0:
            if off not in results:
                results[off] = []
            results[off].append((s1, s2, mint == SOL_MINT, mint == USDC_MINT, pk, mint))

print(f"  Analyzed {bank_count} banks\n")

# Rank offsets by most banks with valid I80F48 pairs
print("I80F48 pair candidates (ranked by coverage):")
ranked = sorted(results.items(), key=lambda x: len(x[1]), reverse=True)
for off, vals in ranked[:15]:
    s1_avg = sum(v[0] for v in vals) / len(vals)
    s2_avg = sum(v[1] for v in vals) / len(vals)
    sol_count = sum(1 for v in vals if v[2])
    usdc_count = sum(1 for v in vals if v[3])
    coverage_pct = 100 * len(vals) / bank_count
    print(f"  [{off:3d}] {len(vals):>5} banks ({coverage_pct:5.1f}%)  "
          f"avg1={s1_avg:.4f}  avg2={s2_avg:.4f}  "
          f"SOL_banks={sol_count}  USDC_banks={usdc_count}")

# For the best offset, show SOL/USDC bank values specifically
best_off = ranked[0][0] if ranked else None
if best_off:
    print(f"\nBest offset: [{best_off}]")
    sol_vals = [v for v in results[best_off] if v[2]]
    usdc_vals = [v for v in results[best_off] if v[3]]
    print(f"  SOL banks with I80F48 pair at offset {best_off}: {len(sol_vals)}")
    for s1, s2, _, _, pk, _ in sol_vals[:5]:
        print(f"    asset={s1:.6f}  liab={s2:.6f}  pk={base58.b58encode(pk).decode()[:16]}")
    print(f"  USDC banks: {len(usdc_vals)}")
    for s1, s2, _, _, pk, _ in usdc_vals[:5]:
        print(f"    asset={s1:.6f}  liab={s2:.6f}  pk={base58.b58encode(pk).decode()[:16]}")
    
    # Also try offset - 16 (maybe alignment was off)
    for alt_off in [best_off - 16, best_off + 16]:
        if alt_off in results:
            alt_vals = results[alt_off]
            alt_avg1 = sum(v[0] for v in alt_vals) / len(alt_vals)
            alt_avg2 = sum(v[1] for v in alt_vals) / len(alt_vals)
            print(f"\nAlt offset [{alt_off}]: {len(alt_vals)} banks, "
                  f"avg1={alt_avg1:.4f}  avg2={alt_avg2:.4f}")
else:
    print("No I80F48 pair found at ANY offset!")
    print("Trying wider range [0.1, 100.0]...")
    for off in range(8, 505, 16):
        vals = []
        for a in accts:
            raw = base64.b64decode(a["account"]["data"][0])
            if raw[:8] != BANK_DISC:
                continue
            v1 = int.from_bytes(raw[off:off+16], "little", signed=True)
            v2 = int.from_bytes(raw[off+16:off+32], "little", signed=True)
            if v1 == 0 or v2 == 0:
                continue
            s1 = v1 / SCALE
            s2 = v2 / SCALE
            ratio = s1 / s2 if s2 != 0 else 999
            if 0.1 < s1 < 100 and 0.1 < s2 < 100 and 0.1 < ratio < 10:
                vals.append((s1, s2))
        if vals:
            print(f"  [{off:3d}] {len(vals)} pairs (avg {sum(v[0] for v in vals)/len(vals):.2f}, {sum(v[1] for v in vals)/len(vals):.2f})")
