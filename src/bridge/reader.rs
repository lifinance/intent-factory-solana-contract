//! Cursor readers the carrier decoder needs beyond `helpers`.
//!
//! `helpers` already owns `read_u64_le`, `read_u16_le` and `read_address`; this
//! module adds the widths Borsh-encoded carrier payloads use and nothing else.
//! Every reader follows the same contract as its `helpers` sibling: the cursor
//! advances only on success, and a short buffer is `InsufficientData`.

use pinocchio::error::ProgramError;

use crate::errors::IntentSolverError;

/// Reads `N` raw bytes.
pub fn take<const N: usize>(rest: &[u8], cursor: &mut usize) -> Result<[u8; N], ProgramError> {
    let bytes = rest
        .get(*cursor..)
        .and_then(<[u8]>::first_chunk::<N>)
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor += N;
    Ok(*bytes)
}

/// Reads a Borsh `Vec<u8>` / `String` body: a `u32` LE length followed by that
/// many bytes. Returns the body without copying it.
pub fn read_len_prefixed<'a>(rest: &'a [u8], cursor: &mut usize) -> Result<&'a [u8], ProgramError> {
    let mut at = *cursor;
    let len = u32::from_le_bytes(take(rest, &mut at)?) as usize;
    let body = rest
        .get(at..)
        .and_then(|r| r.get(..len))
        .ok_or(IntentSolverError::InsufficientData)?;
    *cursor = at + len;
    Ok(body)
}

/// Reads a big-endian `u256` word that must fit in its low `N` bytes, and returns
/// those bytes.
///
/// The carrier encodes chain ids and output amounts as 32-byte big-endian words.
/// Refusing a value that does not fit rather than truncating it keeps the
/// committed `dest_chain_id` unambiguous and the output rule comparing the
/// amount the carrier actually promised.
pub fn read_u256_be_low<const N: usize>(
    rest: &[u8],
    cursor: &mut usize,
) -> Result<[u8; N], ProgramError> {
    let word = take::<32>(rest, cursor)?;
    let (high, low) = word.split_at(32 - N);
    if high.iter().any(|byte| *byte != 0) {
        return Err(IntentSolverError::MalformedCarrierData.into());
    }
    let mut out = [0u8; N];
    out.copy_from_slice(low);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_advances_and_refuses_a_short_buffer_in_place() {
        let buf = [1u8, 2, 3, 4, 5];
        let mut cursor = 1usize;
        assert_eq!(take::<3>(&buf, &mut cursor).unwrap(), [2, 3, 4]);
        assert_eq!(cursor, 4);
        assert_eq!(
            take::<2>(&buf, &mut cursor).unwrap_err(),
            IntentSolverError::InsufficientData.into()
        );
        assert_eq!(cursor, 4);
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
        assert_eq!(
            read_len_prefixed(&lying, &mut cursor).unwrap_err(),
            IntentSolverError::InsufficientData.into()
        );
    }

    #[test]
    fn u256_be_low_fits_or_refuses() {
        let mut word = [0u8; 32];
        word[24..].copy_from_slice(&8453u64.to_be_bytes());
        let mut cursor = 0usize;
        assert_eq!(
            u64::from_be_bytes(read_u256_be_low(&word, &mut cursor).unwrap()),
            8453
        );
        let mut overflow = word;
        overflow[23] = 1;
        assert_eq!(
            read_u256_be_low::<8>(&overflow, &mut 0).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );

        // The split is at exactly 16 bytes: the top byte of the low half is a
        // valid u128, the bottom byte of the high half is not.
        let mut top_of_low = [0u8; 32];
        top_of_low[16] = 1;
        assert_eq!(
            u128::from_be_bytes(read_u256_be_low(&top_of_low, &mut 0).unwrap()),
            1u128 << 120
        );
        let mut overflow = [0u8; 32];
        overflow[15] = 1;
        assert_eq!(
            read_u256_be_low::<16>(&overflow, &mut 0).unwrap_err(),
            IntentSolverError::MalformedCarrierData.into()
        );
    }
}
