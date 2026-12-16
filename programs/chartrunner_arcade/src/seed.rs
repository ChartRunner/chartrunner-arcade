//! The Daily Run / Daily Race seed per UTC day, drawn by MagicBlock VRF instead of a formula of the date.
//!
//! Before: `seed = imul(dayIndex + 1, 2654435761)` (chartrunner-v2 lib/runs/daily.ts), so anyone could compute the
//! seed of every future day. Now the app server asks VRF for the day's seed once the day has begun (at most
//! `SEED_LEAD_SECONDS` early) and the app reads it from the `DaySeed` PDA `["day_seed", YYYYMMDD u32 le]`.

pub const DAY_SEED: &[u8] = b"day_seed";
/// How long before 00:00 UTC the server may ask (so the seed is in when the day starts, but not known a day ahead).
pub const SEED_LEAD_SECONDS: i64 = 10 * 60;

/// Unix seconds of 00:00 UTC of a YYYYMMDD day (days-from-civil, proleptic Gregorian). The day must be valid.
pub fn day_start(day: u32) -> i64 {
    let (y, m, d) = ((day / 10_000) as i64, ((day / 100) % 100) as i64, (day % 100) as i64);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) * 86_400
}

/// The u32 the app's simulation takes as its seed: the first four bytes of the VRF output, little endian.
pub fn sim_seed(randomness: &[u8; 32]) -> u32 {
    u32::from_le_bytes([randomness[0], randomness[1], randomness[2], randomness[3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_start_matches_unix_dates() {
        assert_eq!(day_start(19700101), 0);
        assert_eq!(day_start(20000301), 951_868_800);
        assert_eq!(day_start(20261216), 1_797_379_200);
        assert_eq!(day_start(20280229), 1_835_395_200);
    }

    #[test]
    fn sim_seed_is_le_prefix() {
        let mut r = [0u8; 32];
        r[..4].copy_from_slice(&[1, 2, 3, 4]);
        assert_eq!(sim_seed(&r), 0x0403_0201);
    }
}
