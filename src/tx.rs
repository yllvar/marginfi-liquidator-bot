use anyhow::{anyhow, Result};
use ed25519_dalek::{Signer, SigningKey};

use solana_sdk::{
    hash::Hash,
    instruction::{AccountMeta as SolanaAccountMeta, Instruction as SolanaInstruction},
    message::{v0, AddressLookupTableAccount, VersionedMessage},
    pubkey::Pubkey,
    signature::Signature as SolanaSignature,
    signer::{Signer as SolanaSigner, SignerError},
    transaction::VersionedTransaction,
};

#[derive(Debug, Clone)]
pub struct AccountMeta {
    pub pubkey: [u8; 32],
    pub is_signer: bool,
    pub is_writable: bool,
}

#[derive(Debug, Clone)]
pub struct LiquidationIx {
    pub program_id: [u8; 32],
    pub accounts: Vec<AccountMeta>,
    pub data: Vec<u8>,
}

pub struct LiquidatorKeypair {
    keypair: SigningKey,
}

impl LiquidatorKeypair {
    pub fn from_env() -> Result<Self> {
        let key = std::env::var("LIQUIDATOR_PRIVATE_KEY")
            .map_err(|_| anyhow!("LIQUIDATOR_PRIVATE_KEY not set"))?;
        let decoded = bs58::decode(&key).into_vec()?;
        if decoded.len() != 64 {
            return Err(anyhow!("Invalid key length: {}", decoded.len()));
        }
        let mut seed = [0u8; 32];
        seed.copy_from_slice(&decoded[..32]);
        let keypair = SigningKey::from_bytes(&seed);
        Ok(Self { keypair })
    }

    pub fn pubkey_bytes(&self) -> [u8; 32] {
        self.keypair.verifying_key().to_bytes()
    }
}

impl SolanaSigner for LiquidatorKeypair {
    fn try_pubkey(&self) -> Result<Pubkey, SignerError> {
        Ok(Pubkey::new_from_array(self.pubkey_bytes()))
    }

    fn try_sign_message(&self, message: &[u8]) -> Result<SolanaSignature, SignerError> {
        let sig = self.keypair.sign(message);
        Ok(SolanaSignature::from(sig.to_bytes()))
    }

    fn is_interactive(&self) -> bool {
        false
    }
}

pub fn build_signed_tx_v0(
    keypair: &LiquidatorKeypair,
    instructions: &[LiquidationIx],
    recent_blockhash: [u8; 32],
    alt_accounts: &[AddressLookupTableAccount],
) -> Result<String> {
    let payer = Pubkey::new_from_array(keypair.pubkey_bytes());
    let blockhash = Hash::new_from_array(recent_blockhash);

    let sdk_ixs: Vec<SolanaInstruction> = instructions
        .iter()
        .map(|ix| SolanaInstruction {
            program_id: Pubkey::new_from_array(ix.program_id),
            accounts: ix
                .accounts
                .iter()
                .map(|meta| SolanaAccountMeta {
                    pubkey: Pubkey::new_from_array(meta.pubkey),
                    is_signer: meta.is_signer,
                    is_writable: meta.is_writable,
                })
                .collect(),
            data: ix.data.clone(),
        })
        .collect();

    let msg = v0::Message::try_compile(&payer, &sdk_ixs, alt_accounts, blockhash)
        .map_err(|e| anyhow!("v0 message compile failed: {:?}", e))?;

    let tx = VersionedTransaction::try_new(VersionedMessage::V0(msg), &[keypair])
        .map_err(|e| anyhow!("Tx signing failed: {:?}", e))?;

    let tx_bytes = bincode::serialize(&tx)?;
    Ok(base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        &tx_bytes,
    ))
}

pub const SYSTEM_PROGRAM_ID: [u8; 32] = [0u8; 32];

pub const TOKEN_PROGRAM_ID: [u8; 32] = [
    0x06, 0xdd, 0xf6, 0xe1, 0xd7, 0x65, 0xa1, 0x93, 0xd9, 0xcb, 0xe1, 0x46, 0xce, 0xeb, 0x79, 0xac,
    0x1c, 0xb4, 0x85, 0xed, 0x5f, 0x5b, 0x37, 0x91, 0x3a, 0x8c, 0xf5, 0x85, 0x7e, 0xff, 0x00, 0xa9,
];

pub const ASSOCIATED_TOKEN_PROGRAM_ID: [u8; 32] = [
    0x8c, 0x97, 0x25, 0x8f, 0x4e, 0x24, 0x89, 0xf1, 0xbb, 0x3d, 0x10, 0x29, 0x14, 0x8e, 0x0d, 0x83,
    0x0b, 0x5a, 0x13, 0x99, 0xda, 0xff, 0x10, 0x84, 0x04, 0x8e, 0x7b, 0xd8, 0xdb, 0xe9, 0xf8, 0x59,
];

// ---------------------------------------------------------------------------
// Compute Budget (CU) helpers
// ---------------------------------------------------------------------------

