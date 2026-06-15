use crate::tx::{AccountMeta, LiquidationIx};
use anyhow::{anyhow, Result};
use solana_sdk::pubkey::Pubkey;

// ===========================================================================
// Constants
// ===========================================================================

pub const MARGINFI_PROGRAM_B58: &str = "MFv2hWf31Z9kbCa1snEPYctwafyhdvnV7FZnsebVacA";
pub const MARGINFI_PROGRAM_ID: [u8; 32] = [
    0x05, 0x30, 0x7a, 0xd6, 0x45, 0x4b, 0xbc, 0x5e, 0x1e, 0x4e, 0x92, 0x05, 0x92, 0x53, 0xa1, 0x8b,
    0xb8, 0xc8, 0x86, 0x8c, 0x58, 0xa6, 0x31, 0x2e, 0xc8, 0x6a, 0x39, 0xe6, 0x22, 0x4e, 0x37, 0x3b,
];
pub const MARGINFI_GROUP_B58: &str = "4qp6Fx6tnZkY5Wropq9wUYgtFxXKwE6viZxFHg3rdAG8";
pub const EXISTING_MARGINFI_ACCOUNT_B58: &str = "2t42iyaqTi2Jhvubf4E5er1dFJGwwxdmDi7URzbyczeb";

pub const LIQUIDITY_VAULT_SEED: &[u8] = b"liquidity_vault";
pub const LIQUIDITY_VAULT_AUTHORITY_SEED: &[u8] = b"liquidity_vault_auth";

pub const MAX_LENDING_ACCOUNT_BALANCES: usize = 16;

// Account discriminators
pub const ACCOUNT_DISCRIMINATOR_BANK: [u8; 8] = [142, 49, 166, 242, 50, 66, 97, 188];
pub const ACCOUNT_DISCRIMINATOR_ACCOUNT: [u8; 8] = [67, 178, 130, 109, 126, 114, 28, 42];

// Instruction sysvar
pub const SYSVAR_INSTRUCTIONS_PUBKEY_BYTES: [u8; 32] = [
    0x06, 0xa7, 0xd5, 0x17, 0x18, 0x7b, 0xd1, 0x66, 0x35, 0xda, 0xd4, 0x04, 0x55, 0xfd, 0xc2, 0xc0,
    0xc1, 0x24, 0xc6, 0x8f, 0x21, 0x56, 0x75, 0xa5, 0xdb, 0xba, 0xcb, 0x5f, 0x08, 0x00, 0x00, 0x00,
];

pub const DISC_INITIALIZE_ACCOUNT_PDA: [u8; 8] = [0x57, 0xb1, 0x5b, 0x50, 0xda, 0x77, 0xf5, 0x1f];
pub const DISC_START_FLASHLOAN: [u8; 8] = [0x0e, 0x83, 0x21, 0xdc, 0x51, 0xba, 0xb4, 0x6b];
pub const DISC_LIQUIDATE: [u8; 8] = [0xd6, 0xa9, 0x97, 0xd5, 0xfb, 0xa7, 0x56, 0xdb];
pub const DISC_WITHDRAW: [u8; 8] = [0x24, 0x48, 0x4a, 0x13, 0xd2, 0xd2, 0xc0, 0xc0];
pub const DISC_REPAY: [u8; 8] = [0x4f, 0xd1, 0xac, 0xb1, 0xde, 0x33, 0xad, 0x97];
pub const DISC_END_FLASHLOAN: [u8; 8] = [0x69, 0x7c, 0xc9, 0x6a, 0x99, 0x02, 0x08, 0x9c];

// ===========================================================================
// MarginfiAccount Account Sizes (on-chain = 8B disc + repr(C) struct)
// ===========================================================================
pub const MARGINFI_ACCOUNT_ONCHAIN_SIZE: usize = 8 + 2304; // 2312
pub const BANK_ONCHAIN_SIZE: usize = 8 + 1856; // 1864

// ===========================================================================
// I80F48: 16-byte fixed-point (I80F48)
// ===========================================================================

#[derive(Debug, Clone, Copy, Default)]
pub struct I80F48(pub i128);

impl I80F48 {
    pub fn from_le_bytes(bytes: &[u8]) -> Self {
        let mut arr = [0u8; 16];
        arr.copy_from_slice(&bytes[..16]);
        Self(i128::from_le_bytes(arr))
    }

