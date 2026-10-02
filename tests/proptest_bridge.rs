//! Property tests for the `execute_bridge` parsers. Host-only, no SBF or
//! mollusk: `cargo test --test proptest_bridge`.
//!
//! The important one is `bridge_scan_matches_the_execute_parser_mirror`.
//! `execute`'s CPI parser is inlined in the audited instruction and can only be
//! pinned by an off-chain copy (`parser_mirror`, see its module docs).
//! `execute_bridge` has a real parser — `cpi_scan::scan_framing` — so it can be
//! held against that same mirror directly, on arbitrary bytes. Variant 3
//! therefore gets the drift-proof pin variant 0 never could have: if the two ever
//! disagree about which byte strings are a valid CPI section, this fails.

use intent_factory::bridge::carriers::lifi_intents::parse_order;
use intent_factory::bridge::commitment::Terms;
use intent_factory::bridge::cpi_scan::{read_overrides, scan_framing};
use intent_factory::bridge::prefix::{parse_prefix, parse_refund_prefix, RefundBridgePrefix};
use intent_factory::bridge::ratio::{input_meets_rate, output_meets_rate, RATE_SCALE};
use intent_factory::constants::{MAX_ACC_PER_CPI, MAX_CPI_NB, MAX_OVERRIDE_PER_CPI};
use intent_factory::parser_mirror::{parse_cpi_section, serialize_cpi_section, CpiSpec};
use proptest::prelude::*;

/// A CPI section as the mirror describes it, with positions constrained to the
/// block's own account count.
fn cpi_spec() -> impl Strategy<Value = CpiSpec> {
    (1u8..=MAX_ACC_PER_CPI).prop_flat_map(|acc_count| {
        (
            Just(acc_count),
            prop::collection::vec(
                (0u8..acc_count, any::<u8>()),
                0..=MAX_OVERRIDE_PER_CPI as usize,
            ),
            0usize..64,
        )
            .prop_map(|(acc_count, overrides, inner_data_len)| CpiSpec {
                acc_count,
                overrides,
                inner_data_len,
            })
    })
}

