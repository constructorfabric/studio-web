//! Who may use what this gear forwards to Insight.
//!
//! Every call reaches Insight with the installation's own token, and Insight's
//! warehouse is the installation's, not an organization's. So what a route
//! forwards is decided here, by who the caller is:
//!
//! * `POST /query` (any statement) and the `pull`/`push` passthrough are a
//!   platform administrator's, and the passthrough forwards only to the
//!   resources the deployment lists, as plain relative paths.
//! * The component routes answer a platform administrator for any repository,
//!   and anybody else for a repository of a project they can read, named by
//!   `project_id`.
//! * The People figures answer a holder of `people.view` in the organization,
//!   for the git accounts its active members confirmed.

use std::collections::BTreeSet;
use std::sync::Arc;

use toolkit::client_hub::{ClientHub, ClientScope};
use toolkit_canonical_errors::CanonicalError;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use studio_kit_ports::org::{
    AliasResolver, IDENTITY_INSTANCE_ID, OrgAuthority, OrganizationRoster,
};
use studio_kit_ports::project::SourceCheckouts;

use crate::rest::InsightApiError;

/// The reason a refusal carries when only a platform administrator may.
pub const PLATFORM_ADMIN_REQUIRED: &str = "PLATFORM_ADMIN_REQUIRED";
/// The reason a refusal carries when the caller may not see the
/// organization's people.
pub const PEOPLE_VIEW_REQUIRED: &str = "PEOPLE_VIEW_REQUIRED";
/// The member privilege the People page is read with.
const PEOPLE_VIEW: &str = "people.view";
/// The alias kinds a git account is confirmed under.
const GIT_KINDS: [&str; 3] = ["github", "gitlab", "bitbucket"];
/// The longest resource the passthrough forwards to.
const RESOURCE_MAX: usize = 256;

/// The access decisions, carried in the router.
#[derive(Clone)]
pub struct Access {
    hub: Arc<ClientHub>,
    passthrough: Arc<Vec<String>>,
}

impl Access {
    pub fn new(hub: Arc<ClientHub>, passthrough: Vec<String>) -> Self {
        Self {
            hub,
            passthrough: Arc::new(passthrough),
        }
    }

    fn scope() -> ClientScope {
        ClientScope::gts_id(IDENTITY_INSTANCE_ID)
    }

    /// Is the caller a platform administrator? Nobody is without the core's
    /// studio-user to say so.
    pub async fn is_platform_admin(&self, ctx: &SecurityContext) -> bool {
        match self.hub.get_scoped::<dyn OrgAuthority>(&Self::scope()) {
            Ok(authority) => authority.may_administer_platform(ctx).await,
            Err(_) => false,
        }
    }

    /// Refused unless the caller is a platform administrator.
    pub async fn require_platform_admin(
        &self,
        ctx: &SecurityContext,
    ) -> Result<(), CanonicalError> {
        if self.is_platform_admin(ctx).await {
            Ok(())
        } else {
            Err(InsightApiError::permission_denied()
                .with_reason(PLATFORM_ADMIN_REQUIRED)
                .create())
        }
    }

    /// The resource `raw` as the passthrough forwards it: a plain relative
    /// path on the deployment's list. Refused otherwise, and for anybody but
    /// a platform administrator.
    pub async fn passthrough(
        &self,
        ctx: &SecurityContext,
        raw: &str,
    ) -> Result<String, CanonicalError> {
        self.require_platform_admin(ctx).await?;
        allowed_resource(raw, &self.passthrough).ok_or_else(|| {
            InsightApiError::invalid_argument()
                .with_field_violation(
                    "resource",
                    "not a resource this deployment forwards to Insight".to_owned(),
                    "INVALID",
                )
                .create()
        })
    }

    /// May the caller read Insight's figures for `repository`? A platform
    /// administrator may for any; anybody else for an `owner/name` that is
    /// a source of `project`, read as the caller.
    pub async fn require_repository(
        &self,
        ctx: &SecurityContext,
        project: Option<Uuid>,
        repository: &str,
    ) -> Result<(), CanonicalError> {
        if self.is_platform_admin(ctx).await {
            return Ok(());
        }
        let Some(project) = project else {
            return Err(InsightApiError::permission_denied()
                .with_reason(PLATFORM_ADMIN_REQUIRED)
                .create());
        };
        let sources = match self.hub.get::<dyn SourceCheckouts>() {
            Ok(port) => port.sources(ctx, project).await.ok().flatten(),
            Err(_) => None,
        };
        let paths: Vec<String> = sources
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.full_path)
            .collect();
        if repository_in(repository, &paths) {
            Ok(())
        } else {
            Err(InsightApiError::not_found(format!(
                "project {project} has no repository {repository} for this caller"
            ))
            .with_resource(repository.to_owned())
            .create())
        }
    }

    /// The git accounts of `requested` that `org`'s active members
    /// confirmed, for a caller who may see the organization's people.
    pub async fn member_logins(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        requested: &[String],
    ) -> Result<Vec<String>, CanonicalError> {
        let scope = Self::scope();
        let may = match self.hub.get_scoped::<dyn OrgAuthority>(&scope) {
            Ok(authority) => authority.may_use(ctx, org, PEOPLE_VIEW).await,
            Err(_) => false,
        };
        if !may {
            return Err(InsightApiError::permission_denied()
                .with_reason(PEOPLE_VIEW_REQUIRED)
                .create());
        }
        let (Ok(roster), Ok(aliases)) = (
            self.hub.get_scoped::<dyn OrganizationRoster>(&scope),
            self.hub.get_scoped::<dyn AliasResolver>(&scope),
        ) else {
            return Err(CanonicalError::service_unavailable()
                .with_detail("the organization's members cannot be read in this deployment")
                .create());
        };
        // The core's proof that the caller reaches the organization: the
        // roster and the aliases answer within it.
        let reached = match studio_kit_ports::reach::reach(&self.hub, ctx, org).await {
            Ok(reached) => reached,
            Err(studio_kit_ports::reach::NotReached::Refused(_)) => {
                return Err(InsightApiError::permission_denied()
                    .with_reason(PEOPLE_VIEW_REQUIRED)
                    .create());
            }
            Err(studio_kit_ports::reach::NotReached::Unavailable(why)) => {
                return Err(CanonicalError::service_unavailable()
                    .with_detail(why)
                    .create());
            }
        };
        let unreadable = |e: anyhow::Error| CanonicalError::internal(format!("{e:#}")).create();
        let members: Vec<String> = roster
            .active_members(&reached)
            .await
            .map_err(unreadable)?
            .into_iter()
            .map(|m| m.person)
            .collect();
        let mut held = BTreeSet::new();
        for kind in GIT_KINDS {
            let by_person = aliases
                .confirmed_identities(&reached, kind, &members)
                .await
                .map_err(unreadable)?;
            held.extend(by_person.into_values().flatten());
        }
        Ok(held_logins(requested, &held))
    }
}

