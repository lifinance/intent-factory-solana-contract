//! A one-syscall logging shim for `execute_bridge`'s only diagnostic.
//!
//! pinocchio exposes no `msg!`, and the rest of this program logs nothing at all.
//! `execute_bridge` needs exactly one diagnostic: when the recomputed commitment
//! does not match the PDA the caller presented, the failure is `InvalidPda` with
//! no indication of *which* term diverged. Emitting the recomputed salt and hash
//! turns an opaque rejection into something an operator can diff against the
//! bundle row, at the cost of one syscall on a path that is already aborting.
//!
//! `sol_log_data` takes the fields verbatim and lets the runtime base64 them, so
//! no formatting code enters the binary.

/// Emits `Program data: <base64>…`, one entry per field. No-op off-chain.
#[inline(always)]
pub fn log_bytes(fields: &[&[u8]]) {
    #[cfg(any(target_os = "solana", target_arch = "bpf"))]
    unsafe {
        pinocchio::syscalls::sol_log_data(fields as *const _ as *const u8, fields.len() as u64);
    }
    #[cfg(not(any(target_os = "solana", target_arch = "bpf")))]
    let _ = fields;
}
