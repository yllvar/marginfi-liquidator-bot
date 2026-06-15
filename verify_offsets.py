"""Verify the correct I80F48 offsets - fetch banks via getProgramAccounts."""
import json, urllib.request, base64, struct

HELIUS_KEY = "9f88005e-c4b4-4143-b8fb-51fa7ad7efff"
RPC_URL = f"https://mainnet.helius-rpc.com/?api-key={HELIUS_KEY}"

def rpc(method, params):
    payload = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    req = urllib.request.Request(RPC_URL, data=json.dumps(payload).encode(), 
                                  headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as f:
        return json.loads(f.read())

def decode_i80f48(data_16bytes):
    val = int.from_bytes(data_16bytes, 'little', signed=True)
    return val / (1 << 48)

# Fetch banks via getProgramAccounts with offset-based filter
# Bank discriminator + use a data size filter for 520 bytes
result = rpc("getProgramAccounts", [
    "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA",
    {
        "encoding": "base64",
        "filters": [
            {"dataSize": 1856},  # Bank struct is 1856 bytes (from assert_struct_size!)
        ],
        "limit": 5
    }
])

accts = result.get("result", [])
print(f"Got {len(accts)} bank accounts (dataSize=1856)")
print()

for acct in accts:
    pk = acct.get("pubkey", "unknown")
    raw = base64.b64decode(acct["account"]["data"][0])
    
    print(f"Bank: {pk[:20]}... ({len(raw)} bytes)")
    print(f"  Discriminator: {raw[:8].hex()}")
    
    # Mint at offset 8 (struct offset 0)
    mint = raw[8:40].hex()
    print(f"  Mint @8:  {mint}")
    
    # mint_decimals at offset 40
    md = raw[40]
    print(f"  mint_dec:  {md}")
    
    # Group at offset 41
    group = raw[41:73].hex()
    print(f"  Group @41: {group[:32]}...")
    
    # Check all 16-byte offsets for I80F48 values near 1.0
    for off in range(8, min(len(raw) - 15, 200), 8):
        v = decode_i80f48(raw[off:off+16])
        if 0.5 < v < 3.0:
            print(f"  ** [{off:3d}] I80F48 ≈ {v:.10f} (NEAR 1.0!)")
    
    # Specifically check offset 80 and 96
    v80 = decode_i80f48(raw[80:96])
    v96 = decode_i80f48(raw[96:112])
    print(f"  ** [ 80] asset_sv  = {v80:.10f}")
    print(f"  ** [ 96] liab_sv   = {v96:.10f}")
    
    # Also list non-zero I80F48 values
    print(f"  All non-zero I80F48 values:")
    for off in range(8, min(len(raw) - 15, 200), 16):
        v = decode_i80f48(raw[off:off+16])
        if v != 0:
            print(f"    [{off:3d}] = {v:.10f}")
    print()
