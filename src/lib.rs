use pinocchio::{entrypoint, error::ProgramError, AccountView, Address, ProgramResult};

pub mod bridge;
pub mod constants;
pub mod errors;
pub mod helpers;
pub mod instructions;
pub mod intent_hash;

// Off-chain-only parser mirror for property tests + kani proofs. Excluded from
// the on-chain (`cargo build-sbf`) build, so it cannot affect the deployed binary.
#[cfg(not(target_os = "solana"))]
pub mod parser_mirror;

#[cfg(feature = "v1")]
use crate::instructions::execute::execute;
use crate::instructions::execute_bridge::execute_bridge;
#[cfg(feature = "v1")]
use crate::instructions::refund::refund;
#[cfg(feature = "v1")]
use crate::instructions::refund_foreign::refund_foreign;
use crate::instructions::refund_foreign_bridge::refund_foreign_bridge;

entrypoint!(process_instruction);

pub fn process_instruction(
    program_id: &Address,
    accounts: &mut [AccountView],
    instruction_data: &[u8],
) -> ProgramResult {
    if instruction_data.is_empty() {
        return Err(ProgramError::InvalidInstructionData);
    }

    let variant = instruction_data[0];
    let rest = &instruction_data[1..];

    // Without the `v1` feature the same-chain variants are not compiled in and
    // fall through to the catch-all, so a v1 instruction sent to a bridge-only
    // deployment is refused as an unknown variant rather than half-handled.
    match variant {
        #[cfg(feature = "v1")]
        0 => execute(program_id, accounts, rest),
        #[cfg(feature = "v1")]
        1 => refund(program_id, accounts, rest),
        #[cfg(feature = "v1")]
        2 => refund_foreign(program_id, accounts, rest),
        3 => execute_bridge(program_id, accounts, rest),
        4 => refund_foreign_bridge(program_id, accounts, rest),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}
