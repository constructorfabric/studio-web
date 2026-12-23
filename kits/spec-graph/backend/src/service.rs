//! The external service, for the jobs that ask models: a run of it needs the
//! project as it is set here, so what is set and decided goes there first. A
//! deployment without it does everything else.
//!
//! The service used to keep all that itself. A project set up there before is
//! taken over once.

use reqwest::Method;
use serde_json::{Value, json};
use spec_graph_engine::rules::Decided;
use uuid::Uuid;

use crate::client::{CallHeaders, Client, UpstreamError};
use crate::store::{Settings, Store};

pub fn path(project: Uuid, rest: &str) -> String {
    format!("/v1/projects/{project}{rest}")
}

/// Where a proxied source's clone path begins in its URL.
const PROXY: &str = "/studio-git/";

impl Client {
    pub fn is_configured(&self) -> bool {
        self.missing().is_none()
    }

    async fn read(&self, path: &str) -> Result<Value, UpstreamError> {
        self.call(Method::GET, path, &[], None, &CallHeaders::default())
            .await
    }

    async fn put(&self, path: &str, body: &Value) -> Result<Value, UpstreamError> {
        self.call(Method::PUT, path, &[], Some(body), &CallHeaders::default())
            .await
    }

    /// Its version and what it can do; null while it does not answer.
    pub async fn info(&self) -> Value {
        if !self.is_configured() {
            return Value::Null;
        }
        self.read("/v1/info").await.unwrap_or_else(|error| {
            tracing::warn!(%error, "studio-spec-graph: the models' service does not answer");
            Value::Null
        })
    }

    /// What the service kept for a project set up there.
    pub async fn kept(&self, project: Uuid) -> Result<Option<(Settings, Decided)>, UpstreamError> {
        let there = match self.read(&path(project, "")).await {
            Ok(there) => there,
            Err(UpstreamError::Refused(404, _)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let profile = self.read(&path(project, "/profile")).await?;
        let rules = self.read(&path(project, "/rules")).await?;
        let labels = self.read(&path(project, "/labels")).await?;
        Ok(Some((settings(&there, &profile, &rules), decided(&labels))))
    }

    /// Brings the service up to what is set and decided here.
    pub async fn hand_over(
        &self,
        store: &Store,
        git_url: &str,
        project: Uuid,
        settings: &Settings,
    ) -> anyhow::Result<()> {
        let registration = json!({
            "tenant": project,
            "name": settings.source,
            "repository": {
                "url": format!("{git_url}{}", settings.clone_path),
                "ref": settings.branch,
            },
            "scope": settings.scope,
        });
        self.put(&path(project, ""), &registration).await?;
        self.put(&path(project, "/profile"), &settings.profile)
            .await?;
        let rules = json!({"rules": settings.rules});
        for decision in store.unsent(project).await? {
            let at = |what: &str| {
                let id = &decision.fingerprint;
                path(project, &format!("/findings/{id}/{what}"))
            };
            if let Some(label) = &decision.label {
                self.put(&at("label"), label).await?;
            }
            if let Some(dismissal) = &decision.dismissal {
                self.put(&at("dismissal"), dismissal).await?;
            }
            store.sent(project, &decision).await?;
        }
        // after the labels: they may be what lets a rule block
        self.put(&path(project, "/rules"), &rules).await?;
        Ok(())
    }
}

fn settings(there: &Value, profile: &Value, rules: &Value) -> Settings {
    let text = |at: &str| there.pointer(at).and_then(Value::as_str).unwrap_or("");
    let url = text("/repository/url").trim_end_matches('/');
    // `…/sources/{name}`; the name it was registered under for another URL
    let source = url.rsplit_once("/sources/").map(|(_, name)| name);
    let source = source.filter(|n| !n.is_empty() && !n.contains('/'));
    Settings {
        source: source.unwrap_or(text("/name")).to_owned(),
        clone_path: url
            .find(PROXY)
            .map_or_else(String::new, |i| url[i..].to_owned()),
        branch: text("/repository/ref").to_owned(),
        scope: text("/scope").to_owned(),
        profile: profile
            .get("overrides")
            .filter(|p| p.is_object())
            .cloned()
            .unwrap_or_else(|| json!({})),
        rules: rules
            .get("rules")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        trace: there.get("trace").filter(|t| t.is_object()).cloned(),
    }
}

/// The service's own decisions: it lists the repository's with them.
fn decided(there: &Value) -> Decided {
    fn own<T: serde::de::DeserializeOwned>(there: &Value, what: &str) -> Vec<(String, T)> {
        let all = there.get(what).and_then(Value::as_object);
        all.into_iter()
            .flatten()
            .filter(|(_, d)| d.get("from").and_then(Value::as_str) != Some("repository"))
            .filter_map(|(id, d)| Some((id.clone(), serde_json::from_value(d.clone()).ok()?)))
            .collect()
    }
    Decided {
        labels: own(there, "labels").into_iter().collect(),
        dismissed: own(there, "dismissed").into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_service_kept_is_read_as_it_is_set_here() {
        let there = json!({
            "project_id": "p", "tenant": "p", "name": "the shop",
            "repository": {
                "url": "http://gw/cf/studio-git/v1/workspaces/w/sources/shop", "ref": "develop",
            },
            "scope": "--docs-root docs --name shop .", "trace": {"mode": "none"},
        });
        let profile = json!({"profile": {}, "overrides": {"anchors": "github"}, "errors": []});
        let rules = json!({"rules": [{"rule": "id.unique", "enabled": false}]});
        let expected = Settings {
            source: "shop".into(),
            clone_path: "/studio-git/v1/workspaces/w/sources/shop".into(),
            branch: "develop".into(),
            scope: "--docs-root docs --name shop .".into(),
            profile: json!({"anchors": "github"}),
            rules: vec![json!({"rule": "id.unique", "enabled": false})],
            trace: Some(json!({"mode": "none"})),
        };
        assert_eq!(settings(&there, &profile, &rules), expected);
    }

    #[test]
    fn the_repositorys_decisions_stay_the_repositorys() {
        let label = |from: &str| json!({"fingerprint": "f", "rule": "r", "verdict": "not", "note": "", "by": null, "at": "x", "from": from});
        let there = json!({
            "labels": {"a": label("service"), "b": label("repository")},
            "dismissed": {"c": {"fingerprint": "c", "reason": "meant", "by": "u", "at": "x", "from": "service"}},
        });
        let decided = decided(&there);
        assert_eq!(decided.labels.keys().collect::<Vec<_>>(), ["a"]);
        assert_eq!(decided.dismissed["c"].reason, "meant");
    }
}
