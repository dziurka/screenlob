// SPDX-License-Identifier: GPL-3.0-only

/// Seconds from the start of NTP's time to that of Unix.
pub const SINCE_1900: u64 = 2_208_988_800;

/// Time as NTP writes it: seconds and their fraction, 32 bits each.
pub fn timestamp(ns: u64) -> u64 {
    let fraction = ((ns % 1_000_000_000) << 32) / 1_000_000_000;
    (ns / 1_000_000_000 + SINCE_1900) << 32 | fraction
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_fraction() {
        assert_eq!(timestamp(1_500_000_000), (2_208_988_801 << 32) | 1 << 31);
    }
}