    pub fn to_f64(self) -> f64 {
        let val = self.0;
        let int_part = val >> 48;
        let frac_part = val & 0xFFFF_FFFF_FFFF;
        int_part as f64 + frac_part as f64 / 281_474_976_710_656.0
    }

    pub fn is_zero(&self) -> bool {
        self.0 == 0
    }
}

// ===========================================================================
// MarginfiAccount decoder
// ===========================================================================
//
// Share-based accounting
// -----------------------
// We fetch on-chain account state (via getAccountInfo) rather than relying on
// lending events. This is necessary because marginfi-v2 events
// (Deposit/Withdraw/Borrow/Repay) only emit raw token `amount: u64` and do
// NOT include the corresponding share delta — see Issue #577:
//   https://github.com/0dotxyz/marginfi-v2/issues/577
//
// Indexers cannot reconstruct share-based balances from events alone because:
//   - Share-to-token ratios change over time as interest accrues
//   - Shares are the fundamental unit, token amounts are derived: tokens = shares × share_value
//   - Without share values at every block, events alone are insufficient
//
// Our conversion formulas:
//   token_eqv_asset     = asset_shares × asset_share_value      (bank.asset_share_value)
//   token_eqv_liability = liability_shares × liability_share_value (bank.liability_share_value)
//   health              = Σ(token_eqv_asset × weight_maint) - Σ(token_eqv_liability / weight_maint)
//
// These share values are updated on-chain as interest accrues. Fresh
// getAccountInfo reads are essential for accurate health computation.

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BalanceData {
    pub active: bool,
    pub bank_pk: [u8; 32],
    pub asset_shares: I80F48,
    pub liability_shares: I80F48,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct MarginfiAccountData {
    pub group: [u8; 32],
    pub authority: [u8; 32],
    pub balances: Vec<BalanceData>,
    pub account_flags: u64,
}

fn read_pubkey(data: &[u8], offset: usize) -> [u8; 32] {
    let mut pk = [0u8; 32];
    pk.copy_from_slice(&data[offset..offset + 32]);
    pk
}

fn read_u64(data: &[u8], offset: usize) -> u64 {
    let mut arr = [0u8; 8];
    arr.copy_from_slice(&data[offset..offset + 8]);
    u64::from_le_bytes(arr)
}

impl MarginfiAccountData {
    pub fn decode(data: &[u8]) -> Result<Self> {
        if data.len() < MARGINFI_ACCOUNT_ONCHAIN_SIZE {
            return Err(anyhow!("MarginfiAccount too short: {}", data.len()));
        }
        if data[..8] != ACCOUNT_DISCRIMINATOR_ACCOUNT {
            return Err(anyhow!("Bad MarginfiAccount discriminator"));
        }
        let d = &data[8..];

        let group = read_pubkey(d, 0);
        let authority = read_pubkey(d, 32);

        let mut balances = Vec::with_capacity(MAX_LENDING_ACCOUNT_BALANCES);
        for i in 0..MAX_LENDING_ACCOUNT_BALANCES {
            let boff = 64 + 0 + i * 104;
            if d[boff] == 0 {
                continue;
            }
            let bank_pk = read_pubkey(d, boff + 1);
            let asset_shares = I80F48::from_le_bytes(&d[boff + 40..boff + 56]);
            let liability_shares = I80F48::from_le_bytes(&d[boff + 56..boff + 72]);
            balances.push(BalanceData {
                active: true,
                bank_pk,
                asset_shares,
                liability_shares,
            });
        }

        let account_flags = read_u64(d, 1792);

        Ok(Self {
            group,
            authority,
            balances,
            account_flags,
        })
    }

    pub fn has_debt(&self) -> bool {
        self.balances.iter().any(|b| !b.liability_shares.is_zero())
    }
}

// ===========================================================================
// Bank decoder
// ===========================================================================

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BankData {
    pub pubkey: [u8; 32],
    pub mint: [u8; 32],
    pub mint_decimals: u8,
    pub group: [u8; 32],
    pub asset_share_value: I80F48,
    pub liability_share_value: I80F48,
    pub liquidity_vault: [u8; 32],
    pub liquidity_vault_bump: u8,
    pub liquidity_vault_authority_bump: u8,
    pub insurance_vault: [u8; 32],
    pub asset_weight_maint: I80F48,
    pub liability_weight_maint: I80F48,
    pub oracle_keys: Vec<[u8; 32]>,
    pub last_oracle_price: I80F48,
}

impl BankData {
    pub fn decode(data: &[u8]) -> Result<Self> {
        if data.len() < BANK_ONCHAIN_SIZE {
            return Err(anyhow!("Bank too short: {}", data.len()));
        }
        if data[..8] != ACCOUNT_DISCRIMINATOR_BANK {
            return Err(anyhow!("Bad Bank discriminator"));
        }
        let d = &data[8..];

        let mint = read_pubkey(d, 0);
        let mint_decimals = d[32];
        let group = read_pubkey(d, 33);
        let asset_share_value = I80F48::from_le_bytes(&d[72..88]);
        let liability_share_value = I80F48::from_le_bytes(&d[88..104]);
        let liquidity_vault = read_pubkey(d, 104);
        let liquidity_vault_bump = d[136];
        let liquidity_vault_authority_bump = d[137];
        let insurance_vault = read_pubkey(d, 138);

        // BankConfig at offset 288
        let aw_maint = I80F48::from_le_bytes(&d[288 + 16..288 + 32]);
        let lw_maint = I80F48::from_le_bytes(&d[288 + 48..288 + 64]);
        let mut oracle_keys = Vec::with_capacity(5);
        for i in 0..5 {
            let o_off = 288 + 314 + i * 32;
            if o_off + 32 <= d.len() {
                let ok = read_pubkey(d, o_off);
                if ok.iter().any(|&b| b != 0) {
                    oracle_keys.push(ok);
                }
            }
        }
        let last_oracle_price = I80F48::from_le_bytes(&d[1368 + 32..1368 + 48]);

        Ok(Self {
            pubkey: [0u8; 32], // set by fetch_all_banks after decode
            mint,
            mint_decimals,
            group,
            asset_share_value,
            liability_share_value,
            liquidity_vault,
            liquidity_vault_bump,
            liquidity_vault_authority_bump,
            insurance_vault,
            asset_weight_maint: aw_maint,
            liability_weight_maint: lw_maint,
            oracle_keys,
            last_oracle_price,
        })
    }
}

// ===========================================================================
// Helpers: compute health, find best liquidation
// ===========================================================================

pub fn compute_maintenance_health(
    account: &MarginfiAccountData,
    banks: &std::collections::HashMap<[u8; 32], BankData>,
) -> f64 {
    let mut asset_value = 0.0f64;
    let mut liability_value = 0.0f64;

    for bal in &account.balances {
        if let Some(bank) = banks.get(&bal.bank_pk) {
            let asset_val = bal.asset_shares.to_f64() * bank.asset_share_value.to_f64();
            let liab_val = bal.liability_shares.to_f64() * bank.liability_share_value.to_f64();

            asset_value += asset_val * bank.asset_weight_maint.to_f64();
            liability_value += liab_val / bank.liability_weight_maint.to_f64();
        }
    }

    asset_value - liability_value
}

pub fn format_pubkey(pk: &[u8; 32]) -> String {
    bs58::encode(pk).into_string()
}

// ===========================================================================
// Instruction builders
// ===========================================================================

fn make_meta(pk: &[u8; 32], is_signer: bool, is_writable: bool) -> AccountMeta {
    AccountMeta {
        pubkey: *pk,
        is_signer,
        is_writable,
    }
}

/// Build `MarginfiAccountInitializePda` instruction.
/// Creates a new MarginfiAccount PDA for a group + authority.
/// Data: 8B discriminator + account_index(u16 LE) + third_party_id(Option<u16>)
/// Accounts (6): group, marginfi_account(PDA, writable), authority(signer),
///               fee_payer(signer, writable), instructions_sysvar, system_program
pub fn build_initialize_marginfi_account_ix(
    marginfi_account: &[u8; 32],
    authority: &[u8; 32],
    group: &[u8; 32],
    account_index: u16,
    third_party_id: Option<u16>,
) -> LiquidationIx {
    let mut data = Vec::with_capacity(11);
    data.extend_from_slice(&DISC_INITIALIZE_ACCOUNT_PDA);
    data.extend_from_slice(&account_index.to_le_bytes());
    match third_party_id {
        Some(id) => {
            data.push(1u8);
            data.extend_from_slice(&id.to_le_bytes());
        }
        None => {
            data.push(0u8);
        }
    }

    LiquidationIx {
        program_id: MARGINFI_PROGRAM_ID,
        accounts: vec![
            make_meta(group, false, false),
            make_meta(marginfi_account, false, true),
            make_meta(authority, true, false),
            make_meta(authority, true, true), // fee_payer (same as authority)
            make_meta(&SYSVAR_INSTRUCTIONS_PUBKEY_BYTES, false, false),
            make_meta(&crate::tx::SYSTEM_PROGRAM_ID, false, false),
        ],
        data,
    }
}

/// Build `LendingAccountStartFlashloan` instruction.
/// Data: end_index: u64 (8B LE)
pub fn build_start_flashloan_ix(
    marginfi_account: &[u8; 32],
    authority: &[u8; 32],
    end_index: u64,
) -> LiquidationIx {
    let mut data = Vec::with_capacity(16);
    data.extend_from_slice(&DISC_START_FLASHLOAN);
    data.extend_from_slice(&end_index.to_le_bytes());

    LiquidationIx {
        program_id: MARGINFI_PROGRAM_ID,
        accounts: vec![
            make_meta(marginfi_account, false, true),
            make_meta(authority, true, false),
            make_meta(&SYSVAR_INSTRUCTIONS_PUBKEY_BYTES, false, false), // ix_sysvar
        ],
        data,
    }
}

/// Build `LendingAccountLiquidate` instruction.
/// Data: asset_amount: u64 + liquidatee_accounts_count: u8 + liquidator_accounts_count: u8
/// Accounts (fixed 10):
///   0 group, 1 asset_bank, 2 liab_bank, 3 liquidator_marginfi, 4 authority(signer),
///   5 liquidatee_marginfi, 6 vault_authority, 7 vault, 8 insurance_vault, 9 token_program
/// Remaining: oracles + observation pairs (constructed by caller)
///
/// NOTE: The on-chain program derives vault_authority (account 6), vault (7), and
/// insurance_vault (8) using PDA seeds based on the **liab_bank** key. Our pipeline at
/// marginfi_flashloan.rs:129-131 correctly derives all three liquidate vault PDAs from
/// `liab_bank.pubkey`, and withdraw vault PDAs from `asset_bank.pubkey` (line 128-129).
/// This was verified by Bug D fix and regression test `test_liquidate_ix_vault_authority_is_liab_bank`.
pub fn build_liquidate_ix(
    group: &[u8; 32],
    asset_bank: &[u8; 32],
    liab_bank: &[u8; 32],
    liquidator_marginfi: &[u8; 32],
    authority: &[u8; 32],
    liquidatee_marginfi: &[u8; 32],
    vault_authority: &[u8; 32],
    liquidity_vault: &[u8; 32],
    insurance_vault: &[u8; 32],
    asset_amount: u64,
    liquidator_pairs: u8,
    liquidatee_pairs: u8,
    remaining: &[AccountMeta],
) -> LiquidationIx {
    let mut accounts = vec![
        make_meta(group, false, false),
        make_meta(asset_bank, false, true),
        make_meta(liab_bank, false, true),
        make_meta(liquidator_marginfi, false, true),
        make_meta(authority, true, false),
        make_meta(liquidatee_marginfi, false, true),
        make_meta(vault_authority, false, false),
        make_meta(liquidity_vault, false, true),
        make_meta(insurance_vault, false, true),
        make_meta(&crate::tx::TOKEN_PROGRAM_ID, false, false),
    ];
    accounts.extend_from_slice(remaining);

    let mut data = Vec::with_capacity(18);
    data.extend_from_slice(&DISC_LIQUIDATE);
    data.extend_from_slice(&asset_amount.to_le_bytes());
    // Order: liquidatee_accounts first, then liquidator_accounts (matches on-chain program
    // at programs/marginfi/src/instructions/marginfi_account/liquidate.rs:158:
    //   fn lending_account_liquidate(ctx, asset_amount: u64, liquidatee_accounts: u8, liquidator_accounts: u8)
    data.push(liquidatee_pairs * 2);
    data.push(liquidator_pairs * 2);

    LiquidationIx {
        program_id: MARGINFI_PROGRAM_ID,
        accounts,
        data,
    }
}

/// Build `LendingAccountWithdraw` instruction.
/// Data: amount: u64 (8B) + withdraw_all: Option<bool> (1B for None, 2B for Some)
/// Accounts (8): group, marginfi_account, authority, bank, dest_ata, vault_auth, vault, token_program
pub fn build_withdraw_ix(
    group: &[u8; 32],
    marginfi_account: &[u8; 32],
    authority: &[u8; 32],
    bank: &[u8; 32],
    dest_ata: &[u8; 32],
    vault_authority: &[u8; 32],
    liquidity_vault: &[u8; 32],
    amount: u64,
    withdraw_all: bool,
) -> LiquidationIx {
    let mut data = Vec::with_capacity(18);
    data.extend_from_slice(&DISC_WITHDRAW);
    data.extend_from_slice(&amount.to_le_bytes());
    data.push(1u8); // Option::Some
    data.push(if withdraw_all { 1u8 } else { 0u8 });

    LiquidationIx {
        program_id: MARGINFI_PROGRAM_ID,
        accounts: vec![
            make_meta(group, false, false),
            make_meta(marginfi_account, false, true),
            make_meta(authority, true, false),
            make_meta(bank, false, true),
            make_meta(dest_ata, false, true),
            make_meta(vault_authority, false, false),
            make_meta(liquidity_vault, false, true),
            make_meta(&crate::tx::TOKEN_PROGRAM_ID, false, false),
        ],
        data,
    }
}

/// Build `LendingAccountRepay` instruction.
/// Data: amount: u64 (8B) + repay_all: Option<bool> (1B for None, 2B for Some)
/// Accounts (7): group, marginfi_account, authority, bank, src_ata, vault, token_program
pub fn build_repay_ix(
    group: &[u8; 32],
    marginfi_account: &[u8; 32],
    authority: &[u8; 32],
    bank: &[u8; 32],
    src_ata: &[u8; 32],
    liquidity_vault: &[u8; 32],
    amount: u64,
    repay_all: bool,
) -> LiquidationIx {
    let mut data = Vec::with_capacity(18);
    data.extend_from_slice(&DISC_REPAY);
    data.extend_from_slice(&amount.to_le_bytes());
    data.push(1u8); // Option::Some
    data.push(if repay_all { 1u8 } else { 0u8 });

    LiquidationIx {
        program_id: MARGINFI_PROGRAM_ID,
        accounts: vec![
            make_meta(group, false, false),
            make_meta(marginfi_account, false, true),
            make_meta(authority, true, false),
            make_meta(bank, false, true),
            make_meta(src_ata, false, true),
            make_meta(liquidity_vault, false, true),
            make_meta(&crate::tx::TOKEN_PROGRAM_ID, false, false),
        ],
        data,
    }
}

/// Build `LendingAccountEndFlashloan` instruction.
/// Data: none (just 8B discriminator)
/// Accounts: marginfi_account, authority + remaining (bank, oracle) pairs for health check
pub fn build_end_flashloan_ix(marginfi_account: &[u8; 32], authority: &[u8; 32]) -> LiquidationIx {
    let accounts = vec![
        make_meta(marginfi_account, false, true),
        make_meta(authority, true, false),
    ];

    LiquidationIx {
        program_id: MARGINFI_PROGRAM_ID,
        accounts,
        data: DISC_END_FLASHLOAN.to_vec(),
    }
}

/// Derive a bank's liquidity vault PDA.
pub fn derive_liquidity_vault_pda(bank_pk: &[u8; 32]) -> ([u8; 32], u8) {
    let seeds = &[LIQUIDITY_VAULT_SEED, bank_pk];
    let (pk, bump) =
        Pubkey::find_program_address(seeds, &Pubkey::new_from_array(MARGINFI_PROGRAM_ID));
    (pk.to_bytes(), bump)
}

/// Derive a bank's liquidity vault authority PDA.
pub fn derive_liquidity_vault_authority_pda(bank_pk: &[u8; 32]) -> ([u8; 32], u8) {
    let seeds = &[LIQUIDITY_VAULT_AUTHORITY_SEED, bank_pk];
    let (pk, bump) =
        Pubkey::find_program_address(seeds, &Pubkey::new_from_array(MARGINFI_PROGRAM_ID));
    (pk.to_bytes(), bump)
}
