//! Fixed-point rates for the v2 floors, and the exact comparisons that apply them.
//!
//! A v2 intent commits to two fixed-point rates (see `commitment`):
//! `min_in_rate`, the share of the vault balance the carrier must take, and
//! `min_out_rate`, the destination output it must promise per raw unit it takes.
//! Both are fixed-point over [`RATE_SCALE`] (`1e18`): the stored integer is
//! `rate · 1e18`, minted by floor division from the quote-time amounts, so a
//! committed floor is never tighter than the quote it came from.
//!
//! Nothing here divides. Each rule is the inequality `a / b ≥ rate / S`
//! multiplied through by `b · S`, so the program compares integer products and
//! the only rounding anywhere is the mint-time floor. That rounding costs at
//! most `b / S` raw units at execution — zero for every `b < 1e18`, which is
//! every realistic Solana amount (nine-decimal mints).
//!
//! `input · S` and `deposit · min_in_rate` are `u64 × u64` and fit `u128`. The
//! output rule multiplies a `u128` by a `u64` on each side, which can exceed
//! 128 bits for pairs with many destination decimals, so those products are
//! formed as 192-bit values and compared limb-wise instead of being refused.

/// The fixed-point scale of both committed rates: one rate unit is `1e-18`.
pub const RATE_SCALE: u64 = 1_000_000_000_000_000_000;

/// `a · b` as a 192-bit value: `(hi, lo)` with `lo` the low 128 bits.
pub fn mul_u128_u64(a: u128, b: u64) -> (u64, u128) {
    let b = u128::from(b);
    let a_lo = a & u128::from(u64::MAX);
    let a_hi = a >> 64;
    // Both partial products are `u64 × u64`, so neither can overflow `u128`; the
    // high one contributes from bit 64 and may carry into the third limb.
    let lo = a_lo * b;
    let mid = a_hi * b;
    let (lo_sum, carry) = lo.overflowing_add(mid << 64);
    let hi = (mid >> 64) + u128::from(carry);
    debug_assert_eq!(hi >> 64, 0, "a 192-bit product cannot exceed 2^192");
    (hi as u64, lo_sum)
}

/// `lhs ≥ rhs` for two 192-bit values from [`mul_u128_u64`].
pub fn ge_u192(lhs: (u64, u128), rhs: (u64, u128)) -> bool {
    lhs.0 > rhs.0 || (lhs.0 == rhs.0 && lhs.1 >= rhs.1)
}

/// The input rule, `input / deposit ≥ min_in_rate / S`, compared as
/// `input · S ≥ deposit · min_in_rate`. Both products are `u64 × u64`.
pub fn input_meets_rate(input: u64, deposit: u64, min_in_rate: u64) -> bool {
    u128::from(input) * u128::from(RATE_SCALE) >= u128::from(deposit) * u128::from(min_in_rate)
}

