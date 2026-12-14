//! Cross-chain (v2) intent support: the pieces `execute_bridge` composes.
//!
//! A v1 intent proves delivery by balance delta on this chain. A cross-chain
//! intent cannot — the value leaves through a carrier and arrives elsewhere — so
//! v2 proves two different things instead:
//!
//! * **Terms** — the carrier instruction about to be executed is decoded, its
//!   user-facing terms (destination chain, recipient, token) are rebuilt from the
//!   bytes, and the deposit address is re-derived from them. A route that would
//!   deliver anywhere other than what the depositor was promised produces a
//!   different address and cannot be executed. See `commitment`.
//! * **Custody** — the account the carrier credits is re-derived from the same
//!   bytes and the balance-delta checks `execute` uses assert the funds arrived
//!   there. See the decoder's `expected_custody`, which `policy::bind` asserts.
//!
//! The two halves meet in `policy`: the carrier decoder (`lifi_intents`) owns
//! shape and returns one normalized `CarrierFacts`; `policy::bind` owns every
//! comparison with the intent.
//!
//! Neither proof names a carrier in the commitment: it binds what is delivered,
//! never which carrier delivers it.

pub mod commitment;
pub mod cpi_scan;
pub mod lifi_intents;
pub mod log;
pub mod policy;
pub mod prefix;
pub mod ratio;
pub mod reader;
