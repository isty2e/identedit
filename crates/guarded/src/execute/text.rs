use std::fmt::Write;

use super::observations::{Diagnostics, Finding, Observations, Reason};
use super::{Effect, FileEffect, Outcome, Receipt};
use identedit_common::Span;
use identedit_common::diff::ColorMode;

impl Receipt<'_> {
    pub(crate) fn text(
        &self,
        mut text: String,
        digest: Option<blake3::Hash>,
    ) -> serde_json::Result<String> {
        let preview = matches!(self.outcome, Outcome::Preview { .. });
        let change = if preview { "would change" } else { "changed" };
        let report = &self.report;
        write!(text, "{}: ", self.status()).unwrap();
        if let [row] = report.file_effects.as_slice() {
            row.write_text(&mut text, change)?;
        } else if report.change_count == 0 {
            writeln!(text, "no changes ({} files checked)", report.checked_files).unwrap();
        } else {
            writeln!(
                text,
                "{} of {} files {change}",
                report.change_count, report.checked_files
            )
            .unwrap();
        }
        if let Some(digest) = digest {
            let action = if preview { "reviewed" } else { "applied" };
            writeln!(text, "{action} plan_digest={digest}").unwrap();
        }
        if let Outcome::Committed {
            inverse: Some(plan),
            ..
        } = &self.outcome
        {
            text.push_str(&plan.text("inverse")?);
        }
        if report.file_effects.len() > 1 {
            for row in &report.file_effects {
                text.push_str("  ");
                row.write_text(&mut text, change)?;
            }
        }
        text.extend(self.file_diffs(ColorMode::Never));
        Ok(text)
    }

    pub(crate) fn notices(&self, digest: Option<blake3::Hash>) -> serde_json::Result<String> {
        let mut text = String::new();
        if let Some(digest) = digest {
            writeln!(text, "plan_digest={digest}").unwrap();
        }
        for row in &self.report.file_effects {
            let Observations::Structural { diagnostics, .. } = &row.observations else {
                continue;
            };
            let detail = match diagnostics {
                Diagnostics::Checked(findings) => {
                    let Some(first) = findings.entries.first() else {
                        continue;
                    };
                    format!("total={} first={}", findings.total, first.detail().0)
                }
                Diagnostics::Unavailable { reason } => format!("unavailable={}", reason.label()),
            };
            writeln!(
                text,
                "diagnostic: {} {detail}",
                serde_json::to_string(row.file)?
            )
            .unwrap();
        }
        Ok(text)
    }
}

impl FileEffect<'_> {
    fn write_text(&self, text: &mut String, change: &str) -> serde_json::Result<()> {
        let effect = match self.effect {
            Effect::CheckOnly => "check only",
            Effect::SameBytes => "unchanged",
            Effect::DifferentBytes => change,
        };
        write!(text, "{effect} {}", serde_json::to_string(self.file)?).unwrap();
        match &self.observations {
            Observations::OutOfScope => text.push('\n'),
            Observations::Structural {
                diagnostics: Diagnostics::Unavailable { reason },
                ..
            } => {
                writeln!(text, " (syntax unavailable: {})", reason.label()).unwrap();
            }
            Observations::Structural {
                diagnostics: Diagnostics::Checked(findings),
                ..
            } => {
                let plural = if findings.total == 1 { "" } else { "s" };
                write!(text, " (syntax: {} finding{plural}", findings.total).unwrap();
                if findings.omitted > 0 {
                    write!(text, ", {} omitted", findings.omitted).unwrap();
                }
                text.push_str(")\n");
                for entry in &findings.entries {
                    let (kind, span) = entry.detail();
                    write!(text, "    {kind}").unwrap();
                    if let Some(Span { start, end }) = span {
                        write!(text, " at proposed bytes {start}..{end}").unwrap();
                    }
                    text.push('\n');
                }
            }
        }
        Ok(())
    }
}

impl Finding {
    fn detail(&self) -> (&'static str, Option<Span>) {
        match self {
            Self::SyntaxError { span } => ("syntax_error", *span),
            Self::EmptyBlock { span } => ("empty_block", Some(*span)),
        }
    }
}

impl Reason {
    fn label(self) -> &'static str {
        match self {
            Self::UnsupportedProvider => "unsupported_provider",
            Self::CheckerUnavailable => "checker_unavailable",
        }
    }
}
