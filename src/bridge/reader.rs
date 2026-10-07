//! Cursor readers the carrier decoders need beyond `helpers`.
//!
//! `helpers` already owns `read_u64_le`, `read_u16_le` and `read_address`; this
//! module adds the widths Borsh-encoded carrier payloads use and nothing else.
//! Every reader follows the same contract as its `helpers` sibling: bounds are
//! `checked_add`-ed before the slice, the cursor advances only on success, and a
//! short buffer is `InsufficientData`.

use bytemuck::pod_read_unaligned;
use pinocchio::error::ProgramError;

use crate::errors::IntentSolverError;

pub fn read_u8(rest: &[u8], cursor: &mut usize) -> Result<u8, ProgramError> {
    let byte = *rest
        .get(*cursor)
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor += 1;
    Ok(byte)
}

pub fn read_u32_le(rest: &[u8], cursor: &mut usize) -> Result<u32, ProgramError> {
    let end = cursor
        .checked_add(4)
        .ok_or(IntentSolverError::InsufficientData)?;
    let slice = rest
        .get(*cursor..end)
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor = end;
    Ok(pod_read_unaligned::<u32>(slice))
}

pub fn read_u128_le(rest: &[u8], cursor: &mut usize) -> Result<u128, ProgramError> {
    let end = cursor
        .checked_add(16)
        .ok_or(IntentSolverError::InsufficientData)?;
    let slice = rest
        .get(*cursor..end)
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor = end;
    Ok(pod_read_unaligned::<u128>(slice))
}

/// Reads a raw 32-byte value. Distinct from `helpers::read_address` because a
/// carrier's 32-byte fields are frequently NOT Solana addresses — an EVM
/// recipient or token is a right-aligned 20-byte value in a 32-byte word.
pub fn read_bytes32(rest: &[u8], cursor: &mut usize) -> Result<[u8; 32], ProgramError> {
    let end = cursor
        .checked_add(32)
        .ok_or(IntentSolverError::InsufficientData)?;
    let slice = rest
        .get(*cursor..end)
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor = end;
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(slice);
    Ok(bytes)
}

/// Reads a Borsh `Vec<u8>` / `String` body: a `u32` LE length followed by that
/// many bytes. Returns the body without copying it.
pub fn read_len_prefixed<'a>(rest: &'a [u8], cursor: &mut usize) -> Result<&'a [u8], ProgramError> {
    let len = read_u32_le(rest, cursor)? as usize;
    let end = cursor
        .checked_add(len)
        .ok_or(IntentSolverError::InsufficientData)?;
    let body = rest
        .get(*cursor..end)
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor = end;
    Ok(body)
}

/// Reads a big-endian `u256` that must fit in a `u64`.
///
/// Carriers that speak an EVM-shaped wire encode chain ids as 32-byte big-endian
/// words. Refusing a value above `u64::MAX` rather than truncating is what keeps
/// the committed `dest_chain_id` unambiguous: two distinct u256 chain ids must
/// never fold onto the same committed term.
pub fn read_u256_be_as_u64(rest: &[u8], cursor: &mut usize) -> Result<u64, ProgramError> {
    let word = read_bytes32(rest, cursor)?;
    let (high, low) = word.split_at(24);
    if high.iter().any(|byte| *byte != 0) {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }
    let mut tail = [0u8; 8];
    tail.copy_from_slice(low);
    Ok(u64::from_be_bytes(tail))
}

/// Reads a big-endian `u256` that must fit in a `u128`.
///
/// The carrier's promised output amount is a 32-byte big-endian word in raw
/// destination-token units, which can exceed `u64` for 18-decimal tokens. The
/// output rule (`ratio::output_meets_rate`) takes it as a `u128`, so the word
/// must fit one; refusing a larger value rather than truncating it keeps the
/// rule comparing the amount the carrier actually promised.
pub fn read_u256_be_as_u128(rest: &[u8], cursor: &mut usize) -> Result<u128, ProgramError> {
    let word = read_bytes32(rest, cursor)?;
    let (high, low) = word.split_at(16);
    if high.iter().any(|byte| *byte != 0) {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }
    let mut tail = [0u8; 16];
    tail.copy_from_slice(low);
    Ok(u128::from_be_bytes(tail))
}

