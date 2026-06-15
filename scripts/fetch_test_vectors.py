"""Fetch live chain data and generate Rust test vector constants."""
import json, base64, urllib.request, sys, textwrap

HELIUS_KEY = "9f88005e-c4b4-4143-b8fb-51fa7ad7efff"
HELIUS_URL = f"https://mainnet.helius-rpc.com/?api-key={HELIUS_KEY}"

def rpc(method, params):
    data = json.dumps({"jsonrpc":"2.0","id":1,"method":method,"params":params}).encode()
    req = urllib.request.Request(HELIUS_URL, data=data, headers={"Content-Type":"application/json"})
    resp = json.loads(urllib.request.urlopen(req, timeout=30).read())
    if resp.get("error"):
        raise Exception(f"RPC error: {resp['error']}")
    if resp.get("result") is None:
        raise Exception(f"Null result: {resp}")
    return resp["result"]

def hexarr(data):
    items = ", ".join(str(b) for b in data)
    lines = []
    while len(items) > 0:
        chunk = items[:100]
        # Don't break in the middle of a number
        if len(items) > len(chunk):
            last_comma = chunk.rfind(",")
            if last_comma > 0:
                chunk = items[:last_comma]
        lines.append(chunk.strip())
        items = items[len(chunk):].lstrip(", ")
    return "&\n    [\n        " + ",\n        ".join(lines) + ",\n    ]"

lines = []
lines.append("// Auto-generated test vectors — do not edit manually.")
lines.append("// Regenerate: python scripts/fetch_test_vectors.py > src/tests/vectors.rs")
lines.append("")

# 1. MarginfiAccount data
print("1/5 MarginfiAccount...", file=sys.stderr)
r = rpc("getAccountInfo", ["2t42iyaqTi2Jhvubf4E5er1dFJGwwxdmDi7URzbyczeb", {"encoding":"base64","commitment":"confirmed"}])
raw = base64.b64decode(r["value"]["data"][0])
lines.append(f"pub const MARGINFI_ACCOUNT_BYTES: &[u8] = {hexarr(raw)};")
lines.append(f"pub const MARGINFI_ACCOUNT_B58: &str = \"2t42iyaqTi2Jhvubf4E5er1dFJGwwxdmDi7URzbyczeb\";")
lines.append(f"pub const MARGINFI_ACCOUNT_LEN: usize = {len(raw)};")
lines.append(f"pub const MARGINFI_ACCOUNT_GROUP: &[u8] = {hexarr(raw[8:40])};")
lines.append(f"pub const MARGINFI_ACCOUNT_AUTHORITY: &[u8] = {hexarr(raw[40:72])};")
lines.append("")

# 2. Bank data via getProgramAccounts with dataSize filter
print("2/5 Bank data...", file=sys.stderr)
filters = [{"dataSize": 1864}, {"memcmp": {"offset": 0, "bytes": "QnTef4UXSzF"}}]
r2 = rpc("getProgramAccounts", ["MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA", {"encoding":"base64","commitment":"confirmed","filters":filters}])
raw2 = base64.b64decode(r2[0]["account"]["data"][0])
lines.append(f"pub const BANK_BYTES: &[u8] = {hexarr(raw2)};")
lines.append(f"pub const BANK_PUBKEY_B58: &str = \"{r2[0]['pubkey']}\";")
lines.append(f"pub const BANK_LEN: usize = {len(raw2)};")
lines.append("")

# 3. Recent blockhash
print("3/5 Blockhash...", file=sys.stderr)
bh = rpc("getLatestBlockhash", [])["value"]["blockhash"]
lines.append(f"pub const RECENT_BLOCKHASH_B58: &str = \"{bh}\";")
lines.append("")

# 4. Jupiter quote
print("4/5 Jupiter quote...", file=sys.stderr)
jup = json.loads(urllib.request.urlopen(urllib.request.Request(
    "https://api.jup.ag/swap/v1/quote?inputMint=So11111111111111111111111111111111111111112"
    "&outputMint=EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v&amount=10000000&slippageBps=100"
), timeout=30).read())
lines.append(f"pub const JUPITER_QUOTE_OUT_AMOUNT: u64 = {jup.get('outAmount', 0)};")
lines.append(f"pub const JUPITER_QUOTE_PRICE_IMPACT: f64 = {float(jup.get('priceImpactPct', 0.0))};")
lines.append("")

# 5. ALT data
print("5/5 ALT...", file=sys.stderr)
r5 = rpc("getAccountInfo", ["2NQsgjsKWLghBLqnGyCuLKAPvwdvKWNtbbXE8Rjn2CBJ", {"encoding":"base64","commitment":"confirmed"}])
raw5 = base64.b64decode(r5["value"]["data"][0])
lines.append(f"pub const ALT_BYTES: &[u8] = {hexarr(raw5)};")
lines.append(f"pub const ALT_PUBKEY_B58: &str = \"2NQsgjsKWLghBLqnGyCuLKAPvwdvKWNtbbXE8Rjn2CBJ\";")
lines.append("")

sys.stdout.write("\n".join(lines) + "\n")
