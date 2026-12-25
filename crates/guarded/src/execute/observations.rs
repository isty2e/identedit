use std::collections::HashMap;

use identedit_common::Span;
use identedit_common::provider::{Grammar, HeaderDialect, preorder};
use serde::Serialize;
use tree_sitter::Node;

use crate::provider::{GrammarPolicy, ReportScope};

#[cfg(test)]
mod tests;

#[derive(Debug, Serialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub(super) enum Observations {
    OutOfScope,
    Structural {
        provider: String,
        grammar: GrammarPolicy,
        diagnostics: Diagnostics,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum Diagnostics {
    Checked(Findings),
    Unavailable { reason: Reason },
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Reason {
    UnsupportedProvider,
    CheckerUnavailable,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Finding {
    SyntaxError {
        #[serde(skip_serializing_if = "Option::is_none")]
        span: Option<Span>,
    },
    EmptyBlock {
        span: Span,
    },
}

#[derive(Debug, Default, Serialize)]
pub(super) struct Findings {
    pub(super) total: usize,
    pub(super) omitted: usize,
    pub(super) entries: Vec<Finding>,
}

impl Findings {
    fn push(&mut self, finding: Finding) {
        const LIMIT: usize = 16;
        self.total += 1;
        if self.entries.len() < LIMIT {
            self.entries.push(finding);
        } else {
            self.omitted += 1;
        }
    }
}

#[derive(Default)]
pub(super) struct Checkers(HashMap<(String, GrammarPolicy), Checker>);

impl Checkers {
    pub(super) fn observe(&mut self, scope: ReportScope, proposed: &[u8]) -> Observations {
        let ReportScope::Structural { provider, grammar } = scope else {
            return Observations::OutOfScope;
        };
        let checker = self
            .0
            .entry((provider.clone(), grammar))
            .or_insert_with(|| Checker::resolve(&provider, grammar));
        Observations::Structural {
            provider,
            grammar,
            diagnostics: checker.diagnose(proposed),
        }
    }
}

enum Checker {
    Unavailable(Reason),
    Single {
        grammar: Grammar,
        check_empty_blocks: bool,
    },
    Header([Option<Grammar>; 2]),
}

impl Checker {
    fn resolve(provider: &str, policy: GrammarPolicy) -> Self {
        let grammar = match policy {
            GrammarPolicy::NoParser => return Self::Unavailable(Reason::UnsupportedProvider),
            GrammarPolicy::COrCpp => {
                return Self::Header(
                    [HeaderDialect::Cpp, HeaderDialect::C].map(|d| d.grammar().ok()),
                );
            }
            GrammarPolicy::Installed => None,
            GrammarPolicy::Bundled => Grammar::bundled(provider),
        };
        match grammar {
            Some(grammar) => Self::Single {
                grammar,
                check_empty_blocks: provider == "tree-sitter-python",
            },
            None => Self::Unavailable(Reason::CheckerUnavailable),
        }
    }

    fn diagnose(&self, proposed: &[u8]) -> Diagnostics {
        let mut findings = Findings::default();
        match self {
            Self::Unavailable(reason) => return Diagnostics::Unavailable { reason: *reason },
            Self::Header(grammars) => {
                let mut missing = false;
                for grammar in grammars {
                    match grammar.as_ref().and_then(|g| g.parse_tree(proposed).ok()) {
                        Some(tree) if !tree.root_node().has_error() => {
                            return Diagnostics::Checked(findings);
                        }
                        Some(_) => {}
                        None => missing = true,
                    }
                }
                if missing {
                    return Diagnostics::Unavailable {
                        reason: Reason::CheckerUnavailable,
                    };
                }
                // Neither dialect alone supplies a location for the joint rejection.
                findings.push(Finding::SyntaxError { span: None });
            }
            Self::Single {
                grammar,
                check_empty_blocks,
            } => {
                let Ok(tree) = grammar.parse_tree(proposed) else {
                    return Diagnostics::Unavailable {
                        reason: Reason::CheckerUnavailable,
                    };
                };
                let root = tree.root_node();
                if root.has_error() {
                    let span = preorder(root)
                        .find(|node| node.is_error() || node.is_missing())
                        .map(span);
                    findings.push(Finding::SyntaxError { span });
                } else if *check_empty_blocks {
                    for node in preorder(root) {
                        if node.is_named()
                            && node.kind() == "block"
                            && node.start_byte() == node.end_byte()
                            && let Some(owner) = node.parent()
                        {
                            findings.push(Finding::EmptyBlock { span: span(owner) });
                        }
                    }
                }
            }
        }
        Diagnostics::Checked(findings)
    }
}

fn span(node: Node<'_>) -> Span {
    Span {
        start: node.start_byte(),
        end: node.end_byte(),
    }
}
