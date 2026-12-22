//! The documents kit's part of a project's status (the project status port,
//! `studio_kit_ports::status`, ADR-0079 §4): the Specs queues, the project
//! domain model and its open findings, read for the status; and how the two
//! kits this gear serves word them: Specs' step and signal, and the project
//! domain model's steps and signal ([`StatusWords`]). The core assembles
//! them and names neither kit.

use async_trait::async_trait;
use studio_kit_ports::project::{PathStage, ProjectKitParts};
use studio_kit_ports::status::{
    FindingFacts, Level, ModelFacts, PathStep, SpecQueues, StatusContributor, StatusFacts,
    StatusPart, StatusSignal, StatusSource, StatusWords, Unread, spec_queues,
};
use toolkit::client_hub::ClientHub;

use super::port::ProjectStatusFacts;
use crate::plural::plural;
use studio_kit_ports::reach::Reached;

inventory::submit! {
    StatusContributor {
        gear: "studio-documents",
        order: 10,
        source: &DocumentsStatus,
    }
}

struct DocumentsStatus;

#[async_trait]
impl StatusSource for DocumentsStatus {
    async fn read(&self, hub: &ClientHub, reached: &Reached) -> StatusPart {
        let (ctx, project) = (reached.caller(), reached.tenant());
        let Ok(port) = hub.get::<dyn ProjectStatusFacts>() else {
            return StatusPart::default();
        };
        let Ok(d) = port.status_facts(ctx, project).await else {
            return StatusPart::default();
        };
        StatusPart {
            specs: d.queues.as_deref().map(spec_queues),
            model: d.model.map(|m| ModelFacts {
                documents: m.documents,
                extracted: m.extracted,
                facts: m.facts,
                running: m.running,
            }),
            findings: d.findings.map(|f| FindingFacts {
                open: f.open,
                high: f.high,
            }),
            ..StatusPart::default()
        }
    }
}

// The parts of a project's status and path this gear's kits own.
inventory::submit! {
    ProjectKitParts {
        kit: super::overview_block::SPECS_KIT,
        steps: &["types"],
        signals: &["specs"],
        stages: &[PathStage {
            id: "documents",
            number: 2,
            title: "Documents",
            tab: "specs",
        }],
        opens: &[],
        words: Some(&SpecsWords),
    }
}

inventory::submit! {
    ProjectKitParts {
        kit: "project-domain-model",
        steps: &["model", "findings"],
        signals: &["findings"],
        stages: &[
            PathStage {
                id: "model",
                number: 3,
                title: "Domain model",
                tab: "model",
            },
            PathStage {
                id: "findings",
                number: 4,
                title: "Findings",
                tab: "issues",
            },
        ],
        opens: &[],
        words: Some(&DomainModelWords),
    }
}

fn plural_s(n: u32, one: &str) -> String {
    plural(n, one, &format!("{one}s"))
}

/// Specs' words: the documents to type, and the specs that fail their checks.
pub struct SpecsWords;

impl StatusWords for SpecsWords {
    fn steps(&self, f: &StatusFacts) -> Vec<PathStep> {
        vec![types(f.part.specs)]
    }

    fn signals(&self, f: &StatusFacts) -> Vec<StatusSignal> {
        let row = f.row.as_ref().and_then(|r| r.specs);
        let failing = row
            .map(|s| s.failing)
            .or_else(|| f.health.as_ref().and_then(|h| h.specs_failing));
        let Some(n) = failing.filter(|n| *n > 0) else {
            return Vec::new();
        };
        vec![StatusSignal {
            key: "specs",
            level: Level::Risk,
            order: 60,
            phrase: if n == 1 {
                "1 spec fails its checks".into()
            } else {
                format!("{n} specs fail their checks")
            },
            detail: row
                .map(|s| s.specs)
                .filter(|s| *s > 0)
                .map(|s| format!("of {s} specs")),
            action_label: "Open Specs",
            action_target: "specs",
        }]
    }

    fn unread(&self, f: &StatusFacts) -> Vec<Unread> {
        f.part
            .specs
            .is_none()
            .then_some(Unread {
                order: 10,
                name: "specs",
            })
            .into_iter()
            .collect()
    }
}

