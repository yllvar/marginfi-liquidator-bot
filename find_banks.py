"""
Find what banks liquidatable accounts reference, fetch them directly.
"""
import requests, base64, base58, time
from collections import Counter

HELIUS_RPC = "https://mainnet.helius-rpc.com/?api-key=9f88005e-c4b4-4143-b8fb-51fa7ad7efff"
MARGINFI_PROGRAM = "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA"
MAX_BALANCES = 27
BALANCE_SIZE = 64

def rpc(method, params):
    resp = requests.post(HELIUS_RPC, json={
        "jsonrpc": "2.0", "id": 1, "method": method, "params": params
    }, timeout=300)
    data = resp.json()
    if "error" in data:
        raise Exception(f"RPC error: {data['error']}")
    return data.get("result")

# Step 1: Find bank_ids used by liquidatable accounts
print("[1] Scanning Marginfi accounts for bank_ids...")
t0 = time.time()
accts = rpc("getProgramAccounts", [MARGINFI_PROGRAM, {
    "encoding": "base64",
    "filters": [{"dataSize": 2312}]
}])
print(f"  {len(accts):,} accounts in {time.time()-t0:.0f}s")

bank_ids_used = Counter()
liquidatable = 0

for i, a in enumerate(accts):
    if i % 100000 == 0 and i > 0:
        print(f"  Progress: {i:,}/{len(accts):,} ({100*i//len(accts)}%)...")
    
    raw = base64.b64decode(a["account"]["data"][0])
    disc = raw[:8]
    if disc != b'\x43\xb2\x82\x6d\x7e\x72\x1c\x2a':
        continue
    
    has_debt = False
    banks_here = set()
    total_a = 0
    total_l = 0
    for j in range(MAX_BALANCES):
        off = 72 + j * BALANCE_SIZE
        a_sh = int.from_bytes(raw[off+32:off+48], "little", signed=False)
        l_sh = int.from_bytes(raw[off+48:off+64], "little", signed=False)
        total_a += a_sh
        total_l += l_sh
        if l_sh > 0:
            has_debt = True
            banks_here.add(raw[off:off+32])
        if a_sh > 0:
            banks_here.add(raw[off:off+32])
    
    if has_debt and total_a < total_l:
        liquidatable += 1
        for bid in banks_here:
            bank_ids_used[bid] += 1
    
    if liquidatable >= 500:
        break

print(f"  Scanned {i+1:,} accounts, {liquidatable} liquidatable found")

# Step 2: Show top banks used
print(f"\n  Top 15 bank IDs used:")
for bid, count in bank_ids_used.most_common(15):
    print(f"    {base58.b58encode(bid).decode()} : {count} accounts")

# Step 3: Fetch the top few banks
print(f"\n[2] Fetching top 3 banks individually...")
for bid, count in bank_ids_used.most_common(3):
    b58 = base58.b58encode(bid).decode()
    try:
        result = rpc("getAccountInfo", [b58, {"encoding": "base64"}])
        if result and result.get("value"):
            raw = base64.b64decode(result["value"]["data"][0])
            print(f"\n  Bank {b58} ({len(raw)} bytes, disc={raw[:8].hex()})")
            if len(raw) >= 80:
                mint = raw[48:80]
                print(f"    mint@48: {base58.b58encode(mint).decode()}")
            # Dump I80F48 values at every 16-byte offset
            for off in range(8, min(len(raw) - 15, 400), 16):
                v = int.from_bytes(raw[off:off+16], "little", signed=True)
                if v != 0 and abs(v) < 10**12:
                    scaled = v / (2**48)
                    print(f"    [{off:3d}] i128={v:>20}  I80F48={scaled:.10f}")
    except Exception as e:
        print(f"  {b58}: ERROR {e}")
