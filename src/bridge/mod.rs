//! Cross-chain (v2) intent support: the carrier registry and the pieces
//! `execute_bridge` composes.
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
//!   there. See each decoder's `expected_custody`, which `policy::bind` asserts.
//!
//! The two halves meet in `facts`: a carrier decoder (`carriers`) owns shape and
//! returns one normalized `CarrierFacts`; `policy::bind` owns every comparison
//! with the intent and runs the same way for every carrier. A second carrier is
//! therefore a decoder and a registry line, never a second policy.
//!
//! Neither proof names a carrier in the commitment: the decoder is chosen by the
//! program id of the one registered carrier CPI in the batch, so a bundle stays
//! free to route through any admitted carrier at solve time; the commitment
//! binds what is delivered, never which carrier delivers it.

pub mod carriers;
pub mod commitment;
pub mod cpi_scan;
pub mod facts;
pub mod log;
pub mod policy;
pub mod prefix;
pub mod ratio;
pub mod reader;

pub use carriers::{
    decode_carrier, is_registered_carrier, registered_carrier, CarrierEntry, REGISTERED_CARRIERS,
};
