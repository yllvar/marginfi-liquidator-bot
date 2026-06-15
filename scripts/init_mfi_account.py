"""One-shot: Initialize a new Marginfi account for the new group.

Usage:
    python scripts/init_mfi_account.py

Requires:
    - HELIUS_API_KEY env var or defaults to hardcoded key
    - BOT_KEYPAIR env var (base58 private key) or path to keypair file

Outputs:
    - Prints the new Marginfi account pubkey
    - Saves to .marginfi_account_pubkey for config update
"""

import base58
import httpx
import json
import os
import sys
from solders.keypair import Keypair
from solders.instruction import AccountMeta, Instruction
from solders.message import MessageV0
from solders.transaction import VersionedTransaction
from solders.hash import Hash
from solders.pubkey import Pubkey

# Constants
MARGINFI_PROGRAM = "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA"
MARGINFI_GROUP = "4X38G7YHpS1jjc7hAKvT2dzcGuTCaZfhyDx56Qs9Tk51"
SYSTEM_PROGRAM = "11111111111111111111111111111111"
DISCRIMINATOR_INITIALIZE = bytes([0x2b, 0x4e, 0x3d, 0xff, 0x94, 0x34, 0xf9, 0x9a])
ACCOUNT_SIZE_MARGINFI = 2312

HELIUS_API_KEY = os.environ.get("HELIUS_API_KEY", "9f88005e-c4b4-4143-b8fb-51fa7ad7efff")
HELIUS_URL = f"https://mainnet.helius-rpc.com/?api-key={HELIUS_API_KEY}"


def load_wallet() -> Keypair:
    """Load the bot wallet keypair."""
    env_key = os.environ.get("BOT_KEYPAIR")
    if env_key:
        decoded = base58.b58decode(env_key)
        return Keypair.from_bytes(decoded)

    # Try common keypair paths
    for path in ["~/.config/solana/id.json", "keypair.json", "../keypair.json"]:
        expanded = os.path.expanduser(path)
        if os.path.exists(expanded):
            with open(expanded) as f:
                arr = json.load(f)
            return Keypair.from_bytes(bytes(arr))
    
    raise ValueError(
        "No keypair found. Set BOT_KEYPAIR env var to base58 private key, "
        "or create keypair.json in this directory."
    )


def rpc_call(method: str, params: list) -> dict:
    resp = httpx.post(HELIUS_URL, json={
        "jsonrpc": "2.0", "id": 1, "method": method, "params": params
    }, timeout=30)
    resp.raise_for_status()
    return resp.json()


def get_recent_blockhash() -> str:
    result = rpc_call("getLatestBlockhash", [{"commitment": "finalized"}])
    return result["result"]["value"]["blockhash"]


def check_account_exists(pubkey: Pubkey) -> bool:
    result = rpc_call("getAccountInfo", [
        str(pubkey), {"encoding": "base64", "commitment": "confirmed"}
    ])
    return result.get("result", {}).get("value") is not None


def main():
    print("=" * 60)
    print("Marginfi Account Initialization")
    print("=" * 60)

    # Load wallet
    wallet = load_wallet()
    print(f"Bot wallet: {wallet.pubkey()}")

    # Create new Marginfi account keypair
    new_account = Keypair()
    print(f"New Marginfi account: {new_account.pubkey()}")

    # Check if already exists
    if check_account_exists(new_account.pubkey()):
        print("This Marginfi account already exists on-chain!")
        print(f"Pubkey: {new_account.pubkey()}")
        with open(".marginfi_account_pubkey", "w") as f:
            f.write(str(new_account.pubkey()))
        return

    # Build instruction
    ix = Instruction(
        program_id=Pubkey.from_string(MARGINFI_PROGRAM),
        accounts=[
            AccountMeta(Pubkey.from_string(MARGINFI_GROUP), False, True),
            AccountMeta(new_account.pubkey(), True, True),
            AccountMeta(wallet.pubkey(), True, False),
            AccountMeta(wallet.pubkey(), True, True),
            AccountMeta(Pubkey.from_string(SYSTEM_PROGRAM), False, False),
        ],
        data=DISCRIMINATOR_INITIALIZE,
    )

    # Build message + transaction
    blockhash = get_recent_blockhash()
    print(f"Blockhash: {blockhash}")

    message = MessageV0.try_compile(
        payer=wallet.pubkey(),
        instructions=[ix],
        address_lookup_table_accounts=[],
        recent_blockhash=Hash.from_string(blockhash),
    )

    tx = VersionedTransaction(message, [wallet, new_account])
    tx_bytes = bytes(tx)

    # Submit
    print("Submitting transaction...")
    result = rpc_call("sendTransaction", [
        base58.b58encode(tx_bytes).decode(),
        {"encoding": "base58", "skipPreflight": False, "preflightCommitment": "confirmed"}
    ])

    if "error" in result:
        print(f"ERROR: {result['error']}")
        sys.exit(1)

    sig = result["result"]
    print(f"Transaction sent: https://solscan.io/tx/{sig}")

    # Wait for confirmation
    import time
    for i in range(30):
        time.sleep(1)
        status = rpc_call("getSignatureStatuses", [[sig]])
        s = status["result"]["value"][0]
        if s is not None:
            if s.get("err") is None:
                print(f"Confirmed! Slot: {s['slot']}")
                break
            else:
                print(f"Failed: {s['err']}")
                sys.exit(1)
    else:
        print("Timeout waiting for confirmation.")

    print(f"\nNew Marginfi account pubkey: {new_account.pubkey()}")
    with open(".marginfi_account_pubkey", "w") as f:
        f.write(str(new_account.pubkey()))
    print("Saved to .marginfi_account_pubkey")


if __name__ == "__main__":
    main()
