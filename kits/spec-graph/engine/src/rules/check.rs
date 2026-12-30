//! A check of a repository at a commit.

use std::collections::HashSet;

use serde_json::Value;

use super::registry::CONFIG;
use super::{
    Decided, Evidence, Finding, Ground, Judgment, Outcome, Registry, Trace, Verdict, data,
    decisions, delta, judged, layers, links, structure, traceability,
};
use crate::datalog::Budget;
use crate::graph::{Edge, GraphView};
use crate::profile::Profile;
use crate::project::{Place, ProjectError, Projection, Repository, project_all};
use crate::text::first_chars;

/// Rules that hold a project to tracing every requirement by id. Where it
/// traces them partly so, they advise.
const TRACING: [&str; 4] = [
    "coverage.requirement-realized",
    "status.done-consistency",
    "coverage.step-implemented",
    "stale.superseded",
];

/// The part of a repository to check.
#[derive(Debug, Clone)]
pub enum Scope {
    /// The folders of gears, each with its `docs/`.
    Gears(Vec<String>),
    /// A project's documents in these folders, its code anywhere, but for the
    /// gears that keep their own documents.
    Documents {
        project: String,
        folders: Vec<String>,
        gears: Vec<String>,
    },
}

impl Scope {
    #[must_use]
    pub fn places(&self) -> Vec<Place> {
        match self {
            Self::Gears(folders) => folders.iter().map(|f| Place::gear(f)).collect(),
            Self::Documents {
                project,
                folders,
                gears,
            } => {
                let general = Place {
                    name: project.clone(),
                    folder: String::new(),
                    documents: folders.clone(),
                    others: gears.clone(),
                };
                let gears = gears.iter().map(|f| Place::gear(f));
                std::iter::once(general).chain(gears).collect()
            }
        }
    }
}

/// What a project keeps in Studio on top of what its repository says.
#[derive(Debug, Clone, Copy, Default)]
pub struct Settings<'a> {
    pub profile: Option<&'a Value>,
    /// Changes to rules: `{"rule", "gate"}` or `{"rule", "enabled"}`.
    pub rules: &'a [Value],
    /// What its people decided about findings.
    pub decided: Option<&'a Decided>,
    /// What a model answered where a rule could not.
    pub judgments: &'a [Judgment],
    /// How requirements are traced, over what the profile says.
    pub trace: Option<&'a str>,
    /// What each rule written as a program may use.
    pub budget: Budget,
}

#[derive(Debug)]
pub struct Check {
    /// By rule, then by subject.
    pub findings: Vec<Finding>,
    /// Every answer of the built-in rules, the passes too.
    pub verdicts: Vec<Verdict>,
    pub trace: Trace,
    pub profile: Profile,
    pub registry: Registry,
    /// The repository's and the project's decisions. `findings` holds the
    /// dismissed ones too ([`Decided::open`]).
    pub decided: Decided,
    pub graph: GraphView,
    /// What is wrong in the profile's or the rules' changes, and the rules
    /// that did not finish.
    pub problems: Vec<String>,
}

/// What a change brings.
#[derive(Debug)]
pub struct Comparison {
    pub new: Vec<Finding>,
    pub gone: Vec<Finding>,
    pub head: Check,
    /// The graph before the change.
    pub base: GraphView,
}

/// Checks a repository with the rules that need no model.
///
/// # Errors
/// A file cannot be read.
pub fn check(
    repository: &dyn Repository,
    scope: &Scope,
    settings: Settings<'_>,
) -> Result<Check, ProjectError> {
    let (registry, decided) = in_force(repository, settings)?;
    check_with(repository, scope, settings, registry, decided)
}

/// Checks a repository at two commits. The rules and the decisions are those
/// at `head`, so that changing a rule is not taken for changing a document.
///
/// # Errors
/// A file cannot be read.
pub fn compare(
    base: &dyn Repository,
    head: &dyn Repository,
    scope: &Scope,
    settings: Settings<'_>,
) -> Result<Comparison, ProjectError> {
    let (registry, decided) = in_force(head, settings)?;
    let before = check_with(base, scope, settings, registry.clone(), decided.clone())?;
    let head = check_with(head, scope, settings, registry, decided)?;
    let (new, gone) = delta(&before.findings, &head.findings);
    let own = |found: Vec<&Finding>| found.into_iter().cloned().collect();
    let (new, gone) = (own(new), own(gone));
    Ok(Comparison {
        new,
        gone,
        head,
        base: before.graph,
    })
}

fn in_force(
    repository: &dyn Repository,
    settings: Settings<'_>,
) -> Result<(Registry, Decided), ProjectError> {
    let decided = settings
        .decided
        .unwrap_or(&Decided::default())
        .with_repository(repository)?;
    let config = read(repository, CONFIG)?;
    Ok((
        Registry::new(config.as_deref(), settings.rules, &decided),
        decided,
    ))
}

/// The graph of each place of a scope, to be indexed in this order: a check's
/// graph is all of them in one.
///
/// The storage lets one place alone bring an edge, and two may have the same: a
/// gear inside another shares its code with it. What several have is the last
/// one's, the innermost. The outer one goes first and so lets go of what it
/// brought when it was indexed alone.
///
/// # Errors
/// A file cannot be read.
pub fn graphs(
    repository: &dyn Repository,
    scope: &Scope,
    settings: Settings<'_>,
) -> Result<Vec<(String, GraphView)>, ProjectError> {
    let parts = Parts::of(repository, scope, settings)?;
    let views = parts
        .projections
        .into_iter()
        .map(|p| Projection::view(vec![p]));
    let mut out: Vec<(Place, GraphView)> = parts.places.into_iter().zip(views).collect();
    out.sort_by_key(|(place, _)| place.folder.split('/').filter(|p| !p.is_empty()).count());
    for i in 0..out.len() {
        let (before, after) = out.split_at_mut(i + 1);
        let view = &mut before[i].1;
        let theirs: HashSet<EdgeId> = after
            .iter()
            .flat_map(|(_, v)| &v.edges)
            .map(edge_id)
            .collect();
        view.edges.retain(|e| !theirs.contains(&edge_id(e)));
    }
    let named = out.into_iter().map(|(place, view)| (place.name, view));
    Ok(named.collect())
}

