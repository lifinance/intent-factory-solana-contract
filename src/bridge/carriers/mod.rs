//! The carrier registry: every carrier program this build can decode, one
//! module per carrier.
//!
//! A carrier is admitted by adding its module here and its program id to
//! [`REGISTERED_CARRIERS`]. `cpi_scan::bind_accounts` refuses a batch unless
//! exactly one CPI targets a member of that set, so the registry is also the
//! gate on which programs `execute_bridge` will ever sign for.

pub mod lifi_intents;

use pinocchio::Address;

/// Every carrier program this build can decode. `bind_accounts` refuses a batch
/// unless exactly one CPI targets a member of this set.
pub const REGISTERED_CARRIERS: &[Address] = &[lifi_intents::PROGRAM_ID];

pub fn is_registered_carrier(program_id: &Address) -> bool {
    REGISTERED_CARRIERS.iter().any(|id| id == program_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_recognises_exactly_its_members() {
        assert!(is_registered_carrier(&lifi_intents::PROGRAM_ID));
        assert!(!is_registered_carrier(&Address::new_from_array([0u8; 32])));
        assert!(!is_registered_carrier(&pinocchio_token::ID));
        assert!(!is_registered_carrier(&pinocchio_system::ID));
    }
}
