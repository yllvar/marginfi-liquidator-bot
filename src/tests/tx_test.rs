use crate::tx::{
    build_create_ata_ix, build_cu_limit_ix, build_cu_price_ix, build_jito_tip_ix,
    COMPUTE_BUDGET_ID, SYSTEM_PROGRAM_ID, TOKEN_PROGRAM_ID,
};

#[test]
fn test_build_cu_limit_ix() {
    let ix = build_cu_limit_ix(1_400_000);
    assert_eq!(ix.accounts.len(), 0);
    assert_eq!(ix.program_id, COMPUTE_BUDGET_ID);
    assert_eq!(ix.data.len(), 8);
    // Bincode discriminator for SetComputeUnitLimit is 2u32
    let mut expected = 2u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&1_400_000u32.to_le_bytes());
    assert_eq!(ix.data, expected);
}

#[test]
fn test_build_cu_limit_ix_min() {
    let ix = build_cu_limit_ix(0);
    assert_eq!(ix.data[4..8], [0, 0, 0, 0]);
}

#[test]
fn test_build_cu_price_ix() {
    let ix = build_cu_price_ix(10_000);
    assert_eq!(ix.accounts.len(), 0);
    assert_eq!(ix.program_id, COMPUTE_BUDGET_ID);
    assert_eq!(ix.data.len(), 12);
    // Bincode discriminator for SetComputeUnitPrice is 3u32
    let mut expected = 3u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&10_000u64.to_le_bytes());
    assert_eq!(ix.data, expected);
}

#[test]
fn test_build_create_ata_ix() {
    let funder = [1u8; 32];
    let ata = [2u8; 32];
    let wallet = [3u8; 32];
    let mint = [4u8; 32];
    let ix = build_create_ata_ix(&funder, &ata, &wallet, &mint);
    assert_eq!(ix.accounts.len(), 6);
    assert_eq!(ix.data.len(), 0);
    // funder signer+writable
    assert_eq!(ix.accounts[0].pubkey, funder);
    assert!(ix.accounts[0].is_signer);
    assert!(ix.accounts[0].is_writable);
    // ata writable
    assert_eq!(ix.accounts[1].pubkey, ata);
    assert!(!ix.accounts[1].is_signer);
    assert!(ix.accounts[1].is_writable);
    // wallet
    assert_eq!(ix.accounts[2].pubkey, wallet);
    // mint
    assert_eq!(ix.accounts[3].pubkey, mint);
    // system program
    assert_eq!(ix.accounts[4].pubkey, SYSTEM_PROGRAM_ID);
    // token program
    assert_eq!(ix.accounts[5].pubkey, TOKEN_PROGRAM_ID);
}

#[test]
fn test_build_jito_tip_ix() {
    let from = [1u8; 32];
    let tip_acct = [2u8; 32];
    let lamports = 12_000_000u64; // 0.012 SOL
    let ix = build_jito_tip_ix(&from, &tip_acct, lamports);
    assert_eq!(ix.accounts.len(), 2);
    assert_eq!(ix.accounts[0].pubkey, from);
    assert!(ix.accounts[0].is_signer);
    assert!(ix.accounts[0].is_writable);
    assert_eq!(ix.accounts[1].pubkey, tip_acct);
    assert!(!ix.accounts[1].is_signer);
    assert!(ix.accounts[1].is_writable);
    // SystemProgram Transfer discriminator: 2u32 LE
    let mut expected = 2u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&lamports.to_le_bytes());
    assert_eq!(ix.data, expected);
}

#[test]
fn test_jito_tip_accounts_not_empty() {
    let accounts = crate::tx::jito_tip_accounts();
    assert!(!accounts.is_empty());
    assert_eq!(accounts.len(), 8);
}

#[test]
fn test_compute_budget_id_is_correct() {
    // Verify program ID decodes to "ComputeBudget111111111111111111111111111111"
    let encoded = bs58::encode(&COMPUTE_BUDGET_ID).into_string();
    assert_eq!(encoded, "ComputeBudget111111111111111111111111111111");
}
