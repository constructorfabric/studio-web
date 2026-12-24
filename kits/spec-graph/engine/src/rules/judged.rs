//! What a model answered where a rule could not: does the design realize a
//! requirement in its prose? The answers are kept in the graph
//! ([`crate::stored::judgments`]), so a check applies them without a model.

use super::{Evidence, Outcome, Verdict};

/// The question's version; an answer names it.
pub(crate) const PROMPT: &str = "realization-judge/2";

/// An answer about one requirement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judgment {
    pub requirement: String,
    pub realized: bool,
    /// The design elements that realize it.
    pub elements: Vec<String>,
    pub quote: Option<String>,
    pub model: String,
    /// What the model read: the design, and lines in it (`51`, `58-60`).
    pub path: String,
    pub lines: Vec<String>,
}

impl Judgment {
    fn evidence(&self) -> Option<Evidence> {
        let first = self.lines.first();
        let mut numbers = first
            .into_iter()
            .flat_map(|l| l.split('-'))
            .filter_map(|n| n.trim().parse().ok());
        let start = numbers.next()?;
        (!self.path.is_empty()).then(|| Evidence {
            path: self.path.clone(),
            lines: Some((start, numbers.next_back().unwrap_or(start))),
            quote: self.quote.clone(),
        })
    }

    /// `DESIGN.md:51, 58`.
    fn read(&self) -> String {
        let name = self.path.rsplit('/').next().unwrap_or("");
        match (name, self.lines.join(", ")) {
            ("", _) => "its DESIGN".to_owned(),
            (name, lines) if lines.is_empty() => name.to_owned(),
            (name, lines) => format!("{name}:{lines}"),
        }
    }
}

/// Puts the answers in place of the verdicts that ask for one.
pub(super) fn apply(verdicts: &mut [Verdict], judgments: &[Judgment]) {
    for v in verdicts {
        let asks = v.outcome == Outcome::Unknown || v.outcome == Outcome::Fail && v.for_judge;
        if v.rule != "coverage.requirement-realized" || !asks {
            continue;
        }
        let Some(j) = judgments.iter().find(|j| j.requirement == v.subject) else {
            continue;
        };
        if j.realized {
            v.outcome = Outcome::Pass;
            v.reason = format!("judge: realized by {}", j.elements.join(", "));
            v.evidence.clear();
        } else {
            v.reason = format!(
                "judge: the DESIGN prose does not realize it (read {})",
                j.read()
            );
            // a failure stays at the requirement; the rest pointed at the design already
            if v.outcome != Outcome::Fail {
                v.evidence.clear();
            }
            v.outcome = Outcome::Fail;
        }
        v.evidence.extend(j.evidence());
        v.model = Some(format!("llm:{}@{PROMPT}", j.model));
        v.for_judge = false;
    }
}