/// ComputeBudget program ID.
pub(crate) const COMPUTE_BUDGET_ID: [u8; 32] = [
    0x03, 0x06, 0x46, 0x6f, 0xe5, 0x21, 0x17, 0x32, 0xff, 0xec, 0xad, 0xba, 0x72, 0xc3, 0x9b, 0xe7,
    0xbc, 0x8c, 0xe5, 0xbb, 0xc5, 0xf7, 0x12, 0x6b, 0x2c, 0x43, 0x9b, 0x3a, 0x40, 0x00, 0x00, 0x00,
];

/// Build a `setComputeUnitLimit` instruction.
/// `units` — max compute units (e.g. 1_000_000).
pub fn build_cu_limit_ix(units: u32) -> LiquidationIx {
    let mut data = Vec::with_capacity(8);
    data.extend_from_slice(&2u32.to_le_bytes()); // SetComputeUnitLimit variant index
    data.extend_from_slice(&units.to_le_bytes());
    LiquidationIx {
        program_id: COMPUTE_BUDGET_ID,
        accounts: vec![],
        data,
    }
}

/// Build a `setComputeUnitPrice` instruction.
/// `price` — priority fee in microlamports per CU (e.g. 10_000 = 0.00001 SOL per 1M CU).
#[allow(dead_code)]
pub fn build_cu_price_ix(price: u64) -> LiquidationIx {
    let mut data = Vec::with_capacity(12);
    data.extend_from_slice(&3u32.to_le_bytes()); // SetComputeUnitPrice variant index
    data.extend_from_slice(&price.to_le_bytes());
    LiquidationIx {
        program_id: COMPUTE_BUDGET_ID,
        accounts: vec![],
        data,
    }
}

/// Build a `createAssociatedTokenAccount` instruction.
/// Accounts: funder(signer,writable), ata(writable), wallet, mint, system_program, token_program
pub fn build_create_ata_ix(
    funder: &[u8; 32],
    ata: &[u8; 32],
    wallet: &[u8; 32],
    mint: &[u8; 32],
) -> LiquidationIx {
    LiquidationIx {
        program_id: ASSOCIATED_TOKEN_PROGRAM_ID,
        accounts: vec![
            AccountMeta {
                pubkey: *funder,
                is_signer: true,
                is_writable: true,
            },
            AccountMeta {
                pubkey: *ata,
                is_signer: false,
                is_writable: true,
            },
            AccountMeta {
                pubkey: *wallet,
                is_signer: false,
                is_writable: false,
            },
            AccountMeta {
                pubkey: *mint,
                is_signer: false,
                is_writable: false,
            },
            AccountMeta {
                pubkey: SYSTEM_PROGRAM_ID,
                is_signer: false,
                is_writable: false,
            },
            AccountMeta {
                pubkey: TOKEN_PROGRAM_ID,
                is_signer: false,
                is_writable: false,
            },
        ],
        data: vec![],
    }
}

/// Well-known Jito tip accounts (8 validators).
pub fn jito_tip_accounts() -> [[u8; 32]; 8] {
    [
        crate::config::pubkey_from_b58("96gYZGLnJYVFmbjzopPSU6QiEV5fGqZNyN9nmNhvrZUJ")
            .unwrap_or([0u8; 32]),
        crate::config::pubkey_from_b58("HFqU5x63VTqvQss8hp11i4eYVV8bBbD3dvXSfVeh6uXL")
            .unwrap_or([0u8; 32]),
        crate::config::pubkey_from_b58("Cw8CFyM9FkoMi7K7hzfLJg7W8Ko1YRzn3GdyLJHy9Be2")
            .unwrap_or([0u8; 32]),
        crate::config::pubkey_from_b58("ADaUMid9yosf2FLEK4pSoeSFGzz84d8bKazL9bYP3gkG")
            .unwrap_or([0u8; 32]),
        crate::config::pubkey_from_b58("DfXGSmFbHM1kjLZxFwJ96jJfWQPyFNFfE7NPf1tdBtQV")
            .unwrap_or([0u8; 32]),
        crate::config::pubkey_from_b58("ADuUkR4vqLUMWmxiYct1k8xQnpmfG8c5TCTqZ5EjBnYe")
            .unwrap_or([0u8; 32]),
        crate::config::pubkey_from_b58("DttWaMw6oULmNPDo1aJeKkDEfB6SFRYKGSGngV99XbJN")
            .unwrap_or([0u8; 32]),
        crate::config::pubkey_from_b58("3AVi9T1tjxzKo4t9dvcEj1oiMnjJMNfU6MnoKxwygw1e")
            .unwrap_or([0u8; 32]),
    ]
}

/// Build a Jito tip transfer instruction (SystemProgram::Transfer).
/// Sends `lamports` from `from` (signer) to `tip_account`.
pub fn build_jito_tip_ix(from: &[u8; 32], tip_account: &[u8; 32], lamports: u64) -> LiquidationIx {
    let mut data = Vec::with_capacity(12);
    data.extend_from_slice(&[2u8, 0, 0, 0]); // SystemProgram::Transfer discriminator
    data.extend_from_slice(&lamports.to_le_bytes());
    LiquidationIx {
        program_id: SYSTEM_PROGRAM_ID,
        accounts: vec![
            AccountMeta {
                pubkey: *from,
                is_signer: true,
                is_writable: true,
            },
            AccountMeta {
                pubkey: *tip_account,
                is_signer: false,
                is_writable: true,
            },
        ],
        data,
    }
}
