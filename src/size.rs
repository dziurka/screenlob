// SPDX-License-Identifier: GPL-3.0-only

//! Picture sizes, as width and height.

pub fn parse(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
    let parse = |s: &str| {
        s.parse::<u32>()
            .ok()
            // The encoders need even sizes.
            .filter(|n| (64..=8192).contains(n) && n % 2 == 0)
            .ok_or("sizes must be even numbers from 64 to 8192")
    };
    Ok((parse(w)?, parse(h)?))
}

/// Shrinks `size` to fit in `max`, keeping its shape.
pub fn fit(size: (u32, u32), max: Option<(u32, u32)>) -> (u32, u32) {
    let Some(max) = max else { return size };
    if size.0 <= max.0 && size.1 <= max.1 {
        return size;
    }
    let scale = (f64::from(max.0) / f64::from(size.0)).min(f64::from(max.1) / f64::from(size.1));
    let even = |n: u32| (f64::from(n) * scale) as u32 & !1;
    (even(size.0), even(size.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_to_what_the_device_takes() {
        assert_eq!(fit((3840, 2160), Some((1920, 1080))), (1920, 1080));
        assert_eq!(fit((2560, 1600), Some((1920, 1080))), (1728, 1080));
        assert_eq!(fit((1280, 720), Some((1920, 1080))), (1280, 720));
        assert_eq!(fit((1280, 720), None), (1280, 720));
    }

    #[test]
    fn bad_ones_are_rejected() {
        assert_eq!(parse("1920x1080"), Ok((1920, 1080)));
        for bad in ["1920", "1921x1080", "0x0", "ax2"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
