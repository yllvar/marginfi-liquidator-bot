"""
Find where SOL/USDC mint bytes actually appear in bank data.
Also checks if Marginfi uses different mints than expected.
"""
import requests, base64, base58, time

HELIUS_RPC = "https://mainnet.helius-rpc.com/?api-key=9f88005e-c4b4-4143-b8fb-51fa7ad7efff"
MARGINFI_PROGRAM = "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA"
BANK_DISC = bytes([0x5f, 0x74, 0x17, 0x84, 0x59, 0xd2, 0xf5, 0xa2])

def rpc(method, params):
    resp = requests.post(HELIUS_RPC, json={
        "jsonrpc": "2.0", "id": 1, "method": method, "params": params
    }, timeout=120)
    data = resp.json()
    return data.get("result")

# Known token mints to search for
TOKENS = {
    "SOL": base58.b58decode("So11111111111111111111111111111111111111112"),
    "USDC": base58.b58decode("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"),
}

# Also try: maybe mints use a different naming scheme
MMINT = "4k3Dyjzvzp8ezt4GxrHRg3uQ8GqKNrwLgfuBTE7BCK5z"
SOL_MINT = "So11111111111111111111111111111111111111112"

print("Scanning ALL 5652 banks for known mints at ALL byte offsets...")
t0 = time.time()
accts = rpc("getProgramAccounts", [MARGINFI_PROGRAM, {
    "encoding": "base64",
    "filters": [{"dataSize": 520}]
}])
print(f"  {len(accts)} banks loaded in {time.time()-t0:.0f}s")

# For each bank, check every possible 32-byte aligned offset for known mints
mint_hits = {}  # offset -> list of (token_name, bank_pk)
all_mints_found = {}  # bank_pk -> (offset, mint_bytes)

for a in accts:
    raw = base64.b64decode(a["account"]["data"][0])
    if raw[:8] != BANK_DISC:
        continue
    pk = base58.b58decode(a["pubkey"])
    
    # Scan every 32-byte offset (since mints are 32-byte pubkeys)
    for off in range(8, len(raw) - 31, 32):
        chunk = raw[off:off+32]
        for name, mint_bytes in TOKENS.items():
            if chunk == mint_bytes:
                if off not in mint_hits:
                    mint_hits[off] = []
                mint_hits[off].append((name, pk))
                if pk not in all_mints_found:
                    all_mints_found[pk] = (off, mint_bytes, name)

if mint_hits:
    print(f"\nMint hits found:")
    for off, hits in sorted(mint_hits.items()):
        print(f"  Offset {off}: {len(hits)} hits")
        # Group by token name
        by_token = {}
        for name, _ in hits:
            by_token[name] = by_token.get(name, 0) + 1
        for name, count in sorted(by_token.items()):
            print(f"    {name}: {count} banks")
else:
    print(f"\nNO known mints found anywhere!")
    print(f"Checking what mints exist at offset 48-79 for first 20 banks...")
    for a in accts[:20]:
        raw = base64.b64decode(a["account"]["data"][0])
        pk = base58.b58decode(a["pubkey"])
        mint_48 = raw[48:80]
        mint_str = base58.b58encode(mint_48).decode()
        print(f"  {base58.b58encode(pk).decode()[:16]} → mint@48={mint_str}")
    
    # Also check: maybe the bank data uses a different DISC or non-standard Anchor
    # Check first byte signature across all accounts
    discs = {}
    for a in accts:
        raw = base64.b64decode(a["account"]["data"][0])
        d = raw[:8].hex()
        discs[d] = discs.get(d, 0) + 1
    print(f"\nDiscriminators found across all 520-byte accounts:")
    for d, c in sorted(discs.items(), key=lambda x: -x[1]):
        print(f"  {d}: {c}")
