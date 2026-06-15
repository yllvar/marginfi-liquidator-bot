#!/usr/bin/env python3
"""Find the Marginfi USDC bank pubkey, liquidity vault, and oracle."""
import requests
import base64
import struct
import json

HELIUS_RPC = "https://mainnet.helius-rpc.com/?api-key=9f88005e-c4b4-4143-b8fb-51fa7ad7efff"
MARGINFI_PROGRAM = "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA"
USDC_MINT = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
BANK_SIZE = 1864
BANK_DISCRIMINATOR = bytes([0x8e, 0x31, 0xa6, 0xf2, 0x32, 0x42, 0x61, 0xbc])

def decode_i80f48(data: bytes) -> float:
    raw = int.from_bytes(data[:16], 'little', signed=True)
    return raw / (2**48)

def decode_bank(data: bytes, pubkey: str):
    if len(data) < 642:
        return None
    if data[:8] != BANK_DISCRIMINATOR:
        return None
    
    s = 8
    mint = data[s:s+32]
    mint_decimals = data[s+32]
    group = data[s+33:s+65]
    liquidity_vault = data[s+104:s+136]
    insurance_vault = data[s+138:s+170]
    oracle = data[s+602:s+634]
    asset_sv = decode_i80f48(data[s+72:s+88])
    liability_sv = decode_i80f48(data[s+88:s+104])
    
    return {
        "pubkey": pubkey,
        "mint": mint.hex(),
        "mint_decimals": mint_decimals,
        "group": group.hex(),
        "liquidity_vault": liquidity_vault.hex(),
        "insurance_vault": insurance_vault.hex(),
        "oracle": oracle.hex(),
        "asset_share_value": asset_sv,
        "liability_share_value": liability_sv,
    }

def bs58_encode(data: bytes) -> str:
    alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
    n = int.from_bytes(data, 'big')
    result = []
    while n > 0:
        n, r = divmod(n, 58)
        result.append(alphabet[r])
    return ''.join(reversed(result)) or '1'

def main():
    body = {
        "jsonrpc": "2.0",
        "id": 1,
        "method": "getProgramAccounts",
        "params": [
            MARGINFI_PROGRAM,
            {
                "encoding": "base64",
                "commitment": "confirmed",
                "filters": [{"dataSize": BANK_SIZE}]
            }
        ]
    }
    
    print("Querying all Marginfi banks...")
    resp = requests.post(HELIUS_RPC, json=body, timeout=120)
    data = resp.json()
    
    accounts = data.get("result", [])
    print(f"Found {len(accounts)} bank accounts")
    
    usdc_mint_bytes = bytes.fromhex("") 
    # USDC mint as bytes
    usdc_mint_b58 = USDC_MINT
    # Decode the USDC mint from base58
    usdc_mint_bytes = base64.b64decode("")  # placeholder
    
    # Actually, let's just find banks and check their mint
    for acct in accounts:
        pubkey = acct["pubkey"]
        raw_data = base64.b64decode(acct["account"]["data"][0])
        bank = decode_bank(raw_data, pubkey)
        if bank is None:
            continue
        
        # Convert mint bytes to base58 for comparison
        mint_b58 = bs58_encode(bytes.fromhex(bank["mint"]))
        
        if mint_b58 == USDC_MINT:
            print(f"\n=== USDC BANK FOUND ===")
            print(f"Bank pubkey:        {pubkey}")
            print(f"Mint:               {mint_b58}")
            print(f"Mint decimals:      {bank['mint_decimals']}")
            print(f"Group:              {bank['group']}")
            print(f"Liquidity vault:    {bank['liquidity_vault']}")
            print(f"Insurance vault:    {bank['insurance_vault']}")
            print(f"Oracle:             {bank['oracle']}")
            print(f"Asset share value:  {bank['asset_share_value']}")
            print(f"Liab share value:   {bank['liability_share_value']}")
            
            # Output as Rust constants
            vault_b58 = bs58_encode(bytes.fromhex(bank['liquidity_vault']))
            oracle_b58 = bs58_encode(bytes.fromhex(bank['oracle']))
            group_b58 = bs58_encode(bytes.fromhex(bank['group']))
            print(f"\n=== Rust Constants ===")
            print(f"pub const USDC_BANK_B58: &str = \"{pubkey}\";")
            print(f"pub const USDC_LIQUIDITY_VAULT_B58: &str = \"{vault_b58}\";")
            print(f"pub const USDC_ORACLE_B58: &str = \"{oracle_b58}\";")
            print(f"pub const USDC_GROUP_B58: &str = \"{group_b58}\";")
            print(f"pub const USDC_MINT_DECIMALS: u8 = {bank['mint_decimals']};")
            return
    
    print("USDC bank not found!")

if __name__ == "__main__":
    main()
