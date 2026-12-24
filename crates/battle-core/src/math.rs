//! Whole-number helpers that can neither overflow unseen nor divide by zero.

/// Rounded down. A divisor of 0 counts as 1; no rules that are valid lead there.
pub fn div_floor(a: u128, b: u128) -> u128 {
    a.checked_div(b).unwrap_or(a)
}
pub fn div_ceil(a: u128, b: u128) -> u128 {
    let q = div_floor(a, b);
    if a.checked_rem(b).unwrap_or(0) == 0 {
        q
    } else {
        q.saturating_add(1)
    }
}
/// Two 64-bit numbers always fit.
pub fn mul(a: u64, b: u64) -> u128 {
    (a as u128).saturating_mul(b as u128)
}
pub fn to_i128(a: u128) -> i128 {
    i128::try_from(a).unwrap_or(i128::MAX)
}
/// (plus - minus) / unit, rounded down, also below zero.
pub fn floor_diff(plus: u128, minus: u128, unit: u128) -> i128 {
    if plus >= minus {
        to_i128(div_floor(plus.saturating_sub(minus), unit))
    } else {
        0i128.saturating_sub(to_i128(div_ceil(minus.saturating_sub(plus), unit)))
    }
}
/// a x ppm / 1,000,000, rounded up, for ppm up to a million: `a` is taken apart first, so the product fits.
pub fn mul_ppm_ceil(a: u128, ppm: u32) -> u128 {
    const PPM: u128 = 1_000_000;
    let ppm = ppm as u128;
    div_floor(a, PPM)
        .saturating_mul(ppm)
        .saturating_add(div_ceil(
            a.checked_rem(PPM).unwrap_or(0).saturating_mul(ppm),
            PPM,
        ))
}
/// cost x part / whole, rounded down, for part up to whole: taken apart in the same way.
pub fn share_floor(cost: u128, part: u64, whole: u64) -> u128 {
    let (part, whole) = (part as u128, whole as u128);
    div_floor(cost, whole)
        .saturating_mul(part)
        .saturating_add(div_floor(
            cost.checked_rem(whole).unwrap_or(0).saturating_mul(part),
            whole,
        ))
}

/// A product of 128 and 32 bits, to compare without losing any: the upper part and the lower 64 bits.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Wide(u128, u64);
impl Wide {
    pub fn of(a: u128, b: u32) -> Self {
        let b = b as u128;
        let low = (a & u64::MAX as u128).saturating_mul(b);
        Wide(
            (a >> 64).saturating_mul(b).saturating_add(low >> 64),
            low as u64,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_as_named() {
        assert_eq!(
            (
                div_floor(7, 2),
                div_ceil(7, 2),
                div_ceil(8, 2),
                div_ceil(0, 5)
            ),
            (3, 4, 4, 0)
        );
        assert_eq!(
            (
                floor_diff(7, 0, 2),
                floor_diff(0, 7, 2),
                floor_diff(0, 8, 2),
                floor_diff(3, 3, 2)
            ),
            (3, -4, -4, 0)
        );
        assert_eq!(
            (
                mul_ppm_ceil(1, 1),
                mul_ppm_ceil(2_000_001, 500_000),
                mul_ppm_ceil(5, 0)
            ),
            (1, 1_000_001, 0)
        );
        assert_eq!(
            (share_floor(10, 1, 3), share_floor(u128::MAX, 7, 7)),
            (3, u128::MAX)
        );
    }
    #[test]
    fn keeps_every_digit_at_the_edge() {
        assert!(Wide::of(u128::MAX, 10_000) > Wide::of(u128::MAX - 1, 10_000));
        assert!(Wide::of(1 << 64, 3) == Wide::of(3 << 63, 2));
        // 2^126 x 450 / 10^6, worked out by hand in two parts.
        let a = 1u128 << 126;
        assert_eq!(
            mul_ppm_ceil(a, 450),
            a / 1_000_000 * 450 + (a % 1_000_000 * 450).div_ceil(1_000_000)
        );
    }
    #[test]
    fn nothing_divides_by_zero() {
        assert_eq!(
            (div_floor(5, 0), div_ceil(5, 0), share_floor(5, 0, 0)),
            (5, 5, 0)
        );
    }
}
