use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Checksum(u32);

impl Checksum {
    pub(crate) const HEX_LEN: usize = 8;

    pub(crate) fn of(hash: blake3::Hash) -> Self {
        let [a, b, c, d, ..] = *hash.as_bytes();
        Self(u32::from_be_bytes([a, b, c, d]))
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        if value.len() != Self::HEX_LEN || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(value, 16).ok().map(Self)
    }
}

impl fmt::Display for Checksum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:0width$x}", self.0, width = Self::HEX_LEN)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpectedHash {
    Compact(Checksum),
    Full(blake3::Hash),
}

impl ExpectedHash {
    pub(crate) fn parse_compact(hex: &str) -> Option<Self> {
        Checksum::parse(hex).map(Self::Compact)
    }

    pub(crate) fn parse_full(hex: &str) -> Option<Self> {
        blake3::Hash::from_hex(hex).ok().map(Self::Full)
    }

    pub(crate) fn matches(self, actual: blake3::Hash) -> bool {
        match self {
            Self::Compact(expected) => expected == Checksum::of(actual),
            Self::Full(expected) => expected == actual,
        }
    }

    pub(crate) fn compact(self) -> Checksum {
        match self {
            Self::Compact(checksum) => checksum,
            Self::Full(hash) => Checksum::of(hash),
        }
    }
}
