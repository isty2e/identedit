use std::ops::Range;

use super::{LineWindow, View};
use crate::error::IdenteditError;
use crate::nodes::{Header, ParsedSource, Scope, Selection, touched_lines};
use crate::source::SourceSnapshot;
use identedit_common::{Span, source_line_spans};
use serde::Serialize;

pub(super) struct Reader {
    selection: Selection,
    context: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct Hit {
    #[serde(flatten)]
    header: Header,
    visibility: Visibility,
}

#[derive(PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Visibility {
    Full,
    Partial,
    OffPage,
}

impl Reader {
    fn flags(&self) -> &'static str {
        match &self.selection {
            Selection::One(address) => address.flags(),
            Selection::List {
                scope: Scope::Children(_),
                ..
            } => "--list --config-path",
            Selection::List { .. } => "--list",
        }
    }

    pub(super) fn new(selection: Selection, context: Option<usize>) -> Self {
        Self { selection, context }
    }

    pub(super) fn read(
        &self,
        source: &SourceSnapshot,
        page: &Range<usize>,
        anchors: bool,
    ) -> Result<View<'static>, IdenteditError> {
        let text = source.text()?;
        let locate = |e: IdenteditError| e.with_context(self.flags());
        let parsed = ParsedSource::parse(source).map_err(locate)?;
        let catalog = parsed.catalog().map_err(locate)?;
        let matches = self.selection.select(&catalog).map_err(locate)?;
        let list = matches!(self.selection, Selection::List { .. });
        let show_source = !list || self.context.is_some() || anchors;
        let lines: Vec<_> = source_line_spans(text).collect();
        let match_count = matches.indices.len();
        let mut hits = Vec::new();
        let mut rows = Vec::new();
        for id in matches.indices {
            let spans = &catalog.occurrences.nodes[id].spans;
            let visibility = visibility(spans, &lines, page);
            if list && visibility == Visibility::OffPage {
                continue;
            }
            if show_source {
                rows.extend(spans.iter().map(|span| touched_lines(&lines, span)));
            }
            hits.push(Hit {
                header: catalog.describe(id, &lines, list),
                visibility,
            });
        }

        // Nested nodes and discontinuous settings need not yield ordered windows.
        rows.sort_unstable_by_key(|range| range.start);
        let windows = context_ranges(rows, page, self.context.unwrap_or(0), lines.len())
            .into_iter()
            .map(|range| {
                let mut window = LineWindow::new(anchors);
                for index in range {
                    window.push(text, lines[index], index);
                }
                window
            })
            .collect();
        Ok(View::Nodes {
            total: lines.len(),
            view: matches.view,
            match_count,
            displayed_count: hits.len(),
            nodes: hits,
            windows,
        })
    }
}

fn visibility(spans: &[Span], lines: &[Span], page: &Range<usize>) -> Visibility {
    let mut inside = false;
    let mut outside = false;
    for span in spans {
        let rows = touched_lines(lines, span);
        inside |= rows.start < page.end && page.start < rows.end;
        outside |= rows.start < page.start || page.end < rows.end;
    }
    if !inside {
        Visibility::OffPage
    } else if outside {
        Visibility::Partial
    } else {
        Visibility::Full
    }
}

fn context_ranges(
    rows: Vec<Range<usize>>,
    page: &Range<usize>,
    context: usize,
    total: usize,
) -> Vec<Range<usize>> {
    let mut windows: Vec<Range<usize>> = Vec::new();
    for range in rows {
        let start = range.start.saturating_sub(context).max(page.start);
        let stop = range.end.saturating_add(context).min(page.end).min(total);
        if start >= stop {
            continue;
        }
        if let Some(previous) = windows.last_mut()
            && start <= previous.end
        {
            previous.end = previous.end.max(stop);
        } else {
            windows.push(start..stop);
        }
    }
    windows
}

impl Hit {
    pub(super) fn write_text(self, output: &mut String) -> serde_json::Result<()> {
        let marker = match self.visibility {
            Visibility::Full => "",
            Visibility::Partial => " partial",
            Visibility::OffPage => " off_page",
        };
        self.header.write_summary(output, marker)?;
        output.push('\n');
        Ok(())
    }
}
