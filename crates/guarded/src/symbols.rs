use identedit_common::Span;
use std::cmp::Reverse;

const QUALIFIED_NAME_SEPARATOR: &str = ".";

pub fn symbol_matches(
    name: Option<&str>,
    query: &str,
    qualified_name: impl FnOnce() -> Option<String>,
) -> bool {
    let Some(name) = name else {
        return false;
    };

    // A qualified match must end with the separator and the entire opaque name.
    // This is only a candidate filter; full qualification still decides equality.
    name == query
        || (query
            .strip_suffix(name)
            .is_some_and(|prefix| prefix.ends_with(QUALIFIED_NAME_SEPARATOR))
            && qualified_name().is_some_and(|qualified| qualified == query))
}

#[derive(Clone, Copy)]
pub struct Entry<'a> {
    pub span: Span,
    pub kind: &'a str,
    pub name: &'a str,
}

pub struct QualifiedNames<'a> {
    entries: Vec<Entry<'a>>,
    max_ends: Vec<usize>,
    leaves: usize,
}

impl<'a> QualifiedNames<'a> {
    pub fn new(mut entries: Vec<Entry<'a>>) -> Self {
        entries.sort_by_key(|entry| (entry.span.start, Reverse(entry.span.end)));
        let leaves = entries.len().max(1).next_power_of_two();
        let mut max_ends = vec![0; leaves * 2];
        for (index, entry) in entries.iter().enumerate() {
            max_ends[leaves + index] = entry.span.end;
        }
        for index in (1..leaves).rev() {
            max_ends[index] = max_ends[index * 2].max(max_ends[index * 2 + 1]);
        }

        Self {
            entries,
            max_ends,
            leaves,
        }
    }

    pub fn entries(&self) -> &[Entry<'a>] {
        &self.entries
    }

    pub fn qualify(&self, target: Entry<'_>) -> String {
        let upper = self
            .entries
            .partition_point(|entry| entry.span.start <= target.span.start);
        let mut parts = Vec::new();
        self.append_ancestors(target, 1, 0, self.leaves, upper, &mut parts);

        let mut name = parts.join(QUALIFIED_NAME_SEPARATOR);
        if !parts.is_empty() {
            name.push_str(QUALIFIED_NAME_SEPARATOR);
        }
        name.push_str(target.name);
        name
    }

    fn append_ancestors(
        &self,
        target: Entry<'_>,
        node: usize,
        start: usize,
        end: usize,
        upper: usize,
        parts: &mut Vec<&'a str>,
    ) {
        if start >= upper || self.max_ends[node] < target.span.end {
            return;
        }
        if end - start == 1 {
            let candidate = self.entries[start];
            if !(candidate.span == target.span
                && candidate.kind == target.kind
                && candidate.name == target.name)
            {
                parts.push(candidate.name);
            }
            return;
        }

        let middle = (start + end) / 2;
        self.append_ancestors(target, node * 2, start, middle, upper, parts);
        self.append_ancestors(target, node * 2 + 1, middle, end, upper, parts);
    }
}
