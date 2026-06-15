"""
Find what banks liquidatable accounts reference, and check all account sizes.
"""
import requests, base64, base58, time
from collections import Counter

HELIUS_RPC = "https://mainnet.helius-rpc.com/?api-key=9f88005e-c4b4-4143-b8fb-51fa7ad7efff"
MARGINFI_PROGRAM = "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA"

def rpc(method, params):
    resp = requests.post(HELIUS_RPC, json={
        "jsonrpc": "2.0", "id": 1, "method": method, "params": params
    }, timeout=120)
    data = resp.json()
    if "error" in data:
        raise Exception(f"RPC error: {data['error']}")
    return data.get("result")

# Step 1: Check what account sizes exist in the Marginfi program
print("[1] Account sizes in Marginfi program...")
t0 = time.time()

# Get a sample of accounts to find sizes
accts = rpc("getProgramAccounts", [MARGINFI_PROGRAM, {
    "encoding": "base64",
    "filters": [{"dataSize": 2312}],
    "page": 1,
    "perPage": 5
}])
print(f"  MarginfiAccount (2312): first 5 returned")

# Try different sizes
for size in range(100, 10000, 50):
    try:
        accts = rpc("getProgramAccounts", [MARGINFI_PROGRAM, {
            "encoding": "base64",
            "filters": [{"dataSize": size}],
            "page": 1,
            "perPage": 1
        }])
        if accts:
            raw = base64.b64decode(accts[0]["account"]["data"][0])
            disc = raw[:8].hex()
            print(f"  Size {size:5}: exists (disc={disc})")
    except:
        pass

print(f"\n  (elapsed: {time.time()-t0:.0f}s)")
