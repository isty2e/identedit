use std::fmt;
use std::num::NonZeroUsize;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::checksum::Checksum;

pub fn compute_line_hash(line: &str) -> LineHash {
    LineHash::from_content(line)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineHash(Checksum);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineAnchor {
    line: NonZeroUsize,
    hash: LineHash,
}

pub(crate) fn line_number(value: &str) -> Result<NonZeroUsize, String> {
    if value.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = value.parse()
    {
        Ok(n)
    } else {
        Err("Expected a positive line number".into())
    }
}

impl LineHash {
    fn from_content(content: &str) -> Self {
        Self(Checksum::of(blake3::hash(content.as_bytes())))
    }
}

impl fmt::Display for LineHash {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl LineAnchor {
    pub fn parse(value: &str) -> Result<Self, String> {
        let (line, hash) = value.split_once(':').ok_or("Expected a LINE:HASH anchor")?;
        let line = line_number(line)?;
        let hash = Checksum::parse(hash).ok_or_else(|| {
            format!(
                "Expected exactly {} hex digits after LINE:",
                Checksum::HEX_LEN
            )
        })?;
        Ok(Self {
            line,
            hash: LineHash(hash),
        })
    }

    pub fn line(&self) -> usize {
        self.line.get()
    }

    pub fn hash(&self) -> &LineHash {
        &self.hash
    }
}

impl fmt::Display for LineAnchor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.line, self.hash)
    }
}

impl Serialize for LineAnchor {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for LineAnchor {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(de::Error::custom)
    }
}
