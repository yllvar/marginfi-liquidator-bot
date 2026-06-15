use crate::marginfi::{
    build_end_flashloan_ix, build_initialize_marginfi_account_ix, build_liquidate_ix,
    build_repay_ix, build_start_flashloan_ix, build_withdraw_ix, DISC_END_FLASHLOAN,
    DISC_INITIALIZE_ACCOUNT_PDA, DISC_LIQUIDATE, DISC_REPAY, DISC_START_FLASHLOAN, DISC_WITHDRAW,
};
use crate::tx::AccountMeta;

#[test]
fn test_initialize_marginfi_account_ix() {
    let group = [1u8; 32];
    let marginfi_account = [2u8; 32];
    let authority = [3u8; 32];
    let index = 0u16;
    let ix =
        build_initialize_marginfi_account_ix(&marginfi_account, &authority, &group, index, None);
    // 6 accounts
    assert_eq!(ix.accounts.len(), 6);
    // Discriminator
    assert_eq!(ix.data[..8], DISC_INITIALIZE_ACCOUNT_PDA);
    // Account index in data after discriminator
    let data_index = u16::from_le_bytes([ix.data[8], ix.data[9]]);
    assert_eq!(data_index, 0);
}

#[test]
fn test_start_flashloan_ix() {
    let mfi_acct = [1u8; 32];
    let authority = [2u8; 32];
    let ix = build_start_flashloan_ix(&mfi_acct, &authority, 42);
    // 3 accounts
    assert_eq!(ix.accounts.len(), 3);
    assert_eq!(ix.accounts[0].pubkey, mfi_acct);
    assert_eq!(ix.accounts[1].pubkey, authority);
    // Discriminator
    assert_eq!(ix.data[..8], DISC_START_FLASHLOAN);
    // end_index after discriminator
    let end_idx = u64::from_le_bytes(ix.data[8..16].try_into().unwrap());
    assert_eq!(end_idx, 42);
}

#[test]
fn test_liquidate_ix_basic() {
    let group = [1u8; 32];
    let asset_bank = [2u8; 32];
    let liab_bank = [3u8; 32];
    let liq_mfi = [4u8; 32];
    let authority = [5u8; 32];
    let liqee_mfi = [6u8; 32];
    let vault_auth = [7u8; 32];
    let liq_vault = [8u8; 32];
    let ins_vault = [9u8; 32];
    let amount = 1_000_000u64;
    let remaining = vec![AccountMeta {
        pubkey: [10u8; 32],
        is_signer: false,
        is_writable: false,
    }];

    let ix = build_liquidate_ix(
        &group,
        &asset_bank,
        &liab_bank,
        &liq_mfi,
        &authority,
        &liqee_mfi,
        &vault_auth,
        &liq_vault,
        &ins_vault,
        amount,
        0,
        0,
        &remaining,
    );
    // 10 fixed accounts + 1 remaining
    assert_eq!(ix.accounts.len(), 11);
    assert_eq!(ix.data[..8], DISC_LIQUIDATE);
    let ix_amount = u64::from_le_bytes(ix.data[8..16].try_into().unwrap());
    assert_eq!(ix_amount, amount);
}

#[test]
fn test_liquidate_ix_pairs_encoding() {
    // Verify the u8 field order matches on-chain: liquidatee_accounts first, then liquidator_accounts
    // On-chain: fn lending_account_liquidate(ctx, asset_amount, liquidatee_accounts: u8, liquidator_accounts: u8)
    let group = [1u8; 32];
    let asset_bank = [2u8; 32];
    let liab_bank = [3u8; 32];
    let liq_mfi = [4u8; 32];
    let authority = [5u8; 32];
    let liqee_mfi = [6u8; 32];
    let vault_auth = [7u8; 32];
    let liq_vault = [8u8; 32];
    let ins_vault = [9u8; 32];
    let amount = 1_000_000u64;
    let remaining = vec![AccountMeta {
        pubkey: [10u8; 32],
        is_signer: false,
        is_writable: false,
    }];

    // 2 liquidator pairs (4 accounts), 3 liquidatee pairs (6 accounts)
    let ix = build_liquidate_ix(
        &group,
        &asset_bank,
        &liab_bank,
        &liq_mfi,
        &authority,
        &liqee_mfi,
        &vault_auth,
        &liq_vault,
        &ins_vault,
        amount,
        2,
        3,
        &remaining,
    );
    // data layout: [disc(8)][amount(8)][liquidatee_accounts(u8)][liquidator_accounts(u8)]
    let liquidatee_accounts = ix.data[16]; // first u8 after amount
    let liquidator_accounts = ix.data[17]; // second u8 after amount
    assert_eq!(
        liquidatee_accounts,
        3 * 2,
        "liquidatee_accounts must be pairs*2 (first u8)"
    );
    assert_eq!(
        liquidator_accounts,
        2 * 2,
        "liquidator_accounts must be pairs*2 (second u8)"
    );
}

