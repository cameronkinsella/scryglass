//! Sizes in the config file, such as `"128MB"`.

use serde::{Deserialize, Serialize};

/// Byte scales for parsing and display. Decimal units are powers of 1000,
/// binary (`KiB` family) powers of 1024, per IEC 80000-13.
/// https://en.wikipedia.org/wiki/ISO/IEC_80000#Information_science_and_technology
const BYTE_UNITS: &[(&str, u64)] = &[
    ("TiB", 1 << 40),
    ("TB", 1_000_000_000_000),
    ("GiB", 1 << 30),
    ("GB", 1_000_000_000),
    ("MiB", 1 << 20),
    ("MB", 1_000_000),
    ("KiB", 1 << 10),
    ("KB", 1_000),
    ("B", 1),
];

/// An amount of bytes written as readable text (`"128MB"`). Zero is allowed,
/// and any other amount is at least one byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSize(pub u64);

impl std::fmt::Display for ByteSize {
    /// Prints in the largest unit that divides it exactly, so a saved value
    /// reads back unchanged.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(bytes) = *self;
        let (unit, scale) = BYTE_UNITS
            .iter()
            .find(|(_, scale)| bytes > 0 && bytes % scale == 0)
            .unwrap_or(&("B", 1));
        write!(f, "{}{unit}", bytes / scale)
    }
}

impl std::str::FromStr for ByteSize {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        let unit_start = text
            .find(|c: char| c.is_ascii_alphabetic())
            .ok_or_else(|| format!("missing unit (B, KB, MB, GB or TB): {text:?}"))?;
        let (number, unit) = text.split_at(unit_start);
        let (_, scale) = BYTE_UNITS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(unit))
            .ok_or_else(|| format!("unknown unit {unit:?}"))?;
        let value: f64 = number
            .trim()
            .parse()
            .ok()
            .filter(|value| *value >= 0.0)
            .ok_or_else(|| format!("invalid size: {text:?}"))?;
        let bytes = value * *scale as f64;
        Ok(Self(if bytes > 0.0 {
            bytes.round().max(1.0) as u64
        } else {
            0
        }))
    }
}

impl Serialize for ByteSize {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ByteSize {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_sizes_read_back_what_they_print() {
        for (text, bytes) in [
            ("0MB", 0),
            ("0.4B", 1),
            ("1b", 1),
            ("1.5 kb", 1_500),
            ("128MB", 128_000_000),
            ("64MiB", 64 << 20),
        ] {
            let size: ByteSize = text.parse().unwrap();
            assert_eq!(size, ByteSize(bytes), "{text}");
            assert_eq!(size.to_string().parse(), Ok(size), "{text}");
        }
        for bad in ["", "MB", "1500", "-1MB", "nanMB", "infB", "12 parsecs"] {
            assert!(bad.parse::<ByteSize>().is_err(), "{bad}");
        }
    }
}
