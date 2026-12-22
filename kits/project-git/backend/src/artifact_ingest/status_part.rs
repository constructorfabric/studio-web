//! The parts of a project's status the Project Git kit owns (ADR-0071 §6,
//! ADR-0079 §5), and how it words them ([`GitWords`]): pull requests stuck
//! or with nobody asked to review them, comment threads waiting, a quiet
//! project. What its synced repositories say of a project's status (the
//! last build, the open pull requests) is read by the core through the
//! artifacts port (`organizations::git_status`, #1201); the core assembles
//! the words and names no kit.

use studio_kit_ports::overview::STUCK_DAYS;
use studio_kit_ports::status::{Level, Pull, StatusFacts, StatusSignal, StatusWords, Unread};

use crate::plural::plural;

// The parts of a project's status the Git kit owns: its pull requests and
// its activity (ADR-0071 §6).
inventory::submit! {
    studio_kit_ports::project::ProjectKitParts {
        kit: super::overview_block::GIT_KIT,
        steps: &[],
        signals: &["stuck", "nobody", "threads-me", "threads", "quiet"],
        stages: &[],
        opens: &[],
        words: Some(&GitWords),
    }
}

// The project's path is drawn by the Git kit (activity-mfe `overviewPath`):
// without it a project's status has no path (ADR-0079 §5).
inventory::submit! {
    studio_kit_ports::project::ProjectPathOwner {
        kit: super::overview_block::GIT_KIT,
    }
}

/// The kit's tab where a project's activity is.
const ACTIVITY: &str = "activity";

fn plural_s(n: u32, one: &str) -> String {
    plural(n, one, &format!("{one}s"))
}

/// The Project Git kit's words.
pub struct GitWords;

impl StatusWords for GitWords {
    fn signals(&self, f: &StatusFacts) -> Vec<StatusSignal> {
        let mut out = Vec::new();
        let health = f.health.as_ref();
        let stuck = f.part.pulls.as_deref().map(stuck_pulls);
        let stuck_count = match &stuck {
            Some(s) => u32::try_from(s.len()).unwrap_or(u32::MAX),
            None => health.map_or(0, |h| h.stuck),
        };
        if stuck_count > 0 {
            out.push(signal(
                "stuck",
                Level::Risk,
                70,
                format!(
                    "{} stuck over {STUCK_DAYS} days",
                    plural_s(stuck_count, "pull request")
                ),
                stuck
                    .as_deref()
                    .map(waiting_on_text)
                    .filter(|t| !t.is_empty()),
                "Who they wait on",
                "pulls",
            ));
        }
        let nobody = match (&f.part.pulls, &stuck) {
            (Some(pulls), stuck) => {
                let stuck = stuck.as_deref().unwrap_or_default();
                pulls
                    .iter()
                    .filter(|x| {
                        x.waiting == "nobody" && !stuck.iter().any(|s| std::ptr::eq(*s, *x))
                    })
                    .count()
            }
            (None, _) => 0,
        };
        if nobody > 0 {
            out.push(signal(
                "nobody",
                Level::Risk,
                80,
                format!(
                    "{} with no reviewer asked",
                    plural_s(u32::try_from(nobody).unwrap_or(u32::MAX), "pull request")
                ),
                None,
                "Who they wait on",
                "pulls",
            ));
        }
        let open_comments = f
            .row
            .as_ref()
            .and_then(|r| r.signals.as_ref())
            .and_then(|s| s.open_comments);
        if let Some(n) = f.waiting_on_me.filter(|n| *n > 0) {
            // The IDE answers them, when it runs: its tab has its say.
            out.push(signal(
                "threads-me",
                Level::Info,
                90,
                format!(
                    "{} {} on you",
                    plural_s(n, "comment thread"),
                    if n == 1 { "waits" } else { "wait" }
                ),
                Some("answered in the IDE, on the text each is about".into()),
                "Open IDE",
                ACTIVITY,
            ));
        } else if let Some(n) = open_comments.filter(|n| *n > 0) {
            out.push(signal(
                "threads",
                Level::Info,
                90,
                format!("{} unanswered", plural_s(n, "comment thread")),
                Some("questions the team left in the documents".into()),
                "Open Activity",
                ACTIVITY,
            ));
        }
        if let Some(days) = health.and_then(|h| h.quiet_days) {
            out.push(signal(
                "quiet",
                Level::Info,
                100,
                format!("no activity for {days} days"),
                None,
                "Open Activity",
                ACTIVITY,
            ));
        }
        out
    }