type EdgeId<'e> = (&'e str, &'e str, &'e str, Option<&'e str>);

fn edge_id(e: &Edge) -> EdgeId<'_> {
    (&e.edge_type, &e.src, &e.dst, e.discriminator.as_deref())
}

/// A scope's places as they are projected.
struct Parts {
    places: Vec<Place>,
    projections: Vec<Projection>,
    profile: Profile,
    /// How requirements are traced: asked for, or as the profile says.
    trace: String,
    problems: Vec<String>,
}

impl Parts {
    fn of(
        repository: &dyn Repository,
        scope: &Scope,
        settings: Settings<'_>,
    ) -> Result<Self, ProjectError> {
        let places = scope.places();
        let root = match scope {
            Scope::Gears(_) => None,
            Scope::Documents { folders, .. } => folders.first().map(String::as_str),
        };
        let config = read(repository, CONFIG)?;
        let (profile, problems) = Profile::resolve(config.as_deref(), root, settings.profile);
        let asked = settings.trace.filter(|t| *t != "auto");
        let trace = asked.unwrap_or(&profile.trace).to_owned();
        Ok(Self {
            projections: project_all(repository, &places, &profile, trace != "none")?,
            places,
            profile,
            trace,
            problems,
        })
    }
}

fn check_with(
    repository: &dyn Repository,
    scope: &Scope,
    settings: Settings<'_>,
    registry: Registry,
    decided: Decided,
) -> Result<Check, ProjectError> {
    let project = match scope {
        Scope::Gears(_) => "",
        Scope::Documents { project, .. } => project,
    };
    let parts = Parts::of(repository, scope, settings)?;
    let (places, profile, asked) = (parts.places, parts.profile, parts.trace.as_str());
    let mut problems = parts.problems;
    problems.extend(registry.errors.iter().cloned());
    let graph = Projection::view(parts.projections);
    let names = places.into_iter().map(|p| p.name).collect();
    let ground = Ground::new(&graph, &profile, repository, names)?;
    let (mut verdicts, trace) = verdicts(&ground, asked, project)?;
    judged::apply(&mut verdicts, settings.judgments);

    let mut findings: Vec<Finding> = verdicts.iter().cloned().filter_map(Finding::of).collect();
    let mut facts = None;
    for rule in registry.data() {
        match data::run(&ground, rule, project, &mut facts, settings.budget) {
            Ok(found) => findings.extend(found),
            Err(e) => {
                let name = rule.get("rule").and_then(Value::as_str).unwrap_or("");
                problems.push(format!("{name}: {e}"));
            }
        }
    }
    findings.retain(|f| registry.enabled(&f.rule));
    for f in &mut findings {
        f.gate = registry.gate(&f.rule, f.gate);
    }
    findings.sort_by(|a, b| (&a.rule, &a.subject).cmp(&(&b.rule, &b.subject)));
    Ok(Check {
        findings,
        verdicts,
        trace,
        profile,
        registry,
        decided,
        graph,
        problems,
    })
}

/// A file's text; `None` when there is no such file.
pub(crate) fn read(
    repository: &dyn Repository,
    path: &str,
) -> Result<Option<String>, ProjectError> {
    match repository.read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ProjectError::Read {
            path: path.to_owned(),
            error,
        }),
    }
}

fn verdicts(
    g: &Ground<'_>,
    asked: &str,
    project: &str,
) -> Result<(Vec<Verdict>, Trace), ProjectError> {
    let layers = layers::Layers::of(g);
    let trace = layers.trace(asked, g.profile.thresholds.strict_share);
    let mut out = traceability::verdicts(g)?;
    out.extend(links::verdicts(g));
    out.extend(structure::verdicts(g, layers.typed));
    out.extend(decisions::verdicts(g)?);
    layers.apply(trace.mode == "none", project, &mut out);
    for v in &mut out {
        if v.outcome == Outcome::Fail {
            if trace.mode == "mixed" && TRACING.contains(&v.rule) && v.advice.is_none() {
                let why = "the project traces requirements partly by id (trace mode mixed)";
                v.advice = Some(why.to_owned());
            }
            for e in &mut v.evidence {
                quote(g, &v.subject, e);
            }
        } else if v.outcome == Outcome::Pass && v.evidence.is_empty() {
            // a check that looked at nothing has not passed
            v.outcome = Outcome::Unknown;
            v.reason = format!("PASS without evidence downgraded ({})", v.reason);
        }
    }
    out.sort_by(|a, b| (a.rule, &a.subject).cmp(&(b.rule, &b.subject)));
    Ok((out, trace))
}

/// Gives evidence that names only a line what stands there. A finding about a
/// whole document points at its first line and quotes nothing.
fn quote(g: &Ground<'_>, subject: &str, e: &mut Evidence) {
    let Some((line, _)) = e
        .lines
        .filter(|_| e.quote.as_ref().is_none_or(String::is_empty))
    else {
        return;
    };
    if line == 1 && subject == e.path {
        return;
    }
    let text = g.line(&e.path, line);
    let text = text.as_deref().map(str::trim).filter(|t| !t.is_empty());
    e.quote = text.map(|t| first_chars(t, 300).to_owned());
}
