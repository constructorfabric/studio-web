//! Why a build or a deploy failed, in words a person acts on, and the action
//! that fixes it (#1054).
//!
//! A build's record keeps its failure and the step it failed in (PR #928); a
//! deploy's record keeps what its run said (`outcome`) and, for a refusal,
//! its `reason`. Neither is a code: they are the words the run wrote. This
//! reads them for the causes a person can do something about -- a gear that
//! did not build, a configuration secret nobody set, a quota or a hardware
//! limit, a Research sign-in that ran out, an image the cluster could not
//! pull, a cluster that did not answer, an application that keeps crashing --
//! and names the action for each. Anything else is `UNKNOWN`, with the log
//! as the action. No I/O: the routes put it beside the record they answer.

use std::sync::LazyLock;

use regex::Regex;

/// A gear's diagnostic names it as ``gear `id` `` (gearbox), a Rust build as
/// ``could not compile `crate` ``.
static GEAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:\bgear `([^`]+)`|could not compile `([^`]+)`)").expect("a valid pattern")
});

/// A secret the chart reads that nobody made: `secret NAME (KEY) is read by
/// the chart` (preflight), `secret "NAME" not found`, `couldn't find key KEY
/// in Secret`, a configuration secret named as missing.
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?:couldn't find key ([A-Za-z0-9_.-]+) in secret|secret "?([A-Za-z0-9_.-]+)"? not found|secret ([A-Za-z0-9_.-]+)(?: \(([^)]*)\))? is read by the chart|missing (?:configuration )?secrets?:? ([A-Z][A-Z0-9_]+))"#,
    )
    .expect("a valid pattern")
});

/// Gearbox's GBX0714: ``depends by path on `crate` at ..., which the build
/// takes from crates.io``.
static SECOND_COPY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"depends by path on `([^`]+)`[^\n]*?two copies").expect("a valid pattern")
});

/// One thing to do about a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureAction {
    /// `open_gear`, `retry`, `provide_secret`, `choose_hardware`,
    /// `ask_organization`, `sign_in`, `check_environment`, `open_log`,
    /// `open_sources`.
    pub kind: &'static str,
    /// What the button says.
    pub label: String,
    /// The gear to open, for `open_gear`.
    pub gear: Option<String>,
    /// The configuration secret to provide, for `provide_secret`.
    pub key: Option<String>,
}

impl FailureAction {
    fn new(kind: &'static str, label: &str) -> Self {
        Self {
            kind,
            label: label.to_owned(),
            gear: None,
            key: None,
        }
    }
}

/// Why it failed, and what fixes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureCause {
    /// `GEAR_BUILD_FAILED`, `SECRET_MISSING`, `QUOTA_OR_HARDWARE_LIMIT`,
    /// `RESEARCH_SIGN_IN_EXPIRED`, `IMAGE_PULL_FAILED`,
    /// `CLUSTER_UNREACHABLE`, `CONNECTION_UNREADABLE`, `APP_CRASHED`,
    /// `SOURCE_REF_MISSING`, `PRODUCT_NOT_COMPOSED`, `RESEARCH_UNAVAILABLE`,
    /// `RESEARCH_DEPLOY_DISABLED`, `RESEARCH_RUNNING_LIMIT`,
    /// `RESEARCH_NOT_PROJECT_OWNER`, `RESEARCH_LICENCE_MISSING`, `UNKNOWN`.
    pub code: &'static str,
    /// One sentence: what went wrong.
    pub summary: String,
    /// The gear that did not build, when the failure names one.
    pub gear: Option<String>,
    /// The configuration secret that is missing, when the failure names one.
    pub key: Option<String>,
    /// The lines of the failure that matter, at most [`MAX_LINES`].
    pub lines: Vec<String>,
    /// What to do, the first one first.
    pub actions: Vec<FailureAction>,
}

/// How many lines of a failure a cause keeps.
pub const MAX_LINES: usize = 6;