    fn unread(&self, f: &StatusFacts) -> Vec<Unread> {
        f.part
            .pulls
            .is_none()
            .then_some(Unread {
                order: 60,
                name: "pull requests",
            })
            .into_iter()
            .collect()
    }
}

fn signal(
    key: &'static str,
    level: Level,
    order: u16,
    phrase: String,
    detail: Option<String>,
    action_label: &'static str,
    action_target: &'static str,
) -> StatusSignal {
    StatusSignal {
        key,
        level,
        order,
        phrase,
        detail,
        action_label,
        action_target,
    }
}

/// Open pull requests quiet for [`STUCK_DAYS`] or more, drafts aside.
pub fn stuck_pulls(pulls: &[Pull]) -> Vec<&Pull> {
    pulls
        .iter()
        .filter(|p| {
            !p.draft && p.waiting != "draft" && p.days_since_update.unwrap_or(0) >= STUCK_DAYS
        })
        .collect()
}

/// Whom the pull requests wait on, three names at most.
fn waiting_on_text(pulls: &[&Pull]) -> String {
    let mut names: Vec<String> = Vec::new();
    for p in pulls {
        let these = if p.waiting == "nobody" {
            vec!["nobody asked".to_string()]
        } else {
            p.waiting_on.clone()
        };
        for n in these {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    if names.is_empty() {
        return String::new();
    }
    let more = if names.len() > 3 {
        format!(" +{}", names.len() - 3)
    } else {
        String::new()
    };
    format!(
        "waiting on {}{more}",
        names[..names.len().min(3)].join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_kit_ports::rollups::{RowPart, RowSignals};
    use studio_kit_ports::status::Health;

    fn pr(days: u32) -> Pull {
        Pull {
            waiting: "review".into(),
            days_since_update: Some(days),
            ..Pull::default()
        }
    }

    #[test]
    fn a_pull_request_quiet_a_week_is_stuck_and_says_whom_it_waits_on() {
        let mut f = StatusFacts::default();
        f.part.pulls = Some(vec![pr(2)]);
        assert!(GitWords.signals(&f).is_empty());
        let mut stuck = pr(9);
        stuck.waiting_on = vec!["Ann".into()];
        let mut nobody = pr(1);
        nobody.waiting = "nobody".into();
        f.part.pulls = Some(vec![stuck, nobody]);
        let signals = GitWords.signals(&f);
        let said: Vec<(&str, &str)> = signals.iter().map(|s| (s.key, s.phrase.as_str())).collect();
        assert_eq!(
            said,
            [
                ("stuck", "1 pull request stuck over 7 days"),
                ("nobody", "1 pull request with no reviewer asked"),
            ]
        );
        assert_eq!(signals[0].detail.as_deref(), Some("waiting on Ann"));
        assert!(GitWords.unread(&f).is_empty());
    }

    #[test]
    fn threads_and_a_quiet_project_are_said_and_move_nothing() {
        let mut f = StatusFacts {
            row: Some(RowPart {
                signals: Some(RowSignals {
                    open_findings: 0,
                    open_comments: Some(3),
                    pulls: None,
                    last_event: None,
                }),
                ..RowPart::default()
            }),
            health: Some(Health {
                quiet_days: Some(20),
                ..Health::default()
            }),
            ..StatusFacts::default()
        };
        let keys: Vec<(&str, Level)> = GitWords
            .signals(&f)
            .iter()
            .map(|s| (s.key, s.level))
            .collect();
        assert_eq!(keys, [("threads", Level::Info), ("quiet", Level::Info)]);
        f.waiting_on_me = Some(1);
        let s = &GitWords.signals(&f)[0];
        assert_eq!(
            (s.key, s.phrase.as_str()),
            ("threads-me", "1 comment thread waits on you")
        );
        assert_eq!(GitWords.unread(&f)[0].name, "pull requests");
    }
}
