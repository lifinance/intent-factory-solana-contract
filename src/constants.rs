use pinocchio::Address;

pub const MAX_TRANSFER_NB: u8 = 8;

pub const MAX_CPI_NB: u8 = 16;
pub const MAX_ACC_PER_CPI: u8 = 128;
pub const MAX_OVERRIDE_PER_CPI: u8 = 32;

pub const FLAG_INNER_WRITABLE: u8 = 1;
pub const FLAG_INNER_SIGNER: u8 = 2;

/// spl-memo v3 (`MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr`). Token-2022's
/// `MemoTransfer` extension only accepts a memo that is the immediately
/// preceding sibling CPI of the transfer, so the refund tail must emit it.
pub const MEMO_PROGRAM_ID: Address = Address::new_from_array([
    0x05, 0x4a, 0x53, 0x5a, 0x99, 0x29, 0x21, 0x06, 0x4d, 0x24, 0xe8, 0x71, 0x60, 0xda, 0x38, 0x7c,
    0x7c, 0x35, 0xb5, 0xdd, 0xbc, 0x92, 0xbb, 0x81, 0xe4, 0x1f, 0xa8, 0x40, 0x41, 0x05, 0x44, 0x8d,
]);