/// `raw` as a plain relative resource: `/`-separated segments of letters,
/// digits, `.`, `_` and `-`, none empty, `.` or `..`. Anything else -- a
/// query, a fragment, an escape, a backslash, a step up -- is `None`.
pub fn plain_resource(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > RESOURCE_MAX {
        return None;
    }
    let plain = raw.split('/').all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    });
    plain.then(|| raw.to_owned())
}

/// `raw` as the passthrough forwards it: plain, and one of `allowed` or
/// under one.
pub fn allowed_resource(raw: &str, allowed: &[String]) -> Option<String> {
    let resource = plain_resource(raw.trim().trim_matches('/'))?;
    allowed
        .iter()
        .any(|a| resource == *a || resource.starts_with(&format!("{a}/")))
        .then_some(resource)
}

/// Is `repository` (`owner/name`) one of `sources`, in any case? A bare name
/// matches a repository of that name anywhere, so it is never one.
pub fn repository_in(repository: &str, sources: &[String]) -> bool {
    let wanted = repository.trim().trim_matches('/').to_lowercase();
    if !wanted.contains('/') {
        return false;
    }
    sources.iter().any(|s| {
        let s = s.trim().trim_matches('/').to_lowercase();
        s.strip_suffix(".git").unwrap_or(&s) == wanted
    })
}

/// The logins of `requested` that are among `held`, folded to lower case,
/// each once, in order.
pub fn held_logins(requested: &[String], held: &BTreeSet<String>) -> Vec<String> {
    let held: BTreeSet<String> = held.iter().map(|h| h.trim().to_lowercase()).collect();
    let wanted: BTreeSet<String> = requested
        .iter()
        .map(|r| r.trim().to_lowercase())
        .filter(|r| held.contains(r))
        .collect();
    wanted.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_relative_resource_is_forwarded() {
        for plain in ["reports", "reports/42", "v2/metrics.json", "a_b-c"] {
            assert_eq!(plain_resource(plain).as_deref(), Some(plain), "{plain}");
        }
        for trick in [
            "",
            "..",
            "reports/../sql/query",
            "./reports",
            "reports//42",
            "reports?x=1",
            "reports#top",
            "reports%2F..",
            "reports\\..",
            "https://elsewhere.example/x",
            "reports 1",
        ] {
            assert_eq!(plain_resource(trick), None, "{trick}");
        }
        assert_eq!(plain_resource(&"a".repeat(RESOURCE_MAX + 1)), None);
    }

    #[test]
    fn the_passthrough_forwards_only_to_listed_resources() {
        let allowed = vec!["reports".to_owned()];
        assert_eq!(
            allowed_resource("/reports/42", &allowed).as_deref(),
            Some("reports/42")
        );
        assert_eq!(
            allowed_resource("reports", &allowed).as_deref(),
            Some("reports")
        );
        for refused in [
            "reportsx",
            "sql/query",
            "reports/../sql/query",
            "reports?sql=1",
        ] {
            assert_eq!(allowed_resource(refused, &allowed), None, "{refused}");
        }
        assert_eq!(allowed_resource("reports", &[]), None);
    }

    #[test]
    fn a_repository_is_a_projects_only_by_owner_and_name() {
        let sources = vec!["Acme/Shop".to_owned(), "acme/api.git".to_owned()];
        assert!(repository_in("acme/shop", &sources));
        assert!(repository_in(" ACME/SHOP ", &sources));
        assert!(repository_in("acme/api", &sources));
        assert!(!repository_in("shop", &sources));
        assert!(!repository_in("other/shop", &sources));
        assert!(!repository_in("acme/shop", &[]));
    }

    #[test]
    fn only_the_members_confirmed_logins_are_asked_about() {
        let held: BTreeSet<String> = ["Ann".to_owned(), "bob".to_owned()].into();
        let requested = vec![
            "ann".to_owned(),
            "BOB".to_owned(),
            "mallory".to_owned(),
            "ann".to_owned(),
        ];
        assert_eq!(held_logins(&requested, &held), ["ann", "bob"]);
        assert!(held_logins(&requested, &BTreeSet::new()).is_empty());
    }
}
