use pinocchio::Address;
use sha2::{Digest, Sha256};

pub const INTENT_PDA_SEED: &[u8] = b"intent";
pub const PREIMAGE_DOMAIN: &[u8] = b"isv1";

pub fn hash_intent(
    refund: &Address,
    mint: &Address,
    amount_in: u64,
    salt: &[u8; 32],
    executor: &Address,
    transfer_nb: u8,
    transfer_destinations: &[Address],
    transfer_min_amounts: &[u64],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(PREIMAGE_DOMAIN);
    hasher.update(refund.as_ref());
    hasher.update(mint.as_ref());
    hasher.update(amount_in.to_le_bytes());
    hasher.update(salt.as_slice());
    hasher.update(executor.as_ref());
    hasher.update([transfer_nb]);
    let n = transfer_nb as usize;
    for i in 0..n {
        hasher.update(transfer_destinations[i].as_ref());
        hasher.update(transfer_min_amounts[i].to_le_bytes());
    }
    hasher.finalize().into()
}