/// The step of typing the documents: done once every current document is
/// typed; history (an OpenSpec archive) is told apart and never one to type.
fn types(specs: Option<SpecQueues>) -> PathStep {
    let d = |done, status: String| PathStep {
        id: "types",
        stage: "documents",
        says_stage: true,
        title: "Type the documents",
        done,
        status,
        tab: "specs",
        action: "Open Specs",
        flow: None,
    };
    let Some(s) = specs else {
        return d(None, "Could not read the Specs queues.".into());
    };
    let total = s.bound + s.needs_review + s.not_scanned;
    if total == 0 {
        return d(
            Some(false),
            if s.history > 0 {
                format!(
                    "No current documents yet, only {} kept as history. Sync a repository or write one.",
                    s.history
                )
            } else {
                "No documents found yet. Sync a repository or write one.".into()
            },
        );
    }
    let left: Vec<String> = [
        (s.needs_review > 0).then(|| format!("{} need review", s.needs_review)),
        (s.not_scanned > 0).then(|| format!("{} not scanned", s.not_scanned)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let left = if left.is_empty() {
        String::new()
    } else {
        format!(" ({})", left.join(", "))
    };
    let history = if s.history > 0 {
        format!(" {} kept as history.", s.history)
    } else {
        String::new()
    };
    d(
        Some(s.bound > 0 && s.needs_review == 0 && s.not_scanned == 0),
        format!(
            "{} of {} typed{left}.{history}",
            s.bound,
            plural_s(total, "document")
        ),
    )
}

/// The project domain model's words: building it, the findings that block a
/// build, and a high finding as a reason the project is blocked.
pub struct DomainModelWords;

impl StatusWords for DomainModelWords {
    fn steps(&self, f: &StatusFacts) -> Vec<PathStep> {
        vec![model(f.part.model), findings(f.part.findings)]
    }

    fn signals(&self, f: &StatusFacts) -> Vec<StatusSignal> {
        let Some(x) = f.part.findings.filter(|x| x.high > 0) else {
            return Vec::new();
        };
        vec![StatusSignal {
            key: "findings",
            level: Level::Blocked,
            order: 50,
            phrase: format!("{} open", plural_s(x.high, "high finding")),
            detail: Some("a high finding blocks the build".into()),
            action_label: "Open findings",
            action_target: "model",
        }]
    }

    fn unread(&self, f: &StatusFacts) -> Vec<Unread> {
        let mut out = Vec::new();
        if f.part.model.is_none() {
            out.push(Unread {
                order: 20,
                name: "project domain model",
            });
        }
        if f.part.findings.is_none() {
            out.push(Unread {
                order: 30,
                name: "findings",
            });
        }
        out
    }
}

fn model(model: Option<ModelFacts>) -> PathStep {
    let d = |done, status: String| PathStep {
        id: "model",
        stage: "model",
        says_stage: true,
        title: "Build the project domain model",
        done,
        status,
        tab: "model",
        action: "Open Project domain model",
        flow: None,
    };
    let Some(m) = model else {
        return d(None, "Could not read the project domain model.".into());
    };
    if m.running {
        return d(
            Some(false),
            format!(
                "Building: {} of {} read.",
                m.extracted,
                plural_s(m.documents, "document")
            ),
        );
    }
    if m.documents == 0 {
        return d(
            Some(false),
            "Not built yet. Type the documents first, then build it.".into(),
        );
    }
    d(
        Some(m.extracted == m.documents && m.facts > 0),
        format!(
            "{} of {} read, {}.",
            m.extracted,
            plural_s(m.documents, "document"),
            plural_s(m.facts, "fact")
        ),
    )
}

/// The findings step: done while no high finding is open, drawn as a
/// warning while one is.
fn findings(findings: Option<FindingFacts>) -> PathStep {
    let d = |done, status: String, flow| PathStep {
        id: "findings",
        stage: "findings",
        says_stage: true,
        title: "Resolve what blocks a build",
        done,
        status,
        tab: "model",
        action: "Open findings",
        flow,
    };
    let Some(x) = findings else {
        return d(None, "Could not read the findings.".into(), None);
    };
    let warn = (x.high > 0).then_some("warn");
    if x.open == 0 {
        return d(Some(true), "No open findings.".into(), warn);
    }
    let open = plural_s(x.open, "open finding");
    let status = if x.high > 0 {
        format!("{open}, {} high.", x.high)
    } else {
        format!("{open}, none high.")
    };
    d(Some(x.high == 0), status, warn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_kit_ports::rollups::{RowPart, SpecSummary};

    fn facts(specs: SpecQueues) -> StatusFacts {
        StatusFacts {
            part: StatusPart {
                specs: Some(specs),
                ..StatusPart::default()
            },
            ..StatusFacts::default()
        }
    }

    #[test]
    fn the_documents_step_says_what_is_left_to_type() {
        let s = &SpecsWords.steps(&facts(SpecQueues {
            bound: 74,
            needs_review: 1,
            not_scanned: 0,
            history: 0,
        }))[0];
        assert_eq!(
            (s.done, s.status.as_str(), s.stage, s.says_stage),
            (
                Some(false),
                "74 of 75 documents typed (1 need review).",
                "documents",
                true
            )
        );
        // Done in the Specs tab.
        assert_eq!(s.tab, "specs");
        let s = &SpecsWords.steps(&StatusFacts::default())[0];
        assert_eq!(s.done, None);
        assert_eq!(
            SpecsWords.unread(&StatusFacts::default()),
            [Unread {
                order: 10,
                name: "specs"
            }]
        );
    }

    #[test]
    fn failing_specs_are_a_risk_read_from_the_row() {
        let mut f = StatusFacts::default();
        assert!(SpecsWords.signals(&f).is_empty());
        f.row = Some(RowPart {
            specs: Some(SpecSummary {
                specs: 20,
                failing: 2,
                ..SpecSummary::default()
            }),
            ..RowPart::default()
        });
        let s = &SpecsWords.signals(&f)[0];
        assert_eq!(
            (s.level, s.phrase.as_str(), s.detail.as_deref()),
            (
                Level::Risk,
                "2 specs fail their checks",
                Some("of 20 specs")
            )
        );
    }

    #[test]
    fn a_high_finding_blocks_and_warns_on_the_strip() {
        let mut f = StatusFacts::default();
        f.part.findings = Some(FindingFacts { open: 3, high: 2 });
        let steps = DomainModelWords.steps(&f);
        assert_eq!(steps[1].flow, Some("warn"));
        assert_eq!(steps[1].status, "3 open findings, 2 high.");
        assert_eq!(
            DomainModelWords.signals(&f)[0].phrase,
            "2 high findings open"
        );
        let unread: Vec<&str> = DomainModelWords.unread(&f).iter().map(|u| u.name).collect();
        assert_eq!(unread, ["project domain model"]);
    }
}
