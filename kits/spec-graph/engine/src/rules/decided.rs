//! What people decided about findings: whether one is real, and which to hide.
//!
//! A repository keeps its decisions in `.spec-quality/labels.json` and
//! `.spec-quality/dismissed.json`, a Studio project keeps its own. Where both
//! speak of one finding, the project's is in force.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::check::read;
use super::{Finding, SpecFinding};
use crate::project::{ProjectError, Repository};

const LABELS: &str = ".spec-quality/labels.json";
const DISMISSED: &str = ".spec-quality/dismissed.json";

/// Whether a finding is real.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Real,
    Not,
    #[default]
    Unsure,
}

/// Where a decision is kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Repository,
    /// The project in Studio.
    #[default]
    Service,
}

/// A person's answer about one finding; a rule's labels say how often it is
/// right ([`super::calibration`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub fingerprint: String,
    pub rule: String,
    #[serde(default)]
    pub verdict: Answer,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(skip_deserializing)]
    pub from: Origin,
}

/// A finding hidden while its fingerprint keeps appearing: a false positive,
/// or a difference that is meant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dismissal {
    pub fingerprint: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(skip_deserializing)]
    pub from: Origin,
}

/// What people decided about a finding, as it is shown with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decision {
    /// `confirmed` or `dismissed`.
    pub decision: &'static str,
    /// Why, in the person's words.
    pub reason: String,
    pub by: Option<String>,
    pub at: Option<String>,
    pub from: Origin,
}

/// The decisions in force, by fingerprint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Decided {
    pub labels: BTreeMap<String, Label>,
    pub dismissed: BTreeMap<String, Dismissal>,
}

impl Decided {
    /// The repository's decisions under the project's. An entry that cannot be
    /// read is left out.
    ///
    /// # Errors
    /// A file cannot be read.
    pub fn with_repository(&self, repository: &dyn Repository) -> Result<Self, ProjectError> {
        let mut out = Self::default();
        for mut l in entries::<Label>(repository, LABELS)? {
            l.from = Origin::Repository;
            out.labels.insert(l.fingerprint.clone(), l);
        }
        for mut d in entries::<Dismissal>(repository, DISMISSED)? {
            d.from = Origin::Repository;
            out.dismissed.insert(d.fingerprint.clone(), d);
        }
        out.labels.extend(self.labels.clone());
        out.dismissed.extend(self.dismissed.clone());
        Ok(out)
    }

    /// What was decided about a finding: dismissed, or said to be real.
    #[must_use]
    pub fn on(&self, fingerprint: &str) -> Option<Decision> {
        if let Some(d) = self.dismissed.get(fingerprint) {
            return Some(Decision {
                decision: "dismissed",
                reason: d.reason.clone(),
                by: d.by.clone(),
                at: d.at.clone(),
                from: d.from,
            });
        }
        let real = self.labels.get(fingerprint);
        real.filter(|l| l.verdict == Answer::Real)
            .map(|l| Decision {
                decision: "confirmed",
                reason: l.note.clone(),
                by: l.by.clone(),
                at: l.at.clone(),
                from: l.from,
            })
    }

    /// A finding with what was decided about it.
    #[must_use]
    pub fn marked(&self, finding: SpecFinding) -> SpecFinding {
        SpecFinding {
            decision: self.on(&finding.id),
            ..finding
        }
    }

    /// The findings nobody dismissed.
    #[must_use]
    pub fn open<'f>(&self, findings: &'f [Finding]) -> Vec<&'f Finding> {
        let dismissed = |f: &&Finding| self.dismissed.contains_key(&f.fingerprint);
        findings.iter().filter(|f| !dismissed(f)).collect()
    }
}

fn entries<T: DeserializeOwned>(
    repository: &dyn Repository,
    path: &str,
) -> Result<Vec<T>, ProjectError> {
    let text = read(repository, path)?.unwrap_or_default();
    let entries: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
    Ok(entries
        .into_iter()
        .filter_map(|e| serde_json::from_value(e).ok())
        .collect())
}