/// Whether a build or a deploy failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    Build,
    Deploy,
}

fn has(text: &str, any: &[&str]) -> bool {
    let lower = text.to_lowercase();
    any.iter().any(|n| lower.contains(&n.to_lowercase()))
}

/// The lines that say what went wrong: the ones that name an error, else the
/// first ones.
fn telling_lines(text: &str) -> Vec<String> {
    let all: Vec<&str> = text
        .lines()
        .flat_map(|l| l.split("; "))
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let telling: Vec<&str> = all
        .iter()
        .copied()
        .filter(|l| {
            has(
                l,
                &[
                    "error",
                    "failed",
                    "fatal",
                    "not found",
                    "denied",
                    "quota",
                    "exceed",
                    "cannot",
                    "could not",
                    "lacks",
                    "gear `",
                ],
            )
        })
        .collect();
    let chosen = if telling.is_empty() { all } else { telling };
    chosen
        .into_iter()
        .take(MAX_LINES)
        .map(|l| match l.char_indices().nth(300) {
            Some((i, _)) => format!("{}…", &l[..i]),
            None => l.to_owned(),
        })
        .collect()
}

/// Why `text` -- a build's failure or a deploy's outcome or reason -- says it
/// failed. `step` is the build's failure step (`start` when it never reached
/// the cluster); `research` whether it ran in Constructor Research.
pub fn explain(of: Of, text: &str, step: Option<&str>, research: bool) -> FailureCause {
    let lines = telling_lines(text);
    let retry_label = match of {
        Of::Build => "Build again",
        Of::Deploy => "Deploy again",
    };
    let cause = |code, summary: String, actions| FailureCause {
        code,
        summary,
        gear: None,
        key: None,
        lines: lines.clone(),
        actions,
    };

    // A Research sign-in that ran out: nothing else works until it is renewed.
    if has(
        text,
        &[
            "ENVIRONMENT_RESEARCH_NOT_SIGNED_IN",
            "research connection cannot be used",
            "invalid_grant",
            "refresh token",
            "sign-in has run out",
            "sign in again",
        ],
    ) || (research
        && has(
            text,
            &["401", "unauthorized", "token expired", "expired token"],
        ))
    {
        return cause(
            "RESEARCH_SIGN_IN_EXPIRED",
            "Your Constructor Research sign-in has run out or was withdrawn, so Studio could \
             not act for you there."
                .to_owned(),
            vec![FailureAction::new(
                "sign_in",
                "Sign in to Constructor Research again",
            )],
        );
    }

    // The Research project's owner runs as many services as Research lets
    // them (HYP-3311): Research's own words say "running services limit",
    // as `research_api::RUNNING_LIMIT` does. Before the owner's cause below:
    // Research's words name "the project owner" too.
    if research && has(text, &["running services limit"]) {
        return cause(
            "RESEARCH_RUNNING_LIMIT",
            "The Research project's owner has reached their running services limit: stop one \
             of their running services in Constructor Research, or ask a Research administrator \
             to raise the limit."
                .to_owned(),
            vec![
                FailureAction::new("retry", retry_label),
                FailureAction::new("ask_organization", "Ask for a higher limit"),
            ],
        );
    }

    // Only the Research project's owner may turn its deployments on (and do
    // a few more things): a collaborator asks the owner, or picks a project
    // of their own (`research_api::DEPLOYMENT_OWNER_ONLY`, `OWNER_ONLY`).
    if research && has(text, &["project owner", "not owner of project"]) {
        return cause(
            "RESEARCH_NOT_PROJECT_OWNER",
            "Only the Research project's owner may do this, such as turning its deployments \
             on: ask the project owner to turn deployments on, or pick a Research project you \
             own."
                .to_owned(),
            vec![
                FailureAction::new("check_environment", "Choose another Research project"),
                FailureAction::new("retry", retry_label),
            ],
        );
    }

    // Every `rk-` key call needs the Research licence of the member's tenant
    // (HYP-3154): without it Research refuses each one 403 "Insufficient
    // permission", which the quota cause below would read as a limit.
    if research
        && has(
            text,
            &[
                "research licence",
                "insufficient permission",
                "licensed feature",
            ],
        )
    {
        return cause(
            "RESEARCH_LICENCE_MISSING",
            "Your Research account's organization does not hold the Research licence \
             (Research.Full or Research.API) an access key needs: ask your Research \
             administrator to grant it, or connect a Research account that has it."
                .to_owned(),
            vec![
                FailureAction::new("ask_organization", "Ask for the Research licence"),
                FailureAction::new("sign_in", "Connect another Research account"),
            ],
        );
    }

    if has(
        text,
        &[
            "quota",
            "insufficient",
            "limit exceeded",
            "exceeds the limit",
            "exceeded",
            "out of capacity",
            "no capacity",
            "not enough",
            "hardware is not available",
            "trial has ended",
            "trial ended",
        ],
    ) {
        let summary = if research {
            "Constructor Research refused the hardware: the project's quota or the chosen \
             configuration's limit is reached."
        } else {
            "The cluster refused it: a quota or a resource limit of the namespace is reached."
        };
        let mut actions = Vec::new();
        if research {
            actions.push(FailureAction::new(
                "choose_hardware",
                "Choose other hardware",
            ));
        }
        actions.push(FailureAction::new(
            "ask_organization",
            "Ask the organization for more",
        ));
        return cause("QUOTA_OR_HARDWARE_LIMIT", summary.to_owned(), actions);
    }

    if let Some(c) = SECRET.captures(text) {
        // The key a person sets, before the secret it goes into.
        let first_key = c
            .get(4)
            .and_then(|m| m.as_str().split(',').next())
            .map(|k| k.trim().to_owned());
        let key = c
            .get(1)
            .map(|m| m.as_str().to_owned())
            .or(first_key)
            .or_else(|| {
                [2, 3, 5]
                    .into_iter()
                    .find_map(|i| c.get(i))
                    .map(|m| m.as_str().to_owned())
            });
        let mut provide = FailureAction::new("provide_secret", "Provide the secret");
        provide.key.clone_from(&key);
        let mut out = cause(
            "SECRET_MISSING",
            match &key {
                Some(k) => format!("The product reads the secret {k}, and nothing sets it."),
                None => "The product reads a secret nothing sets.".to_owned(),
            },
            vec![provide, FailureAction::new("retry", retry_label)],
        );
        out.key = key;
        return out;
    }
    if has(text, &["CreateContainerConfigError"]) {
        return cause(
            "SECRET_MISSING",
            "A container could not start: its configuration names a secret or a key that is \
             not there."
                .to_owned(),
            vec![
                FailureAction::new("provide_secret", "Provide the secret"),
                FailureAction::new("retry", retry_label),
            ],
        );
    }

    // The branch or tag the build asked for is not in the repository: a
    // project whose source still names a branch that was merged and deleted.
    if of == Of::Build
        && has(
            text,
            &[
                "could not find remote branch",
                "couldn't find remote ref",
                "not found in upstream origin",
                "unknown revision",
            ],
        )
    {
        return cause(
            "SOURCE_REF_MISSING",
            "The repository has no branch or tag the build asked for: the project's source \
             names one that was deleted or renamed. Point the source at a branch that exists \n             (Sources, Change branch)."
                .to_owned(),
            vec![
                FailureAction::new("open_sources", "Change the branch"),
                FailureAction::new("retry", retry_label),
            ],
        );
    }

    // Gearbox refused to compose the product before anything was compiled:
    // its diagnostics carry a `GBXnnnn` code (two copies of a platform crate,
    // a source that does not resolve, ...). The description or its sources
    // need changing; building again changes nothing.
    // A diagnostic about one gear stays that gear's (below).
    let gearbox_refused = text.contains("[GBX") && !GEAR.is_match(text);
    if of == Of::Build && step == Some("prepare") && gearbox_refused {
        // GBX0714: a gear the product's Cargo.lock does not pin is built from
        // the platform's source, beside the crates.io copies of the platform
        // crates the lock does pin. Name them: they are what to pin.
        let twice: Vec<&str> = SECOND_COPY
            .captures_iter(text)
            .filter_map(|c| c.get(1).map(|m| m.as_str()))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let summary = if twice.is_empty() {
            "Gearbox could not compose the product from its description and sources; the \
             log names the GBX diagnostic and the gear or source it is about."
                .to_owned()
        } else {
            format!(
                "Two copies of {} would link: a gear the product's Cargo.lock does not pin \
                 is built from the platform's source beside the crates.io ones. Add that \
                 gear's crate to the product's own Cargo.toml so the lock pins it, or pick \
                 a plugin it already pins.",
                twice.join(", ")
            )
        };
        return cause(
            "PRODUCT_NOT_COMPOSED",
            summary,
            vec![FailureAction::new("open_log", "Open the log")],
        );
    }

    if of == Of::Build
        && let Some(c) = GEAR.captures(text)
    {
        let gear = c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_owned());
        let mut open = FailureAction::new("open_gear", "Open the gear");
        open.gear.clone_from(&gear);
        let mut out = cause(
            "GEAR_BUILD_FAILED",
            match &gear {
                Some(g) => format!("Gear {g} did not build; the build around it is fine."),
                None => "A gear did not build.".to_owned(),
            },
            vec![open, FailureAction::new("retry", retry_label)],
        );
        out.gear = gear;
        return out;
    }

    if has(
        text,
        &[
            "ImagePullBackOff",
            "ErrImagePull",
            "manifest unknown",
            "pull access denied",
            "InvalidImageName",
        ],
    ) {
        return cause(
            "IMAGE_PULL_FAILED",
            "The cluster could not pull the product's image: it is not in the registry, or \
             the environment's pull login cannot read it."
                .to_owned(),
            vec![
                FailureAction::new("check_environment", "Check the environment"),
                FailureAction::new("retry", retry_label),
            ],
        );
    }

    if has(
        text,
        &[
            "PERSONAL",
            "UNREADABLE",
            "not readable",
            "personal connection",
        ],
    ) {
        return cause(
            "CONNECTION_UNREADABLE",
            "Studio could not read a connection the run needs as the organization's service: \
             most often a personal connection to the repository or the registry."
                .to_owned(),
            vec![FailureAction::new(
                "check_environment",
                "Check the connections",
            )],
        );
    }

    // The Research project the build went to does not allow deployments
    // (Research DEV, 2026-11-23: "Deployment is not enabled for this
    // project" when the desk asked to build the first image). A setting of
    // that project, not a fault of the product or of Research's service.
    if research && has(text, &["deployment is not enabled"]) {
        return cause(
            "RESEARCH_DEPLOY_DISABLED",
            "The Research project this build went to does not allow deployments: turn on \
             Deployment in that project's settings in Constructor Research, or build into \
             another Research project."
                .to_owned(),
            vec![
                FailureAction::new("retry", retry_label),
                FailureAction::new("open_log", "Open the log"),
            ],
        );
    }

    // The network between Studio and Research failed (a refused or broken
    // connection, a request that could not be sent): asked again a few
    // times already, so a later try is the action. Before the cluster's
    // cause below, which "did not answer" would otherwise read as.
    if research
        && has(
            text,
            &[
                "constructor research could not be reached",
                "error sending request",
                "constructor research (",
            ],
        )
        && has(
            text,
            &[
                "could not be reached",
                "cannot be reached",
                "did not answer",
                "error sending request",
                "connection refused",
                "connection reset",
                "timed out",
            ],
        )
    {
        return cause(
            "RESEARCH_UNAVAILABLE",
            "Constructor Research could not be reached; try again.".to_owned(),
            vec![
                FailureAction::new("retry", retry_label),
                FailureAction::new("open_log", "Open the log"),
            ],
        );
    }

    // Research's own services refused while running (a desk's file storage
    // with "no healthy upstream", a gateway's 502/503/504): nothing in the
    // product or in Studio is wrong, and nothing here fixes it but time or
    // Research's team.
    // Studio asks each desk call again for minutes before it gives up, so
    // what reaches here kept failing. The step says where: a build's
    // `images` is the desk (its start, its files, the image builds).
    let at = match step {
        Some("images") => " while it put the product on the desk and built its images",
        Some(s) if !s.is_empty() => " in this step",
        _ => "",
    };
    let gateway = has(
        text,
        &[
            "no healthy upstream",
            "502 bad gateway",
            "503 service unavailable",
            "504 gateway timeout",
        ],
    ) && has(text, &["constructor research refused"]);
    let desk_down = has(
        text,
        &[
            "the desk did not start within",
            "file service did not start within",
        ],
    );
    let desk_busy = has(text, &["stayed in use by build"]);
    if research && (gateway || desk_down || desk_busy) {
        let what = if desk_busy {
            "Another Studio build kept the Research project's desk for hours, and this one \
             stopped waiting for it"
        } else if desk_down {
            "Constructor Research did not start the project's desk in time"
        } else {
            "Constructor Research's own service kept refusing (its gateway or the desk's file \
             storage answered 5xx)"
        };
        return cause(
            "RESEARCH_UNAVAILABLE",
            format!(
                "{what}{at}: nothing in the product is wrong. Build again in a while; if it \
                 keeps failing, tell the Research team the project and the desk the log names."
            ),
            vec![
                FailureAction::new("retry", retry_label),
                FailureAction::new("open_log", "Open the log"),
            ],
        );
    }

    if step == Some("start")
        || has(
            text,
            &[
                "CLUSTER_UNREACHABLE",
                "did not answer",
                "connection refused",
                "CLUSTER_CANNOT",
                "CLUSTER_NOT_BOOTSTRAPPED",
                "NAMESPACE_NOT_ASSIGNED",
                "CLUSTER_NAMESPACE_RIGHTS_MISSING",
            ],
        )
    {
        return cause(
            "CLUSTER_UNREACHABLE",
            "It never reached the cluster: the environment's cluster did not answer, or its \
             connection may not do what the run needs there."
                .to_owned(),
            vec![
                FailureAction::new("check_environment", "Check the environment"),
                FailureAction::new("retry", retry_label),
            ],
        );
    }

    if has(
        text,
        &[
            "CrashLoopBackOff",
            "restarted",
            "keeps crashing",
            "does not answer",
            "did not become ready",
        ],
    ) {
        return cause(
            "APP_CRASHED",
            "The application started and then stopped or did not answer: its log says why."
                .to_owned(),
            vec![
                FailureAction::new("open_log", "Open the log"),
                FailureAction::new("retry", retry_label),
            ],
        );
    }

    cause(
        "UNKNOWN",
        match of {
            Of::Build => "The build failed; its log says why.".to_owned(),
            Of::Deploy => "The deploy failed; its log says why.".to_owned(),
        },
        vec![
            FailureAction::new("open_log", "Open the log"),
            FailureAction::new("retry", retry_label),
        ],
    )
}

