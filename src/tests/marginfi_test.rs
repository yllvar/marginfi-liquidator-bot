use std::collections::HashMap;

use crate::marginfi::{
    self, derive_liquidity_vault_authority_pda, derive_liquidity_vault_pda, BalanceData, BankData,
    MarginfiAccountData, ACCOUNT_DISCRIMINATOR_ACCOUNT, ACCOUNT_DISCRIMINATOR_BANK,
    DISC_END_FLASHLOAN, DISC_INITIALIZE_ACCOUNT_PDA, DISC_LIQUIDATE, DISC_REPAY,
    DISC_START_FLASHLOAN, DISC_WITHDRAW, I80F48,
};
use crate::tests::vectors;

#[test]
fn test_i80f48_from_le_bytes_zero() {
    let val = I80F48::from_le_bytes(&[0u8; 16]);
    assert_eq!(val.to_f64(), 0.0);
    assert!(val.is_zero());
}

#[test]
fn test_i80f48_from_le_bytes_nonzero() {
    let bytes: &[u8] = &[0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let val = I80F48::from_le_bytes(bytes);
    assert!((val.to_f64() - 1.0).abs() < 1e-9);
}

#[test]
fn test_i80f48_from_le_bytes_read_first_16() {
    let bytes: &[u8] = &[
        0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF,
    ];
    let val = I80F48::from_le_bytes(bytes);
    assert!((val.to_f64() - 1.0).abs() < 1e-9);
}

#[test]
fn test_decode_account_too_short() {
    let result = MarginfiAccountData::decode(&[0u8; 100]);
    assert!(result.is_err());
}

#[test]
fn test_decode_account_wrong_discriminator() {
    let mut data = vectors::MARGINFI_ACCOUNT_BYTES.to_vec();
    data[0] = 0xFF;
    let result = MarginfiAccountData::decode(&data);
    assert!(result.is_err());
}

#[test]
fn test_decode_account_valid() {
    let account = MarginfiAccountData::decode(vectors::MARGINFI_ACCOUNT_BYTES).unwrap();
    assert_eq!(account.group.to_vec(), vectors::MARGINFI_ACCOUNT_GROUP);
    assert_eq!(
        account.authority.to_vec(),
        vectors::MARGINFI_ACCOUNT_AUTHORITY
    );
    let _ = account.has_debt();
}

#[test]
fn test_decode_bank_too_short() {
    let result = BankData::decode(&[0u8; 100]);
    assert!(result.is_err());
}

#[test]
fn test_decode_bank_wrong_discriminator() {
    let mut data = vectors::BANK_BYTES.to_vec();
    data[0] = 0xFF;
    let result = BankData::decode(&data);
    assert!(result.is_err());
}

#[test]
fn test_decode_bank_valid() {
    let bank = BankData::decode(vectors::BANK_BYTES).unwrap();
    let _ = bank.mint;
    let _ = bank.mint_decimals;
}

#[test]
fn test_has_debt_false() {
    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        balances: vec![BalanceData {
            active: true,
            bank_pk: [0u8; 32],
            asset_shares: I80F48::from_le_bytes(&[0u8; 16]),
            liability_shares: I80F48::from_le_bytes(&[0u8; 16]),
        }],
        account_flags: 0,
    };
    assert!(!account.has_debt());
}

#[test]
fn test_has_debt_true() {
    let one: &[u8] = &[0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        balances: vec![BalanceData {
            active: true,
            bank_pk: [0u8; 32],
            asset_shares: I80F48::from_le_bytes(&[0u8; 16]),
            liability_shares: I80F48::from_le_bytes(one),
        }],
        account_flags: 0,
    };
    assert!(account.has_debt());
}

fn make_one() -> I80F48 {
    I80F48::from_le_bytes(&[0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0])
}

fn make_bank(bank_pk: [u8; 32]) -> BankData {
    BankData {
        pubkey: bank_pk,
        mint: [0u8; 32],
        mint_decimals: 6,
        group: [0u8; 32],
        asset_share_value: make_one(),
        liability_share_value: make_one(),
        liquidity_vault: [0u8; 32],
        liquidity_vault_bump: 255,
        liquidity_vault_authority_bump: 255,
        insurance_vault: [0u8; 32],
        asset_weight_maint: make_one(),
        liability_weight_maint: make_one(),
        oracle_keys: vec![],
        last_oracle_price: I80F48::from_le_bytes(&[0u8; 16]),
    }
}

#[test]
fn test_compute_health_healthy() {
    let bank_pk = [1u8; 32];
    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        balances: vec![BalanceData {
            active: true,
            bank_pk,
            asset_shares: make_one(),
            liability_shares: I80F48::from_le_bytes(&[0u8; 16]),
        }],
        account_flags: 0,
    };
    let mut banks = HashMap::new();
    banks.insert(bank_pk, make_bank(bank_pk));
    let health = marginfi::compute_maintenance_health(&account, &banks);
    assert!(health > 0.0);
}

#[test]
fn test_compute_health_unhealthy() {
    let bank_pk = [1u8; 32];
    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        balances: vec![BalanceData {
            active: true,
            bank_pk,
            asset_shares: I80F48::from_le_bytes(&[0u8; 16]),
            liability_shares: make_one(),
        }],
        account_flags: 0,
    };
    let mut banks = HashMap::new();
    banks.insert(bank_pk, make_bank(bank_pk));
    let health = marginfi::compute_maintenance_health(&account, &banks);
    assert!(health < 0.0);
}

#[test]
fn test_compute_health_empty_banks() {
    let bank_pk = [1u8; 32];
    let account = MarginfiAccountData {
        group: [0u8; 32],
        authority: [0u8; 32],
        balances: vec![BalanceData {
            active: true,
            bank_pk,
            asset_shares: make_one(),
            liability_shares: I80F48::from_le_bytes(&[0u8; 16]),
        }],
        account_flags: 0,
    };
    let banks = HashMap::new();
    let health = marginfi::compute_maintenance_health(&account, &banks);
    assert_eq!(health, 0.0);
}

#[test]
fn test_discriminator_bank() {
    assert_eq!(
        ACCOUNT_DISCRIMINATOR_BANK,
        [142, 49, 166, 242, 50, 66, 97, 188]
    );
}

#[test]
fn test_discriminator_account() {
    assert_eq!(
        ACCOUNT_DISCRIMINATOR_ACCOUNT,
        [67, 178, 130, 109, 126, 114, 28, 42]
    );
}

#[test]
fn test_instruction_discriminators() {
    let discriminators = [
        DISC_INITIALIZE_ACCOUNT_PDA,
        DISC_START_FLASHLOAN,
        DISC_LIQUIDATE,
        DISC_WITHDRAW,
        DISC_REPAY,
        DISC_END_FLASHLOAN,
    ];
    for disc in &discriminators {
        assert_eq!(disc.len(), 8);
        assert!(disc.iter().any(|&b| b != 0));
    }
}

#[test]
fn test_derive_liquidity_vault_pda() {
    let bank_pk = [42u8; 32];
    let (vault_pk, _vault_bump) = derive_liquidity_vault_pda(&bank_pk);
    let (auth_pk, _auth_bump) = derive_liquidity_vault_authority_pda(&bank_pk);
    assert_ne!(vault_pk, auth_pk, "vault and auth PDAs should differ");
}
