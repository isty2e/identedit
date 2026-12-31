use std::num::NonZeroUsize;

use identedit_common::path::PathValue;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::invalid;
use super::nodes::{Address, ConfigPath, ReferenceInput};
use super::source::BaseToken;
use crate::anchor::LineAnchor;
use crate::error::IdenteditError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Origin {
    pub input: usize,
    pub pointer: String,
    #[serde(flatten)]
    target: Option<FileOrigin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct FileOrigin {
    file: PathValue,
    scope: FileScope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FileScope {
    Entry,
    Source,
}

impl Origin {
    pub(crate) fn target(&self) -> Option<(&PathValue, FileScope)> {
        self.target
            .as_ref()
            .map(|target| (&target.file, target.scope))
    }

    pub(crate) fn new(input: usize, pointer: impl Into<String>) -> Self {
        Self {
            input,
            pointer: pointer.into(),
            target: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FilePosition {
    pub input: usize,
    pub index: usize,
}

impl FilePosition {
    pub(super) fn origin(self, file: &PathValue, scope: FileScope) -> Origin {
        Origin {
            input: self.input,
            pointer: format!("/files/{}", self.index),
            target: Some(FileOrigin {
                file: file.clone(),
                scope,
            }),
        }
    }

    pub(super) fn edit(self, index: usize) -> EditPosition {
        EditPosition { file: self, index }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EditPosition {
    pub file: FilePosition,
    index: usize,
}

impl EditPosition {
    fn problem(self, path: &str, reason: &str) -> IdenteditError {
        invalid(reason).with_origins([self.at(path)])
    }

    pub(super) fn at(self, path: &str) -> Origin {
        let mut origin = self.origin();
        origin.pointer.push_str(path);
        origin
    }

    pub(super) fn origin(self) -> Origin {
        Origin::new(
            self.file.input,
            format!("/files/{}/edits/{}", self.file.index, self.index),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InputSummary {
    pub ordinal: usize,
    pub digest: blake3::Hash,
    pub edit_counts: Vec<usize>,
}

type Entry = (FilePosition, FileRequest<(EditPosition, TextEdit)>);

#[derive(Debug)]
pub(crate) struct Input {
    pub summary: InputSummary,
    pub(super) files: Vec<Entry>,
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
    pub file: PathValue,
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
    Reference(ReferenceInput),
    Selector(#[serde(deserialize_with = "object_field")] Selector),
    ConfigPath(#[serde(deserialize_with = "config_path_field")] ConfigPath),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selector {
    pub kind: String,
    #[serde(with = "pattern")]
    pub name: glob::Pattern,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    Replace {
        text: String,
    },
    Delete {},
    Append {
        text: String,
    },
    ReplaceOrCreate {
        text: String,
    },
    InsertBefore {
        text: String,
    },
    InsertAfter {
        text: String,
    },
    Insert {
        text: String,
    },
    Move {
        #[serde(deserialize_with = "destination_index")]
        destination: usize,
        gap: Gap,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        prefix: Option<String>,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        suffix: Option<String>,
    },
    ScopedRegex {
        #[serde(with = "pattern")]
        pattern: regex::Regex,
        replacement: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Gap {
    Before(Target),
    After(Target),
    Boundary(String),
}

// Keep the compiled argument for binding and the exact spelling for flag request digests.
mod pattern {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::fmt::Display;
    use std::str::FromStr;

    pub(super) fn serialize<T: Display, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub(super) fn deserialize<'de, T: FromStr, D: Deserializer<'de>>(d: D) -> Result<T, D::Error>
    where
        T::Err: Display,
    {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

const DESTINATION_INDEX: &str = "a zero-based index into this request's files array";

fn destination_index<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    usize::deserialize(d).map_err(|_| {
        serde::de::Error::custom(format_args!("Move destination must be {DESTINATION_INDEX}"))
    })
}

// Only omission means None. An explicit null must fail like any other wrong type.
pub(super) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Debug, Copy, Clone)]
pub(super) enum Edge {
    Start,
    End,
}

impl Edge {
    pub(super) fn offset(self, start: usize, end: usize) -> usize {
        match self {
            Self::Start => start,
            Self::End => end,
        }
    }
}

#[derive(Debug)]
pub(super) enum LineRange {
    Lines([NonZeroUsize; 2]),
    Anchors([LineAnchor; 2]),
}

impl LineRange {
    fn is_single(&self) -> bool {
        let [first, last] = self.endpoints();
        first == last
    }

    pub(super) fn endpoints(&self) -> [usize; 2] {
        match self {
            Self::Lines(lines) => lines.map(NonZeroUsize::get),
            Self::Anchors(anchors) => anchors.each_ref().map(LineAnchor::line),
        }
    }
}

#[derive(Debug)]
pub(super) enum TextEdit {
    Line(LineEdit),
    Node(Address, NodeOp),
    Literal(LineGap, Content),
}

#[derive(Debug)]
pub(super) enum LineGap {
    At(LineRange, Edge),
    Boundary(Edge),
}

#[derive(Debug)]
pub(super) enum Content {
    Edit(String),
    Cut,
    Paste { prefix: String, suffix: String },
}

#[derive(Debug)]
pub(super) enum NodeOp {
    Replace(String),
    Delete,
    Append(String),
    ReplaceOrCreate(String),
    Cut,
    Insert(Edge, Content),
    ScopedRegex(regex::Regex, String),
}

#[derive(Debug)]
pub(super) enum LineEdit {
    Replace(LineRange, String),
    Delete(LineRange),
    Cut(LineRange),
    Insert(LineGap, String),
    Paste(LineGap),
}

fn gap_path(side: Option<Edge>) -> &'static str {
    match side {
        Some(Edge::Start) => "/op/gap/before",
        Some(Edge::End) => "/op/gap/after",
        None => "/op/gap/boundary",
    }
}

impl NodeOp {
    pub(super) fn address_path(&self) -> &'static str {
        match self {
            Self::Insert(edge, Content::Paste { .. }) => gap_path(Some(*edge)),
            _ => "/target",
        }
    }
}

impl TextEdit {
    pub(super) fn address_path(&self) -> &'static str {
        match self {
            Self::Line(LineEdit::Paste(gap)) | Self::Literal(gap, Content::Paste { .. }) => {
                gap_path(match gap {
                    LineGap::At(_, edge) => Some(*edge),
                    LineGap::Boundary(_) => None,
                })
            }
            Self::Node(_, op) => op.address_path(),
            _ => "/target",
        }
    }
}

enum Insertion {
    Direct(String),
    Lines,
    Code { prefix: String, suffix: String },
}

enum Site {
    Line(LineRange),
    Node(Address),
    Boundary(Edge),
}

impl Target {
    fn normalize(
        self,
        entry: &Entry,
        position: EditPosition,
        path: &str,
    ) -> Result<Site, IdenteditError> {
        let (file, request) = entry;
        let base = request.base;
        let problem = |reason: &str| position.problem(path, reason);
        let lines = match self {
            Self::Lines(_) if matches!(base, Base::Current) => {
                return Err(problem(&format!(
                    "Numeric lines require an observed base. Read the file, confirm the lines and set /files/{}/base from that read, or use fresh anchors from read --show-anchors",
                    file.index
                )));
            }
            Self::Lines(lines) => LineRange::Lines(lines),
            Self::Anchors(anchors) => LineRange::Anchors(anchors),
            Self::Boundary(name) => {
                return match name.as_str() {
                    "start" => Ok(Site::Boundary(Edge::Start)),
                    "end" => Ok(Site::Boundary(Edge::End)),
                    _ => Err(problem("Expected file boundary start or end")),
                };
            }
            Self::Reference(_) if matches!(base, Base::Current) => {
                return Err(problem(&format!(
                    "A node reference requires its observed base. Set /files/{}/base to the base shown with the reference in read --json or an ambiguity error",
                    file.index
                )));
            }
            Self::Reference(reference) => return Ok(Site::Node(Address::Reference(reference))),
            Self::ConfigPath(path) => return Ok(Site::Node(Address::ConfigPath(path))),
            Self::Selector(Selector { kind, name }) => {
                if kind.trim().is_empty() {
                    return Err(position
                        .problem(&format!("{path}/selector/kind"), "Expected a nonempty kind"));
                }
                return Ok(Site::Node(Address::Selector { kind, name }));
            }
        };
        let [first, last] = lines.endpoints();
        if first > last {
            return Err(problem("The start line must not follow the end line"));
        }
        Ok(Site::Line(lines))
    }
}

impl Site {
    fn insert(
        self,
        side: Option<Edge>,
        insertion: Insertion,
        position: EditPosition,
        path: &str,
    ) -> Result<TextEdit, IdenteditError> {
        let literal = |text: String| {
            if text.is_empty() {
                Err(position.problem("/op/text", "Literal insertion requires nonempty text; supply at least one byte (spaces count)"))
            } else {
                Ok(Content::Edit(text))
            }
        };
        let gap = match (self, side) {
            (Self::Boundary(edge), None) => LineGap::Boundary(edge),
            (Self::Line(lines), Some(edge)) if lines.is_single() => LineGap::At(lines, edge),
            (Self::Node(address), Some(edge)) => {
                let content = match insertion {
                    Insertion::Lines => {
                        return Err(
                            position.problem(path, "Lines require a line gap or file boundary")
                        );
                    }
                    Insertion::Direct(text) => literal(text)?,
                    Insertion::Code { prefix, suffix } => Content::Paste { prefix, suffix },
                };
                return Ok(TextEdit::Node(address, NodeOp::Insert(edge, content)));
            }
            _ => {
                return Err(position.problem(
                    path,
                    "Choose a file boundary or one side of a single line or code node",
                ));
            }
        };
        Ok(match insertion {
            Insertion::Lines => TextEdit::Line(LineEdit::Paste(gap)),
            Insertion::Direct(text) if matches!(gap, LineGap::At(..)) => {
                TextEdit::Line(LineEdit::Insert(gap, text))
            }
            Insertion::Direct(text) => TextEdit::Literal(gap, literal(text)?),
            Insertion::Code { prefix, suffix } => {
                TextEdit::Literal(gap, Content::Paste { prefix, suffix })
            }
        })
    }
}

impl Gap {
    fn paste(
        self,
        entry: &Entry,
        position: EditPosition,
        insertion: Insertion,
    ) -> Result<TextEdit, IdenteditError> {
        let (target, side) = match self {
            Self::Boundary(name) => (Target::Boundary(name), None),
            Self::Before(target) => (target, Some(Edge::Start)),
            Self::After(target) => (target, Some(Edge::End)),
        };
        let path = gap_path(side);
        target
            .normalize(entry, position, path)?
            .insert(side, insertion, position, path)
    }
}

impl Edit {
    fn normalize(
        self,
        position: EditPosition,
        files: &mut [Entry],
    ) -> Result<TextEdit, IdenteditError> {
        let entry = &files[position.file.index];
        let locate = |e: IdenteditError| e.at_file(&entry.1.file);
        let target = self
            .target
            .normalize(entry, position, "/target")
            .map_err(locate)?;
        let insert = |site: Site, side, text| {
            site.insert(side, Insertion::Direct(text), position, "/target")
                .map_err(locate)
        };
        let problem = |reason: &str| locate(position.problem("/op", reason));
        Ok(match (target, self.op) {
            (
                site,
                Operation::Move {
                    destination,
                    gap,
                    prefix,
                    suffix,
                },
            ) => {
                let receiver = files.get(destination).ok_or_else(|| {
                    position.problem(
                        "/op/destination",
                        &format!(
                            "Missing destination entry {destination}; use {DESTINATION_INDEX}"
                        ),
                    )
                })?;
                let (cut, insertion) = match site {
                    Site::Line(lines) => {
                        if prefix.is_some() || suffix.is_some() {
                            return Err(problem("Line moves do not accept prefix or suffix"));
                        }
                        (TextEdit::Line(LineEdit::Cut(lines)), Insertion::Lines)
                    }
                    Site::Node(address) => (
                        TextEdit::Node(address, NodeOp::Cut),
                        Insertion::Code {
                            prefix: prefix.unwrap_or_default(),
                            suffix: suffix.unwrap_or_default(),
                        },
                    ),
                    Site::Boundary(_) => return Err(problem("Move requires lines or a code node")),
                };
                let paste = gap
                    .paste(receiver, position, insertion)
                    .map_err(|e| e.at_file(&receiver.1.file))?;
                files[destination].1.edits.push((position, paste));
                cut
            }
            (site, Operation::Insert { text }) => insert(site, None, text)?,
            (site, Operation::InsertBefore { text }) => insert(site, Some(Edge::Start), text)?,
            (site, Operation::InsertAfter { text }) => insert(site, Some(Edge::End), text)?,
            (Site::Boundary(_), _) => {
                return Err(problem("File boundaries require a literal insertion"));
            }
            (Site::Line(lines), Operation::Replace { text }) => {
                TextEdit::Line(LineEdit::Replace(lines, text))
            }
            (Site::Line(lines), Operation::Delete {}) => TextEdit::Line(LineEdit::Delete(lines)),
            (Site::Node(address), Operation::Replace { text }) => {
                TextEdit::Node(address, NodeOp::Replace(text))
            }
            (Site::Node(address), Operation::Delete {}) => TextEdit::Node(address, NodeOp::Delete),
            (Site::Node(address), Operation::Append { text }) => {
                TextEdit::Node(address, NodeOp::Append(text))
            }
            (Site::Node(address @ Address::ConfigPath(_)), Operation::ReplaceOrCreate { text }) => {
                TextEdit::Node(address, NodeOp::ReplaceOrCreate(text))
            }
            (_, Operation::ReplaceOrCreate { .. }) => {
                return Err(problem("Replace-or-create requires a configuration path"));
            }
            (_, Operation::Append { .. }) => {
                return Err(problem("Append requires a configuration sequence"));
            }
            (
                Site::Node(address),
                Operation::ScopedRegex {
                    pattern,
                    replacement,
                },
            ) => {
                crate::text::validate_replacement(&pattern, &replacement)
                    .map_err(|reason| locate(position.problem("/op/replacement", &reason)))?;
                TextEdit::Node(address, NodeOp::ScopedRegex(pattern, replacement))
            }
            (_, Operation::ScopedRegex { .. }) => {
                return Err(problem("Scoped regex requires a code node"));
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
        // Only the flag provenance uses compact spellings. Bind the original guards.
        let bytes = serde_json::to_vec(&request).map_err(|e| invalid(e.to_string()))?;
        Self::new(0, &bytes, request.files)
    }

    pub(crate) fn decode(ordinal: usize, bytes: &[u8]) -> Result<Self, IdenteditError> {
        let request: Request<&RawValue> = object(bytes, ordinal, "")?;
        if request.version != 1 {
            return Err(invalid(format!(
                "Unsupported request version {}; supply version 1",
                request.version
            ))
            .with_origins([Origin::new(ordinal, "/version")]));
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
        // Count original edits before routing a move's second leg to its destination.
        let edit_counts = files.iter().map(|file| file.edits.len()).collect();
        let (mut normalized, edits): (Vec<Entry>, Vec<_>) = files
            .into_iter()
            .enumerate()
            .map(|(index, file)| {
                let position = FilePosition {
                    input: ordinal,
                    index,
                };
                let entry = FileRequest {
                    file: file.file,
                    base: file.base,
                    edits: Vec::new(),
                };
                ((position, entry), file.edits)
            })
            .unzip();
        for (index, local) in edits.into_iter().enumerate() {
            for (j, edit) in local.into_iter().enumerate() {
                let position = normalized[index].0.edit(j);
                let edit = edit.normalize(position, &mut normalized)?;
                normalized[index].1.edits.push((position, edit));
            }
        }
        Ok(Self {
            summary: InputSummary {
                ordinal,
                digest: blake3::hash(bytes),
                edit_counts,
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
        let location = if pointer.is_empty() {
            "request"
        } else {
            "within this object"
        };
        invalid(format!(
            "Input {ordinal} ({location}): {e}. Check the version 1 request shape and values"
        ))
        .with_origins([Origin::new(ordinal, pointer)])
    })
}

fn config_path_field<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ConfigPath, D::Error> {
    object_field(d).map_err(|cause| {
        serde::de::Error::custom(format_args!(
            r#"Invalid config_path (nested keys: {{"path":["a","b"]}}, literal key: {{"path":["a.b"]}}): {cause}"#
        ))
    })
}

fn object_field<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<T, D::Error> {
    // Internally tagged operations buffer nested values. Visit the map directly
    // so nested selectors reject positional arrays and duplicate keys there too.
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
        type Value = T;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a JSON object")
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Object(std::marker::PhantomData))
}

pub(super) fn decode_object<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> serde_json::Result<T> {
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    let value = object_field(&mut decoder)?;
    decoder.end()?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_require_one_local_destination_and_an_unambiguous_gap() {
        let valid = r#"{"version":1,"files":[{"file":"a","base":"current","edits":[{"target":{"selector":{"kind":"function","name":"f"}},"op":{"type":"move","destination":0,"gap":{"after":{"selector":{"kind":"function","name":"g"}}}}}]}]}"#;
        Input::decode(0, valid.as_bytes()).unwrap();
        for (from, to) in [
            (r#""destination":0,"#, ""),
            (r#""destination":0"#, r#""destination":0,"prefix":null"#),
            (r#""after":"#, r#""boundary":"end","after":"#),
            (r#""name":"g""#, r#""name":"g","name":"h""#),
            (r#"{"kind":"function","name":"g"}"#, r#"["function","g"]"#),
            (
                r#""selector":{"kind":"function","name":"g"}"#,
                r#""boundary":"end""#,
            ),
            (
                r#""selector":{"kind":"function","name":"g"}"#,
                r#""anchors":["1:12345678","2:12345678"]"#,
            ),
        ] {
            let json = valid.replace(from, to);
            assert!(Input::decode(0, json.as_bytes()).is_err(), "{json}");
        }
    }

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
                r#"{"selector":["function_definition","f"]}"#,
            ),
            (
                r#"{"anchors":["1:12345678","1:12345678"]}"#,
                r#"{"selector":{"kind":"function_definition","name":"f","name":"g"}}"#,
            ),
            (
                r#"{"anchors":["1:12345678","1:12345678"]}"#,
                r#"{"boundary":"start","boundary":"end"}"#,
            ),
            (
                r#"{"type":"delete"}"#,
                r#"{"type":"scoped_regex","pattern":"x","replacement":""}"#,
            ),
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
        assert!(Input::decode(0, [valid, valid].concat().as_bytes()).is_err());
    }
}