#[test]
fn test_liquidate_ix_vault_authority_is_liab_bank() {
    // Verifies that accounts 6 (vault_authority) and 7 (vault) in the liquidate
    // instruction use PDAs derived from the LIABILITY bank, not the asset bank.
    // This matches the on-chain source at liquidate.rs.
    let group = [0u8; 32];

    // Use distinct pubkeys for asset vs liab banks
    let asset_bank = [1u8; 32];
    let liab_bank = [2u8; 32];

    // Compute PDAs from both banks
    let (asset_vault_auth, _) = crate::marginfi::derive_liquidity_vault_authority_pda(&asset_bank);
    let (asset_vault, _) = crate::marginfi::derive_liquidity_vault_pda(&asset_bank);
    let (liab_vault_auth, _) = crate::marginfi::derive_liquidity_vault_authority_pda(&liab_bank);
    let (liab_vault, _) = crate::marginfi::derive_liquidity_vault_pda(&liab_bank);

    let ix = build_liquidate_ix(
        &group,
        &asset_bank,
        &liab_bank,
        &[3u8; 32],
        &[4u8; 32],
        &[5u8; 32],       // liq_mfi, authority, liqee_mfi
        &liab_vault_auth, // vault_authority — must be liab bank derived
        &liab_vault,      // vault — must be liab bank derived
        &[9u8; 32],       // insurance_vault
        1_000_000,
        0,
        0,
        &[],
    );

    // Account 6 = vault_authority
    assert_eq!(
        ix.accounts[6].pubkey, liab_vault_auth,
        "vault_authority must be liab_bank-derived PDA"
    );
    assert_ne!(
        ix.accounts[6].pubkey, asset_vault_auth,
        "vault_authority must NOT be asset_bank-derived"
    );

    // Account 7 = vault
    assert_eq!(
        ix.accounts[7].pubkey, liab_vault,
        "vault must be liab_bank-derived PDA"
    );
    assert_ne!(
        ix.accounts[7].pubkey, asset_vault,
        "vault must NOT be asset_bank-derived"
    );
}

#[test]
fn test_withdraw_ix() {
    let group = [1u8; 32];
    let mfi_acct = [2u8; 32];
    let authority = [3u8; 32];
    let bank = [4u8; 32];
    let dest_ata = [5u8; 32];
    let vault_auth = [6u8; 32];
    let liq_vault = [7u8; 32];
    let amount = 500_000u64;
    let ix = build_withdraw_ix(
        &group,
        &mfi_acct,
        &authority,
        &bank,
        &dest_ata,
        &vault_auth,
        &liq_vault,
        amount,
        false,
    );
    // 8 accounts
    assert_eq!(ix.accounts.len(), 8);
    assert_eq!(ix.data[..8], DISC_WITHDRAW);
    let ix_amount = u64::from_le_bytes(ix.data[8..16].try_into().unwrap());
    assert_eq!(ix_amount, amount);
}

#[test]
fn test_withdraw_ix_all() {
    let group = [1u8; 32];
    let mfi_acct = [2u8; 32];
    let authority = [3u8; 32];
    let bank = [4u8; 32];
    let dest_ata = [5u8; 32];
    let vault_auth = [6u8; 32];
    let liq_vault = [7u8; 32];
    let ix = build_withdraw_ix(
        &group,
        &mfi_acct,
        &authority,
        &bank,
        &dest_ata,
        &vault_auth,
        &liq_vault,
        0,
        true,
    );
    assert_eq!(ix.data[..8], DISC_WITHDRAW);
    // When withdraw_all=true, the max flag byte should be 1
    assert_eq!(ix.data[ix.data.len() - 1], 1);
}

#[test]
fn test_repay_ix() {
    let group = [1u8; 32];
    let mfi_acct = [2u8; 32];
    let authority = [3u8; 32];
    let bank = [4u8; 32];
    let src_ata = [5u8; 32];
    let liq_vault = [6u8; 32];
    let amount = 750_000u64;
    let ix = build_repay_ix(
        &group, &mfi_acct, &authority, &bank, &src_ata, &liq_vault, amount, false,
    );
    // 7 accounts
    assert_eq!(ix.accounts.len(), 7);
    assert_eq!(ix.data[..8], DISC_REPAY);
    let ix_amount = u64::from_le_bytes(ix.data[8..16].try_into().unwrap());
    assert_eq!(ix_amount, amount);
}

#[test]
fn test_repay_ix_all() {
    let group = [1u8; 32];
    let mfi_acct = [2u8; 32];
    let authority = [3u8; 32];
    let bank = [4u8; 32];
    let src_ata = [5u8; 32];
    let liq_vault = [6u8; 32];
    let ix = build_repay_ix(
        &group, &mfi_acct, &authority, &bank, &src_ata, &liq_vault, 0, true,
    );
    // When repay_all=true, the max flag byte should be 1
    assert_eq!(ix.data[ix.data.len() - 1], 1);
}

#[test]
fn test_end_flashloan_ix() {
    let mfi_acct = [1u8; 32];
    let authority = [2u8; 32];
    let ix = build_end_flashloan_ix(&mfi_acct, &authority);
    assert_eq!(ix.accounts.len(), 2);
    assert_eq!(ix.data[..8], DISC_END_FLASHLOAN);
    assert_eq!(ix.data.len(), 8);
}