/// The first public address in a Research deploy's outcome
/// (`… runs in Constructor Research: https://a, https://b`).
pub fn public_url(outcome: &str) -> Option<String> {
    outcome
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '(' || c == ')')
        .find(|w| w.starts_with("https://") || w.starts_with("http://"))
        .map(|w| w.trim_end_matches(['.', ',']).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gear_that_did_not_build_is_named_with_open_gear_then_retry() {
        let c = explain(
            Of::Build,
            "generate failed\nerror: gear `billing` · help: the field `currency` is required\nwarning: x",
            Some("prepare"),
            false,
        );
        assert_eq!(c.code, "GEAR_BUILD_FAILED");
        assert_eq!(c.gear.as_deref(), Some("billing"));
        assert_eq!(c.actions[0].kind, "open_gear");
        assert_eq!(c.actions[0].gear.as_deref(), Some("billing"));
        assert_eq!(c.actions[1].kind, "retry");
        assert!(c.lines.iter().any(|l| l.contains("gear `billing`")));
        assert!(!c.lines.iter().any(|l| l.starts_with("warning")));

        let rust = explain(
            Of::Build,
            "error: could not compile `shop-api`",
            None,
            false,
        );
        assert_eq!(rust.gear.as_deref(), Some("shop-api"));
    }

    #[test]
    fn a_branch_the_repository_no_longer_has_is_named_as_such() {
        // Seen on Research DEV, 2026-11-18: the project's source named a merged branch.
        let c = explain(
            Of::Build,
            "the product's repository could not be cloned: git clone failed (exit status: 128): \
             Cloning into '/tmp/x/repo'...\nwarning: Could not find remote branch \
             AndrejK666/product-infra-gdl to clone.\nfatal: Remote branch \
             AndrejK666/product-infra-gdl not found in upstream origin",
            Some("prepare"),
            true,
        );
        assert_eq!(c.code, "SOURCE_REF_MISSING");
        assert_eq!(c.actions[0].kind, "open_sources");
        assert_eq!(c.actions[1].kind, "retry");
        // Seen next, on main: the description does not compose.
        let gbx = explain(
            Of::Build,
            "the generated workspace would link two copies of a platform crate, and would not \
             compile:\nwarning [GBX0714] repo/Cargo.lock:1: a gear built from source depends by \
             path on `cf-gears-toolkit`, which the build takes from crates.io at 0.13.1: two \
             copies of it will link",
            Some("prepare"),
            true,
        );
        assert_eq!(gbx.code, "PRODUCT_NOT_COMPOSED");
        assert!(
            gbx.summary.contains("cf-gears-toolkit") && gbx.summary.contains("Cargo.toml"),
            "{}",
            gbx.summary
        );
        assert_eq!(gbx.actions[0].kind, "open_log");
        // Research DEV, 2026-11-23: the chosen Research project allows no deployments.
        let off = explain(
            Of::Build,
            "Constructor Research refused building image gbx-api-gateway: Invalid parameters:              Deployment is not enabled for this project",
            Some("images"),
            true,
        );
        assert_eq!(off.code, "RESEARCH_DEPLOY_DISABLED");
        assert!(off.summary.contains("turn on"));
        // Seen last: Research's desk storage was down.
        let down = explain(
            Of::Build,
            "Constructor Research refused removing studio-build/research-1 from the desk: 503 \
             Service Unavailable: no healthy upstream",
            Some("images"),
            true,
        );
        assert_eq!(down.code, "RESEARCH_UNAVAILABLE");
        assert_eq!(down.actions[0].kind, "retry");
        assert!(down.summary.contains("on the desk"), "{}", down.summary);
        // And on 2026-11-19: a write of one file of thousands, then a desk
        // that did not start while the first build held it.
        for (text, says) in [
            (
                "Constructor Research refused writing studio-build/research-ea7ac5911378/.gearbox/\
                 out/frontend/i18n/fa.json to the desk: 502 Bad Gateway",
                "kept refusing",
            ),
            (
                "the desk did not start within 10 minutes (Research reports it stopped)",
                "did not start the project's desk",
            ),
            (
                "the desk's file service did not start within 10 minutes after it answered \
                 502/503 (Research reports it starting)",
                "did not start the project's desk",
            ),
            (
                "desk studio of this Research project stayed in use by build research-1 for 3 \
                 hours",
                "kept the Research project's desk",
            ),
        ] {
            let c = explain(Of::Build, text, Some("images"), true);
            assert_eq!(c.code, "RESEARCH_UNAVAILABLE", "{text}");
            assert!(c.summary.contains(says), "{}", c.summary);
        }
        // Only Research's own 5xx: a refusal of another kind is not this.
        let refused = explain(
            Of::Build,
            "Constructor Research refused removing x from the desk: Forbidden",
            Some("images"),
            true,
        );
        assert_ne!(refused.code, "RESEARCH_UNAVAILABLE");
        // A deploy is never about a branch.
        assert_ne!(
            explain(Of::Deploy, "unknown revision", None, false).code,
            "SOURCE_REF_MISSING"
        );
    }

    #[test]
    fn a_missing_secret_names_its_key_and_offers_to_provide_it() {
        let c = explain(
            Of::Deploy,
            "namespace shop-dev lacks what the chart reads, so its pods could not start: secret \
             shop-smtp (SMTP_PASSWORD) is read by the chart and nothing creates it",
            None,
            false,
        );
        assert_eq!(c.code, "SECRET_MISSING");
        assert_eq!(c.key.as_deref(), Some("SMTP_PASSWORD"));
        assert_eq!(c.actions[0].kind, "provide_secret");

        let k = explain(
            Of::Deploy,
            "pod a container b: CreateContainerConfigError: couldn't find key SMTP_PASSWORD in Secret shop/x",
            None,
            false,
        );
        assert_eq!(k.key.as_deref(), Some("SMTP_PASSWORD"));
    }

    #[test]
    fn a_quota_in_research_offers_other_hardware_and_the_organization() {
        let c = explain(
            Of::Deploy,
            "Research refused the service: GPU quota exceeded for project ml-team",
            None,
            true,
        );
        assert_eq!(c.code, "QUOTA_OR_HARDWARE_LIMIT");
        let kinds: Vec<_> = c.actions.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, ["choose_hardware", "ask_organization"]);
        // On a cluster there is no hardware to choose.
        let k = explain(Of::Deploy, "exceeded quota: compute-resources", None, false);
        assert_eq!(k.actions[0].kind, "ask_organization");
    }

    #[test]
    fn an_expired_research_sign_in_asks_to_sign_in_again() {
        let c = explain(
            Of::Deploy,
            "the Constructor Research connection cannot be used: invalid_grant",
            None,
            true,
        );
        assert_eq!(c.code, "RESEARCH_SIGN_IN_EXPIRED");
        assert_eq!(c.actions[0].kind, "sign_in");
        // A 401 means the sign-in only in Research.
        assert_eq!(
            explain(Of::Deploy, "HTTP 401 Unauthorized", None, true).code,
            "RESEARCH_SIGN_IN_EXPIRED"
        );
        assert_ne!(
            explain(Of::Deploy, "HTTP 401 Unauthorized", None, false).code,
            "RESEARCH_SIGN_IN_EXPIRED"
        );
    }

    #[test]
    fn a_build_that_never_started_points_at_the_environment() {
        let c = explain(
            Of::Build,
            "the Job could not be created",
            Some("start"),
            false,
        );
        assert_eq!(c.code, "CLUSTER_UNREACHABLE");
        assert_eq!(c.actions[0].kind, "check_environment");
        let p = explain(
            Of::Build,
            "REPOSITORY_CONNECTION_PERSONAL: the repository is reached through a personal connection",
            Some("start"),
            false,
        );
        assert_eq!(p.code, "CONNECTION_UNREADABLE");
    }

    #[test]
    fn pull_and_crash_and_anything_else() {
        assert_eq!(
            explain(
                Of::Deploy,
                "pod x container y: ImagePullBackOff",
                None,
                false
            )
            .code,
            "IMAGE_PULL_FAILED"
        );
        assert_eq!(
            explain(
                Of::Deploy,
                "pod x container y: CrashLoopBackOff, restarted 5 times",
                None,
                false
            )
            .code,
            "APP_CRASHED"
        );
        let u = explain(Of::Deploy, "helm said no", None, false);
        assert_eq!(u.code, "UNKNOWN");
        assert_eq!(u.lines, ["helm said no"]);
        assert_eq!(u.actions[0].kind, "open_log");
    }

    #[test]
    fn a_network_blip_on_the_way_to_research_is_research_unavailable_not_unknown() {
        // The stand, 2026-11-23: a poll of an image build that never left.
        for text in [
            "Constructor Research (the image's state) at dev-constructor.dev did not answer:              error sending request for url (https://dev-constructor.dev/api/platform-account/v1/images/x)",
            "Constructor Research could not be reached at dev-constructor.dev (the image's              state), asked again and again; try again in a while: error sending request",
        ] {
            let c = explain(Of::Build, text, Some("images"), true);
            assert_eq!(c.code, "RESEARCH_UNAVAILABLE", "{text}");
            assert_eq!(
                c.summary,
                "Constructor Research could not be reached; try again."
            );
            assert_eq!(c.actions[0].kind, "retry");
        }
        // A cluster build's own "did not answer" stays the cluster's.
        let cluster = explain(Of::Build, "the cluster did not answer: x", None, false);
        assert_eq!(cluster.code, "CLUSTER_UNREACHABLE");
    }

    #[test]
    fn a_research_outcome_gives_its_first_public_address() {
        assert_eq!(
            public_url(
                "shop-dev runs in Constructor Research: https://shop.research.example/app, https://b.example (note: x)"
            )
            .as_deref(),
            Some("https://shop.research.example/app")
        );
        assert_eq!(
            public_url("shop runs in Constructor Research: no public address"),
            None
        );
    }

    #[test]
    fn research_refusals_a_person_acts_on_are_told_apart() {
        use crate::connectors::sdk::research::{
            DEPLOYMENT_OWNER_ONLY, NEEDS_LICENCE, OWNER_ONLY, RUNNING_LIMIT,
        };
        let deploy = |text: String| explain(Of::Deploy, &text, None, true);
        // Research's own words for the running services limit name "the
        // project owner" too: the limit is the cause.
        let limit = deploy(format!(
            "Constructor Research refused starting service web: Running services limit reached \
             (3 of 3) for the project owner. Stop a running service or ask an administrator to \
             raise the limit; {RUNNING_LIMIT}"
        ));
        assert_eq!(limit.code, "RESEARCH_RUNNING_LIMIT");
        assert_eq!(limit.actions[0].kind, "retry");
        for text in [
            format!(
                "Constructor Research refused turning on the project's deployments in ML team \
                 (You are not owner of project): {DEPLOYMENT_OWNER_ONLY}"
            ),
            format!("Constructor Research refused removing the desk: x; {OWNER_ONLY}"),
        ] {
            let c = deploy(text);
            assert_eq!(c.code, "RESEARCH_NOT_PROJECT_OWNER");
            assert!(c.summary.contains("ask the project owner"), "{}", c.summary);
            assert_eq!(c.actions[0].kind, "check_environment");
        }
        // Without the licence Research says "Insufficient permission": not a
        // quota.
        let licence = deploy(format!(
            "Constructor Research refused the projects: Insufficient permission; {NEEDS_LICENCE}"
        ));
        assert_eq!(licence.code, "RESEARCH_LICENCE_MISSING");
        assert!(licence.summary.contains("Research.API"));
        assert_eq!(licence.actions[0].kind, "ask_organization");
        // Out of Research, "insufficient" is still a cluster's quota.
        assert_eq!(
            explain(Of::Deploy, "insufficient cpu", None, false).code,
            "QUOTA_OR_HARDWARE_LIMIT"
        );
    }
}
