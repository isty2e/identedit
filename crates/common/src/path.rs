use std::ffi::{OsStr, OsString};
use std::fmt;
use std::ops::Deref;
use std::path::Path;

use serde::de::{self, value::MapAccessDeserializer};
use serde::{Deserialize, Serialize};

/// A path spelled exactly as supplied, owned at input or borrowed for a report.
/// Compare owned spellings as OS strings: Path equality skips components such as ".".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathValue<P = OsString>(pub P);

impl AsRef<Path> for PathValue {
    fn as_ref(&self) -> &Path {
        Path::new(&self.0)
    }
}

impl Deref for PathValue {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.as_ref()
    }
}

impl<P: AsRef<Path>> Serialize for PathValue<P> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let path = self.0.as_ref();
        match path.to_str() {
            Some(text) => serializer.serialize_str(text),
            None => path.as_os_str().serialize(serializer),
        }
    }
}

impl<P: AsRef<Path>> fmt::Display for PathValue<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&serde_json::to_string(self).map_err(|_| fmt::Error)?)
    }
}

/// Saved bindings also use this check for paths that must always carry an OS tag.
pub fn validate_spelling(path: &OsStr) -> Result<(), &'static str> {
    if path.is_empty() {
        return Err("Expected a nonempty file path");
    }
    #[cfg(windows)]
    let has_nul = std::os::windows::ffi::OsStrExt::encode_wide(path).any(|unit| unit == 0);
    #[cfg(not(windows))]
    let has_nul = path.as_encoded_bytes().contains(&0);
    if has_nul {
        return Err("File path contains NUL");
    }
    Ok(())
}

struct PathSpelling;

const NATIVE_PATH_EXAMPLE: &str = if cfg!(windows) {
    r#"{"Windows":[97]}"#
} else {
    r#"{"Unix":[97]}"#
};

impl<'de> de::Visitor<'de> for PathSpelling {
    type Value = OsString;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a file path string or an object like {NATIVE_PATH_EXAMPLE}"
        )
    }

    fn visit_str<E>(self, text: &str) -> Result<OsString, E> {
        Ok(text.into())
    }

    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<OsString, A::Error> {
        let path = OsString::deserialize(MapAccessDeserializer::new(&mut map)).map_err(|e| {
            de::Error::custom(format_args!(
                "native file path (example: {NATIVE_PATH_EXAMPLE}): {e}"
            ))
        })?;
        if map.next_key::<de::IgnoredAny>()?.is_some() {
            return Err(de::Error::custom(
                "Expected exactly one OS tag in a file path",
            ));
        }
        Ok(path)
    }
}

impl<'de> Deserialize<'de> for PathValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let path = d.deserialize_any(PathSpelling)?;
        validate_spelling(&path).map_err(de::Error::custom)?;
        Ok(Self(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(spelling: &OsStr, input: &str, expected: &str) {
        let value: PathValue = serde_json::from_str(input).unwrap();
        assert_eq!(value.as_os_str(), spelling);
        assert_eq!(value.to_string(), expected);
        assert_eq!(
            serde_json::to_string(&PathValue(spelling)).unwrap(),
            expected
        );
    }

    #[test]
    fn unicode_paths_preserve_components_and_escape_controls_once() {
        let name = r#""./a//./b\n\"c""#;
        round_trip(OsStr::new("./a//./b\n\"c"), name, name);
        assert_ne!(
            PathValue(OsString::from("./a")),
            PathValue(OsString::from("a"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn bytes_are_not_lossy_text() {
        use std::os::unix::ffi::OsStrExt;
        round_trip(OsStr::new("./a"), r#"{"Unix":[46,47,97]}"#, r#""./a""#);
        for (bytes, json) in [
            (&b"\xfe"[..], r#"{"Unix":[254]}"#),
            (&b"\xff"[..], r#"{"Unix":[255]}"#),
            ("�".as_bytes(), r#""�""#),
        ] {
            round_trip(OsStr::from_bytes(bytes), json, json);
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_uses_wide_units_including_lone_surrogates() {
        use std::os::windows::ffi::OsStringExt;
        round_trip(OsStr::new("Ā"), r#"{"Windows":[256]}"#, r#""Ā""#);
        let json = r#"{"Windows":[55296,97,56320]}"#;
        round_trip(&OsString::from_wide(&[0xd800, 97, 0xdc00]), json, json);
    }

    #[test]
    fn only_one_native_tag_and_valid_units_are_accepted() {
        #[cfg(unix)]
        let (tag, foreign, overflow) = ("Unix", "Windows", 256);
        #[cfg(windows)]
        let (tag, foreign, overflow) = ("Windows", "Unix", 65536);
        let invalid = [
            r#""""#,
            r#""a\u0000b""#,
            r#""\ud800""#,
            "{}",
            "[97]",
            r#"{"TAG":[]}"#,
            r#"{"TAG":[97,0]}"#,
            r#"{"TAG":[-1]}"#,
            r#"{"TAG":[1.5]}"#,
            r#"{"TAG":"a"}"#,
            r#"{"TAG":[97],"extra":1}"#,
            r#"{"TAG":[97],"TAG":[98]}"#,
        ];
        for case in invalid {
            let json = case.replace("TAG", tag);
            assert!(serde_json::from_str::<PathValue>(&json).is_err(), "{json}");
        }

        // Decode values without source coordinates so different columns cannot mask a generic error.
        let [shape, platform, range] = [
            serde_json::Value::Null,
            serde_json::json!({foreign: [97]}),
            serde_json::json!({tag: [overflow]}),
        ]
        .map(|value| {
            serde_json::from_value::<PathValue>(value)
                .unwrap_err()
                .to_string()
        });
        assert_ne!(shape, platform);
        assert_ne!(shape, range);
        assert_ne!(platform, range);
    }
}
