use std::num::NonZeroUsize;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::invalid;
use super::source::BaseToken;
use crate::error::IdenteditError;
use crate::hashline::LineAnchor;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Origin {
    pub input: usize,
    pub pointer: String,
}

impl Origin {
    pub(crate) fn new(input: usize, pointer: impl Into<String>) -> Self {
        Self {
            input,
            pointer: pointer.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct FilePosition {
    pub input: usize,
    pub index: usize,
}

impl FilePosition {
    pub(super) fn origin(self) -> Origin {
        Origin::new(self.input, format!("/files/{}", self.index))
    }

    pub(super) fn edit(self, index: usize) -> Origin {
        Origin::new(self.input, format!("/files/{}/edits/{index}", self.index))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InputId {
    pub ordinal: usize,
    pub digest: blake3::Hash,
}

#[derive(Debug)]
pub(crate) struct Input {
    pub id: InputId,
    pub(super) files: Vec<(FilePosition, FileRequest<TextEdit>)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request<F> {
    version: u32,
    files: Vec<F>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileRequest<E = Edit> {
    pub file: PathBuf,
    pub base: Base,
    pub edits: Vec<E>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum Base {
    Observed(BaseToken),
    Current,
}

impl TryFrom<String> for Base {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "current" => Ok(Self::Current),
            _ => value.parse().map(Self::Observed),
        }
    }
}

impl From<Base> for String {
    fn from(value: Base) -> Self {
        match value {
            Base::Observed(token) => token.to_string(),
            Base::Current => "current".into(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    #[serde(deserialize_with = "object_field")]
    pub target: Target,
    #[serde(deserialize_with = "object_field")]
    pub op: Operation,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Target {
    Lines([NonZeroUsize; 2]),
    Anchors([LineAnchor; 2]),
    Boundary(String),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    Replace { text: String },
    Delete {},
    InsertBefore { text: String },
    InsertAfter { text: String },
    Insert { text: String },
}

#[derive(Debug, Copy, Clone)]
pub(super) enum Edge {
    Start,
    End,
}

#[derive(Debug)]
pub(super) enum LineRange {
    Lines([NonZeroUsize; 2]),
    Anchors([LineAnchor; 2]),
}

impl LineRange {
    pub(super) fn endpoints(&self) -> [usize; 2] {
        match self {
            Self::Lines(lines) => lines.map(NonZeroUsize::get),
            Self::Anchors(anchors) => anchors.each_ref().map(LineAnchor::line),
        }
    }
}

#[derive(Debug)]
pub(super) enum TextEdit {
    Replace(LineRange, String),
    Delete(LineRange),
    InsertLines(LineRange, Edge, String),
    InsertLiteral(Edge, String),
}

impl Edit {
    fn normalize(
        self,
        base: Base,
        position: FilePosition,
        index: usize,
    ) -> Result<TextEdit, IdenteditError> {
        let problem = |suffix: &str, reason: &str| {
            let mut origin = position.edit(index);
            origin.pointer.push_str(suffix);
            invalid(reason).with_origins([origin])
        };
        let nonempty = |text: String| {
            if text.is_empty() {
                Err(problem("/op/text", "Insertion requires nonempty text"))
            } else {
                Ok(text)
            }
        };
        let lines = match self.target {
            Target::Lines(_) if matches!(base, Base::Current) => {
                return Err(problem("/target", "Numeric lines require an observed base"));
            }
            Target::Lines(lines) => LineRange::Lines(lines),
            Target::Anchors(anchors) => LineRange::Anchors(anchors),
            Target::Boundary(name) => {
                let edge = match name.as_str() {
                    "start" => Edge::Start,
                    "end" => Edge::End,
                    _ => return Err(problem("/target", "Expected file boundary start or end")),
                };
                let Operation::Insert { text } = self.op else {
                    return Err(problem(
                        "/op",
                        "File boundaries require a literal insertion",
                    ));
                };
                return Ok(TextEdit::InsertLiteral(edge, nonempty(text)?));
            }
        };
        let [first, last] = lines.endpoints();
        if first > last {
            return Err(problem(
                "/target",
                "The start line must not follow the end line",
            ));
        }
        Ok(match self.op {
            Operation::Replace { text } => TextEdit::Replace(lines, text),
            Operation::Delete {} => TextEdit::Delete(lines),
            Operation::Insert { .. } => {
                return Err(problem("/op", "Literal insertion requires a file boundary"));
            }
            Operation::InsertBefore { .. } | Operation::InsertAfter { .. } if first != last => {
                return Err(problem("/target", "Insert before or after a single line"));
            }
            Operation::InsertBefore { text } => {
                TextEdit::InsertLines(lines, Edge::Start, nonempty(text)?)
            }
            Operation::InsertAfter { text } => {
                TextEdit::InsertLines(lines, Edge::End, nonempty(text)?)
            }
        })
    }
}

impl Input {
    pub(crate) fn flags(file: FileRequest) -> Result<Self, IdenteditError> {
        let request = Request {
            version: 1,
            files: vec![file],
        };
        let bytes = serde_json::to_vec(&request).map_err(|e| invalid(e.to_string()))?;
        Self::new(0, &bytes, request.files)
    }

    pub(crate) fn decode(ordinal: usize, bytes: &[u8]) -> Result<Self, IdenteditError> {
        let request: Request<&RawValue> = object(bytes, ordinal, "")?;
        if request.version != 1 {
            return Err(
                invalid(format!("Unsupported request version {}", request.version))
                    .with_origins([Origin::new(ordinal, "/version")]),
            );
        }
        let mut files = Vec::with_capacity(request.files.len());
        for (i, raw) in request.files.into_iter().enumerate() {
            let pointer = format!("/files/{i}");
            let file: FileRequest<&RawValue> = object(raw.get().as_bytes(), ordinal, &pointer)?;
            let edits = file
                .edits
                .into_iter()
                .enumerate()
                .map(|(j, raw)| {
                    object(
                        raw.get().as_bytes(),
                        ordinal,
                        &format!("{pointer}/edits/{j}"),
                    )
                })
                .collect::<Result<_, _>>()?;
            files.push(FileRequest {
                file: file.file,
                base: file.base,
                edits,
            });
        }
        Self::new(ordinal, bytes, files)
    }

    fn new(ordinal: usize, bytes: &[u8], files: Vec<FileRequest>) -> Result<Self, IdenteditError> {
        if files.is_empty() {
            return Err(invalid("A request needs at least one file")
                .with_origins([Origin::new(ordinal, "/files")]));
        }
        let mut normalized = Vec::with_capacity(files.len());
        for (index, file) in files.into_iter().enumerate() {
            let position = FilePosition {
                input: ordinal,
                index,
            };
            let edits = file
                .edits
                .into_iter()
                .enumerate()
                .map(|(j, edit)| edit.normalize(file.base, position, j))
                .collect::<Result<_, _>>()?;
            normalized.push((
                position,
                FileRequest {
                    file: file.file,
                    base: file.base,
                    edits,
                },
            ));
        }
        Ok(Self {
            id: InputId {
                ordinal,
                digest: blake3::hash(bytes),
            },
            files: normalized,
        })
    }
}

// Serde also accepts positional arrays for structs. Require actual objects and
// decode from the original slices so duplicate keys survive until validation.
fn object<'a, T: Deserialize<'a>>(
    bytes: &'a [u8],
    ordinal: usize,
    pointer: &str,
) -> Result<T, IdenteditError> {
    decode_object(bytes).map_err(|e| {
        invalid(format!("Input {ordinal}: {e}")).with_origins([Origin::new(ordinal, pointer)])
    })
}

pub(super) fn object_field<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<T, D::Error> {
    let raw = <&RawValue>::deserialize(d)?;
    decode_object(raw.get().as_bytes()).map_err(serde::de::Error::custom)
}

pub(super) fn decode_object<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> serde_json::Result<T> {
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(serde::de::Error::custom("Expected a JSON object"));
    }
    serde_json::from_slice(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_requests_have_no_implicit_defaults() {
        let valid = r#"{"version":1,"files":[{"file":"a","base":"current","edits":[{"target":{"anchors":["1:12345678","1:12345678"]},"op":{"type":"delete"}}]}]}"#;
        Input::decode(0, valid.as_bytes()).unwrap();
        for (from, to) in [
            (r#""version":1"#, r#""version":2"#),
            (r#""version":1"#, r#""version":1,"version":1"#),
            (r#""base":"current","#, ""),
            (
                r#""base":"current""#,
                r#""base":"current","base":"current""#,
            ),
            (r#""current""#, "null"),
            (r#""current""#, r#""v1:bad""#),
            (
                r#"{"anchors":["1:12345678","1:12345678"]}"#,
                r#"{"lines":[1,1]}"#,
            ),
            (r#""type":"delete""#, r#""type":"delete","type":"delete""#),
            (r#"{"type":"delete"}"#, r#"["delete"]"#),
            (r#"{"type":"delete"}"#, r#"["replace","text"]"#),
            (r#""file":"a""#, r#""file":"a","unexpected":true"#),
            (
                r#""anchors":["1:12345678","1:12345678"]"#,
                r#""anchors":["1:12345678","1:12345678"],"anchors":["1:12345678","1:12345678"]"#,
            ),
            (r#""type":"delete""#, r#""type":"delete","text":"" "#),
            (
                r#""type":"delete""#,
                r#""type":"replace","text":"a","text":"b""#,
            ),
            (r#""type":"delete""#, r#""type":"replace","text":null"#),
        ] {
            let json = valid.replace(from, to);
            assert!(Input::decode(0, json.as_bytes()).is_err(), "{json}");
        }
        assert!(Input::decode(0, br#"{"version":1,"files":[["a","current",[]]]}"#).is_err());
    }
}