/// The output rule, `output / input ≥ min_out_rate / S`, compared as
/// `output · S ≥ input · min_out_rate` in 192 bits.
pub fn output_meets_rate(output: u128, input: u64, min_out_rate: u128) -> bool {
    ge_u192(
        mul_u128_u64(output, RATE_SCALE),
        mul_u128_u64(min_out_rate, input),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The captured route's reference amounts and the rates they mint to.
    const REFERENCE_DEPOSIT: u64 = 20_000_000;
    const REFERENCE_INPUT: u64 = 19_950_000;
    const REFERENCE_OUTPUT: u128 = 19_932_910;
    const MIN_IN_RATE: u64 = 997_500_000_000_000_000;
    const MIN_OUT_RATE: u128 = 999_143_358_395_989_974;

    #[test]
    fn the_reference_rates_are_the_floor_divisions() {
        let scale = u128::from(RATE_SCALE);
        assert_eq!(
            u128::from(REFERENCE_INPUT) * scale / u128::from(REFERENCE_DEPOSIT),
            u128::from(MIN_IN_RATE)
        );
        assert_eq!(
            REFERENCE_OUTPUT * scale / u128::from(REFERENCE_INPUT),
            MIN_OUT_RATE
        );
    }

    /// Limb-exact products, generated independently with arbitrary-precision
    /// integers. The last two exceed `u128` on at least one side.
    #[test]
    fn known_answer_192_bit_products() {
        assert_eq!(
            mul_u128_u64(REFERENCE_OUTPUT, RATE_SCALE),
            (0x0, 0x10_7cf5_375f_4c9e_76f8_0000)
        );
        assert_eq!(
            mul_u128_u64(MIN_OUT_RATE, REFERENCE_INPUT),
            (0x0, 0x10_7cf5_375f_4c9e_75da_a920)
        );
        assert_eq!(
            mul_u128_u64(u128::MAX, RATE_SCALE),
            (
                0x0de0_b6b3_a763_ffff,
                0xffff_ffff_ffff_ffff_f21f_494c_589c_0000
            )
        );
        assert_eq!(
            mul_u128_u64(u128::MAX, u64::MAX),
            (
                0xffff_ffff_ffff_fffe,
                0xffff_ffff_ffff_ffff_0000_0000_0000_0001
            )
        );
        assert_eq!(
            mul_u128_u64(10u128.pow(33), 10u64.pow(15)),
            (0xaf29_8d05, 0x0e43_95d6_9670_b12b_7f41_0000_0000_0000)
        );
        assert_eq!(mul_u128_u64(0, u64::MAX), (0, 0));
        assert_eq!(mul_u128_u64(u128::MAX, 0), (0, 0));
    }

    #[test]
    fn the_192_bit_compare_orders_by_high_limb_first() {
        assert!(ge_u192((1, 0), (0, u128::MAX)));
        assert!(!ge_u192((0, u128::MAX), (1, 0)));
        assert!(ge_u192((3, 7), (3, 7)));
        assert!(ge_u192((3, 8), (3, 7)));
        assert!(!ge_u192((3, 6), (3, 7)));
    }

    /// At the reference deposit the rules are exactly the quote-time amounts:
    /// one unit short on either leg is refused, the reference itself passes.
    #[test]
    fn exact_at_the_reference_deposit() {
        assert!(input_meets_rate(
            REFERENCE_INPUT,
            REFERENCE_DEPOSIT,
            MIN_IN_RATE
        ));
        assert!(!input_meets_rate(
            REFERENCE_INPUT - 1,
            REFERENCE_DEPOSIT,
            MIN_IN_RATE
        ));
        assert!(output_meets_rate(
            REFERENCE_OUTPUT,
            REFERENCE_INPUT,
            MIN_OUT_RATE
        ));
        assert!(!output_meets_rate(
            REFERENCE_OUTPUT - 1,
            REFERENCE_INPUT,
            MIN_OUT_RATE
        ));
    }

    /// A deposit a quarter larger: the input floor scales to `ceil(D · 0.9975)`,
    /// the output floor to `ceil(X · rate)`, and the reference-level amounts do
    /// not pass.
    #[test]
    fn floors_scale_with_the_deposit() {
        const D: u64 = 25_000_000;
        const X: u64 = 24_937_500;
        assert!(input_meets_rate(X, D, MIN_IN_RATE));
        assert!(!input_meets_rate(X - 1, D, MIN_IN_RATE));
        assert!(!input_meets_rate(REFERENCE_INPUT, D, MIN_IN_RATE));
        assert!(output_meets_rate(24_916_138, X, MIN_OUT_RATE));
        assert!(!output_meets_rate(24_916_137, X, MIN_OUT_RATE));
        assert!(!output_meets_rate(REFERENCE_OUTPUT, X, MIN_OUT_RATE));
    }

    #[test]
    fn a_zero_rate_is_no_floor() {
        assert!(input_meets_rate(1, u64::MAX, 0));
        assert!(output_meets_rate(0, u64::MAX, 0));
    }

    /// The output compare past `u128`: equality on both limbs passes, and a
    /// right-hand side above `u128` is ordered correctly rather than wrapped.
    #[test]
    fn output_compare_is_exact_beyond_u128() {
        assert!(output_meets_rate(
            10u128.pow(30),
            10u64.pow(15),
            10u128.pow(33)
        ));
        assert!(!output_meets_rate(
            10u128.pow(30) - 1,
            10u64.pow(15),
            10u128.pow(33)
        ));
        assert!(output_meets_rate(u128::MAX, 1, 1));
        assert!(!output_meets_rate(1, u64::MAX, u128::MAX));
    }
}

/// Formal-verification harnesses — run with `cargo kani`.
///
/// `ge_u192` and the input rule are proved for every input. The 192-bit product
/// itself is not: a bit-level proof that `mul_u128_u64` is exact does not close
/// within the solver's budget, so it rests on `known_answer_192_bit_products`,
/// `output_compare_is_exact_beyond_u128` and the
/// `output_rate_compare_matches_u128_arithmetic` proptest.
#[cfg(kani)]
mod verification {
    use super::*;

    /// `lhs ≥ rhs` over three 64-bit limbs, most significant first.
    fn limbs_ge(lhs: [u64; 3], rhs: [u64; 3]) -> bool {
        if lhs[2] != rhs[2] {
            return lhs[2] > rhs[2];
        }
        if lhs[1] != rhs[1] {
            return lhs[1] > rhs[1];
        }
        lhs[0] >= rhs[0]
    }

    /// `ge_u192` orders two 192-bit values as numbers.
    #[kani::proof]
    fn ge_u192_orders_192_bit_values() {
        let lhs: (u64, u128) = (kani::any(), kani::any());
        let rhs: (u64, u128) = (kani::any(), kani::any());
        let as_limbs = |v: (u64, u128)| [v.1 as u64, (v.1 >> 64) as u64, v.0];
        assert_eq!(ge_u192(lhs, rhs), limbs_ge(as_limbs(lhs), as_limbs(rhs)));
    }

    /// The input rule's two `u64 × u64` products never overflow `u128`.
    #[kani::proof]
    fn input_meets_rate_never_overflows() {
        let _ = input_meets_rate(kani::any(), kani::any(), kani::any());
    }
}