proptest! {
    /// The new scanner accepts exactly the byte strings `execute`'s parser
    /// accepts, and records the same framing for each block.
    #[test]
    fn bridge_scan_matches_the_execute_parser_mirror(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let mirror = parse_cpi_section(&bytes);

        // The mirror reads `cpi_count` itself; `scan_framing` takes it as an
        // argument because the bridge prefix has already consumed it.
        let scanned = match bytes.first() {
            Some(&cpi_count) if (1..=MAX_CPI_NB).contains(&cpi_count) => {
                scan_framing(&bytes, 1, cpi_count).ok()
            }
            _ => None,
        };

        prop_assert_eq!(mirror.is_ok(), scanned.is_some());

        if let (Ok(specs), Some(framing)) = (mirror, scanned) {
            prop_assert_eq!(specs.len(), framing.count as usize);
            for (i, spec) in specs.iter().enumerate() {
                let block = &framing.blocks[i];
                prop_assert_eq!(spec.acc_count, block.acc_count);
                prop_assert_eq!(spec.overrides.len(), block.override_count as usize);
                prop_assert_eq!(spec.inner_data_len, block.data_end - block.data_start);

                let pairs = read_overrides(&bytes, block).unwrap();
                for (j, pair) in spec.overrides.iter().enumerate() {
                    prop_assert_eq!(*pair, pairs[j]);
                }
            }
        }
    }

    /// Any section the mirror can lay out, the scanner reads back identically.
    #[test]
    fn bridge_scan_roundtrips_a_serialized_section(
        specs in prop::collection::vec(cpi_spec(), 1..=MAX_CPI_NB as usize)
    ) {
        let bytes = serialize_cpi_section(&specs);
        let framing = scan_framing(&bytes, 1, specs.len() as u8).unwrap();

        prop_assert_eq!(framing.count as usize, specs.len());
        for (i, spec) in specs.iter().enumerate() {
            let block = &framing.blocks[i];
            prop_assert_eq!(spec.acc_count, block.acc_count);
            prop_assert_eq!(spec.inner_data_len, block.data_end - block.data_start);
        }
    }

    /// Appending junk to a valid section is always refused — the exact-consumption
    /// guard `execute.rs:253` enforces, on the new parser.
    #[test]
    fn bridge_scan_refuses_trailing_bytes(
        specs in prop::collection::vec(cpi_spec(), 1..=4),
        tail in prop::collection::vec(any::<u8>(), 1..8),
    ) {
        let mut bytes = serialize_cpi_section(&specs);
        prop_assert!(scan_framing(&bytes, 1, specs.len() as u8).is_ok());
        bytes.extend_from_slice(&tail);
        prop_assert!(scan_framing(&bytes, 1, specs.len() as u8).is_err());
    }

    /// The prefix parser never panics, whatever it is handed.
    #[test]
    fn bridge_prefix_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..128)) {
        let _ = parse_prefix(&bytes);
    }

    /// Every prefix the program can emit reads back identically, and the returned
    /// cursor lands exactly where the 34-byte prefix ends.
    #[test]
    fn bridge_prefix_roundtrips(
        perpetual in any::<bool>(),
        nonce in any::<u64>(),
        min_in_rate in any::<u64>(),
        min_out_rate in any::<u128>(),
        cpi_count in 1u8..=MAX_CPI_NB,
    ) {
        let flags = u8::from(perpetual);
        let nonce = if perpetual { 0 } else { nonce };

        let mut bytes = vec![flags];
        bytes.extend_from_slice(&nonce.to_le_bytes());
        bytes.extend_from_slice(&min_in_rate.to_le_bytes());
        bytes.extend_from_slice(&min_out_rate.to_le_bytes());
        bytes.push(cpi_count);

        let (prefix, cursor) = parse_prefix(&bytes).unwrap();
        prop_assert_eq!(cursor, bytes.len());
        prop_assert_eq!(cursor, 34);
        prop_assert_eq!(prefix.min_in_rate, min_in_rate);
        prop_assert_eq!(prefix.min_out_rate, min_out_rate);
        prop_assert_eq!(prefix.cpi_count, cpi_count);
        prop_assert_eq!(prefix.is_perpetual(), perpetual);
        prop_assert_eq!(prefix.nonce_for_salt(), if perpetual { None } else { Some(nonce) });
    }

    /// `Terms::decode` is `encode`'s exact inverse. The two sit on opposite sides
    /// of the wire — the SDK encodes, the program decodes — so a divergence would
    /// mean a refund payload that addresses the wrong vault.
    #[test]
    fn terms_roundtrip_through_encode_and_decode(
        dest_chain_id in any::<u64>(),
        recipient in prop::array::uniform32(any::<u8>()),
        dest_token in prop::array::uniform32(any::<u8>()),
    ) {
        let terms = Terms { dest_chain_id, recipient, dest_token };
        let encoded = terms.encode();
        let mut cursor = 0usize;
        prop_assert_eq!(Terms::decode(&encoded, &mut cursor).unwrap(), terms);
        prop_assert_eq!(cursor, Terms::LEN);
    }

    #[test]
    fn terms_decode_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..128)) {
        let mut cursor = 0usize;
        let _ = Terms::decode(&bytes, &mut cursor);
    }

    #[test]
    fn refund_prefix_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
        let _ = parse_refund_prefix(&bytes);
    }

    /// Every refund payload the program can emit reads back identically, and the
    /// layout is fixed at exactly `LEN` bytes.
    #[test]
    fn refund_prefix_roundtrips(
        perpetual in any::<bool>(),
        nonce in any::<u64>(),
        min_in_rate in any::<u64>(),
        min_out_rate in any::<u128>(),
        bound_mint in prop::array::uniform32(any::<u8>()),
        dest_chain_id in any::<u64>(),
        recipient in prop::array::uniform32(any::<u8>()),
        dest_token in prop::array::uniform32(any::<u8>()),
    ) {
        let flags = u8::from(perpetual);
        let nonce = if perpetual { 0 } else { nonce };
        let terms = Terms { dest_chain_id, recipient, dest_token };

        let mut bytes = vec![flags];
        bytes.extend_from_slice(&nonce.to_le_bytes());
        bytes.extend_from_slice(&min_in_rate.to_le_bytes());
        bytes.extend_from_slice(&min_out_rate.to_le_bytes());
        bytes.extend_from_slice(&bound_mint);
        bytes.extend_from_slice(&terms.encode());
        prop_assert_eq!(bytes.len(), RefundBridgePrefix::LEN);
        prop_assert_eq!(RefundBridgePrefix::LEN, 137);

        let prefix = parse_refund_prefix(&bytes).unwrap();
        prop_assert_eq!(prefix.min_in_rate, min_in_rate);
        prop_assert_eq!(prefix.min_out_rate, min_out_rate);
        prop_assert_eq!(prefix.bound_mint.as_array(), &bound_mint);
        prop_assert_eq!(prefix.terms, terms);
        prop_assert_eq!(prefix.is_perpetual(), perpetual);
        prop_assert_eq!(prefix.nonce_for_salt(), if perpetual { None } else { Some(nonce) });
    }

    /// A fixed-size payload with anything appended is a caller and a program that
    /// disagree — always refused.
    #[test]
    fn refund_prefix_refuses_trailing_bytes(tail in prop::collection::vec(any::<u8>(), 1..8)) {
        let mut bytes = vec![0u8];
        bytes.extend_from_slice(&2u64.to_le_bytes());
        bytes.extend_from_slice(&3u64.to_le_bytes());
        bytes.extend_from_slice(&4u128.to_le_bytes());
        bytes.extend_from_slice(&[0x22u8; 32]);
        bytes.extend_from_slice(&Terms { dest_chain_id: 8453, recipient: [0x66; 32], dest_token: [0x77; 32] }.encode());
        prop_assert!(parse_refund_prefix(&bytes).is_ok());
        bytes.extend_from_slice(&tail);
        prop_assert!(parse_refund_prefix(&bytes).is_err());
    }

    /// The carrier decoder never panics on arbitrary input — it is fed bytes the
    /// solver assembled, so a panic would be a denial of service on a funded
    /// bundle rather than a clean refusal.
    #[test]
    fn lifi_open_decode_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let _ = parse_order(&bytes);
    }

    /// Prefixing the real discriminator does not change that: the decoder still
    /// either parses or refuses.
    #[test]
    fn lifi_open_decode_never_panics_with_a_valid_discriminator(
        tail in prop::collection::vec(any::<u8>(), 0..512)
    ) {
        let mut bytes = vec![0xe4, 0xdc, 0x9b, 0x47, 0xc7, 0xbd, 0x3c, 0x2d];
        bytes.extend_from_slice(&tail);
        let _ = parse_order(&bytes);
    }

    /// The 192-bit output comparison agrees with plain `u128` arithmetic wherever
    /// the latter cannot overflow; the limb KATs in `ratio` cover the rest.
    #[test]
    fn output_rate_compare_matches_u128_arithmetic(
        output in 0u128..(1u128 << 64),
        input in any::<u64>(),
        rate in 0u128..(1u128 << 64),
    ) {
        let lhs = output * u128::from(RATE_SCALE);
        let rhs = u128::from(input) * rate;
        prop_assert_eq!(output_meets_rate(output, input, rate), lhs >= rhs);
    }

    /// A rate minted by floor division is exact at its reference for every
    /// deposit below the scale: the reference input passes and one unit less
    /// fails, so the mint-time rounding costs the depositor nothing.
    #[test]
    fn the_input_rate_is_exact_at_its_reference(
        deposit in 1u64..RATE_SCALE,
        reference_input in any::<u64>(),
    ) {
        let reference_input = reference_input % (deposit + 1);
        let rate = (u128::from(reference_input) * u128::from(RATE_SCALE) / u128::from(deposit)) as u64;
        prop_assert!(input_meets_rate(reference_input, deposit, rate));
        if reference_input > 0 {
            prop_assert!(!input_meets_rate(reference_input - 1, deposit, rate));
        }
    }

    /// The same exactness for the output rate, for every carrier input below the
    /// scale and every reference output whose scaled value fits `u128`.
    #[test]
    fn the_output_rate_is_exact_at_its_reference(
        input in 1u64..RATE_SCALE,
        reference_output in 1u128..(1u128 << 68),
    ) {
        let rate = reference_output * u128::from(RATE_SCALE) / u128::from(input);
        prop_assert!(output_meets_rate(reference_output, input, rate));
        prop_assert!(!output_meets_rate(reference_output - 1, input, rate));
    }
}