/// Refuses any byte the caller has not consumed. Carrier payloads are
/// fixed-shape, so a trailing byte means the decoder and the payload disagree.
pub fn assert_consumed(cursor: usize, len: usize) -> Result<(), ProgramError> {
    if cursor != len {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readers_advance_and_refuse_short_buffers() {
        let mut buf = Vec::new();
        buf.push(7u8);
        buf.extend_from_slice(&9u32.to_le_bytes());
        buf.extend_from_slice(&11u128.to_le_bytes());
        buf.extend_from_slice(&[3u8; 32]);

        let mut cursor = 0usize;
        assert_eq!(read_u8(&buf, &mut cursor).unwrap(), 7);
        assert_eq!(read_u32_le(&buf, &mut cursor).unwrap(), 9);
        assert_eq!(read_u128_le(&buf, &mut cursor).unwrap(), 11);
        assert_eq!(read_bytes32(&buf, &mut cursor).unwrap(), [3u8; 32]);
        assert_eq!(cursor, buf.len());
        assert_consumed(cursor, buf.len()).unwrap();

        for width in [0usize, 1, 5, 21] {
            let mut short = 0usize;
            assert!(read_bytes32(&buf[..width.min(buf.len())], &mut short).is_err());
        }
    }

    #[test]
    fn len_prefixed_reads_body_and_refuses_overrun() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(&[1, 2, 3]);
        let mut cursor = 0usize;
        assert_eq!(read_len_prefixed(&buf, &mut cursor).unwrap(), &[1, 2, 3]);
        assert_eq!(cursor, buf.len());

        let mut lying = Vec::new();
        lying.extend_from_slice(&64u32.to_le_bytes());
        lying.extend_from_slice(&[1, 2, 3]);
        let mut cursor = 0usize;
        assert!(read_len_prefixed(&lying, &mut cursor).is_err());
    }

    #[test]
    fn u256_be_fits_u64_or_refuses() {
        let mut word = [0u8; 32];
        word[24..].copy_from_slice(&8453u64.to_be_bytes());
        let mut cursor = 0usize;
        assert_eq!(read_u256_be_as_u64(&word, &mut cursor).unwrap(), 8453);

        // Any bit above the low 8 bytes is a chain id this program cannot commit to.
        let mut overflow = word;
        overflow[23] = 1;
        let mut cursor = 0usize;
        assert!(read_u256_be_as_u64(&overflow, &mut cursor).is_err());
    }

    #[test]
    fn u256_be_fits_u128_or_refuses() {
        let mut word = [0u8; 32];
        word[16..].copy_from_slice(&7u128.to_be_bytes());
        let mut cursor = 0usize;
        assert_eq!(read_u256_be_as_u128(&word, &mut cursor).unwrap(), 7);

        // The split is at exactly 16 bytes: the top bit of the low half is a
        // valid u128, the bottom bit of the high half is not.
        let mut top_of_low = [0u8; 32];
        top_of_low[16] = 1;
        let mut cursor = 0usize;
        assert_eq!(
            read_u256_be_as_u128(&top_of_low, &mut cursor).unwrap(),
            1u128 << 120
        );

        let mut overflow = [0u8; 32];
        overflow[15] = 1;
        let mut cursor = 0usize;
        assert_eq!(
            read_u256_be_as_u128(&overflow, &mut cursor).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );
    }

    #[test]
    fn assert_consumed_refuses_trailing_bytes() {
        assert!(assert_consumed(3, 4).is_err());
        assert!(assert_consumed(5, 4).is_err());
        assert!(assert_consumed(4, 4).is_ok());
    }
}
