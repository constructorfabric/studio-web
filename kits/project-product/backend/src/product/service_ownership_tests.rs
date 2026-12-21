//! A project's writes go only through a connection its organization owns
//! (`cpt-studio-constraint-connector-own-connections`): the rule is the
//! core's, answered here by a table behind the repository port; the
//! product's write paths ask it before they write.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;
use studio_kit_ports::connectors::{NotOwned, PLATFORM_ROOT_TENANT};
use studio_kit_ports::git_host::CreatedRepository;
use studio_kit_ports::reach::Reached;
use studio_kit_ports::repositories::{GearRepositorySource, Repositories, RepositoryAccess};
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::*;
use studio_kit_ports::catalog_graph::MemorySink;

const ROOT: Uuid = PLATFORM_ROOT_TENANT;
const ORG: Uuid = Uuid::from_u128(0x0a6);
const WS: Uuid = Uuid::from_u128(0x0b1);
const P1: Uuid = Uuid::from_u128(0x101);
const OTHER_ORG: Uuid = Uuid::from_u128(0x0a7);

/// Connections by the tenant holding each.
const C_ROOT: Uuid = Uuid::from_u128(0xc1);
const C_ORG: Uuid = Uuid::from_u128(0xc0);
const C_P1: Uuid = Uuid::from_u128(0xc3);
const C_OTHER: Uuid = Uuid::from_u128(0xc4);

/// The organization a tenant is in: root -> {ORG -> WS -> P1, OTHER_ORG}.
fn organization_of(tenant: Uuid) -> Uuid {
    if [P1, WS, ORG].contains(&tenant) {
        ORG
    } else {
        tenant
    }
}

fn held_by(connection: Uuid) -> Option<Uuid> {
    HashMap::from([
        (C_ROOT, ROOT),
        (C_ORG, ORG),
        (C_P1, P1),
        (C_OTHER, OTHER_ORG),
    ])
    .get(&connection)
    .copied()
}

/// The core's repository port, as far as the rule goes: a connection is
/// owned when its holder is in the proof's organization (the platform's,
/// for the platform). Nothing is reached past the rule: an allowed write
/// fails after it, "no repository host here", and never reaches a host.
struct Rule;

const NO_HOST: &str = "no repository host here";

#[async_trait::async_trait]
impl Repositories for Rule {
    async fn open(
        &self,
        _reached: &Reached,
        _tenant: Uuid,
        _connection_id: Option<Uuid>,
        _provider: &str,
        _repo: &str,
        _git_ref: Option<&str>,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>> {
        anyhow::bail!(NO_HOST)
    }

    fn public(
        &self,
        _provider: &str,
        _repo: &str,
        _git_ref: Option<&str>,
    ) -> anyhow::Result<Arc<dyn RepositoryAccess>> {
        anyhow::bail!(NO_HOST)
    }

    async fn create(
        &self,
        _reached: &Reached,
        _tenant: Uuid,
        _connection_id: Option<Uuid>,
        _provider: &str,
        _owner: Option<&str>,
        _is_org: bool,
        _name: &str,
        _private: bool,
    ) -> anyhow::Result<CreatedRepository> {
        anyhow::bail!(NO_HOST)
    }

    async fn ensure_owned(
        &self,
        reached: &Reached,
        _tenant: Uuid,
        connection_id: Option<Uuid>,
        _provider: &str,
    ) -> Result<(), NotOwned> {
        let organization = organization_of(reached.tenant());
        // The default connection is the root's: the case a project with no
        // connection of its own falls into.
        let holder = connection_id.map_or(Some(ROOT), held_by).unwrap_or(ROOT);
        if organization_of(holder) == organization {
            Ok(())
        } else {
            Err(NotOwned {
                holder,
                organization,
            })
        }
    }

    async fn locate(&self, _reached: &Reached, _from: Uuid, id: Uuid) -> Option<Uuid> {
        held_by(id)
    }

    async fn gear_repositories(
        &self,
        _reached: &Reached,
    ) -> anyhow::Result<Vec<GearRepositorySource>> {
        Ok(Vec::new())
    }

    async fn platform_gear_repositories(&self) -> anyhow::Result<Vec<GearRepositorySource>> {
        Ok(Vec::new())
    }
}

fn service() -> ProductService {
    let service = ProductService::new(Arc::new(MemorySink::default()));
    let hub = toolkit::client_hub::ClientHub::new();
    hub.register::<dyn Repositories>(Arc::new(Rule));
    service.set_hub(Arc::new(hub));
    service
}

/// The core's proof that the caller reaches `tenant`.
fn reached(tenant: Uuid) -> Reached {
    Reached::vouch(crate::org_scope::voucher(), &ctx(tenant), tenant).unwrap()
}

fn ctx(tenant: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(Uuid::from_u128(7))
        .subject_tenant_id(tenant)
        .build()
        .unwrap()
}

fn target(tenant: Uuid, connection: Uuid, repo: &str) -> RepositoryTarget {
    RepositoryTarget {
        tenant,
        connection_id: Some(connection),
        repo: repo.into(),
        base_branch: "main".into(),
    }
}

fn file() -> Vec<super::super::scaffold::ScaffoldFile> {
    vec![super::super::scaffold::ScaffoldFile {
        path: "gears/x/gear.toml".into(),
        content: String::new(),
    }]
}

/// The refusal, when the error is one.
fn refused(e: &anyhow::Error) -> Option<NotOwned> {
    e.downcast_ref::<NotOwned>().copied()
}

/// A project whose stored gear repository is reached through the
/// platform's connection -- recorded on the project, inherited from the
/// root -- has its scaffold and its product.gdl write refused, with whose
/// connection it was; the REST layer answers it 400 CONNECTION_NOT_OWNED.
#[tokio::test]
async fn a_scaffold_into_a_gear_repository_the_root_holds_is_refused() {
    let service = service();
    let ctx = reached(ORG);
    let project = P1.to_string();
    // Recorded before the rule existed: the record itself is not refused
    // here (the REST layer refuses it now), the writes through it are.
    service
        .set_project_repo(
            &ctx,
            &project,
            json!({
                "tenant": P1,
                "connection_id": C_ROOT,
                "repo": "acme/app-gears",
                "branch": "main",
            }),
        )
        .await
        .unwrap();

    let picked = service
        .scaffold_target(&ctx, &project, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(picked.origin, TargetOrigin::Project);
    let e = service
        .scaffold_into_target(&ctx, &picked.target, "x", &file(), false)
        .await
        .unwrap_err();
    let refusal = refused(&e).expect("refused for its connection");
    assert_eq!(refusal.holder, ROOT);
    assert_eq!(refusal.organization, ORG);
    assert!(e.to_string().contains("the platform's root"), "{e}");

    let problem = format!(
        "{:?}",
        super::super::rest::write_problem("scaffold failed", &e)
    );
    assert!(problem.contains("CONNECTION_NOT_OWNED"), "{problem}");

    // Where new gears go decides nothing about the product (ADR-0060 §1):
    // with no source, the project's description has nowhere to be written.
    let e = service
        .write_to_project_repo(&ctx, &project, None, &file(), "product", None)
        .await
        .unwrap_err();
    assert!(refused(&e).is_none(), "{e}");
    assert!(e.to_string().contains("no repository connected"), "{e}");
}

/// A project with no gear repository writes into its sources: one read
/// through the root's connection (or another organization's, or the root's
/// default) is refused; its own, its organization's are written.
#[tokio::test]
async fn a_scaffold_into_a_source_through_the_roots_connection_is_refused() {
    let service = service();
    let ctx = reached(ORG);
    // The project found the connection in its (inherited) catalogue: the read
    // starts from the project, the holder is the root.
    for (connection, holder) in [(C_ROOT, ROOT), (C_OTHER, OTHER_ORG)] {
        let e = service
            .scaffold_into_target(
                &ctx,
                &target(P1, connection, "acme/app"),
                "x",
                &file(),
                false,
            )
            .await
            .unwrap_err();
        assert_eq!(refused(&e).map(|r| r.holder), Some(holder), "{e}");
    }
    let default = RepositoryTarget {
        connection_id: None,
        ..target(P1, C_ROOT, "acme/app")
    };
    let e = service
        .scaffold_into_target(&ctx, &default, "x", &file(), false)
        .await
        .unwrap_err();
    assert_eq!(refused(&e).map(|r| r.holder), Some(ROOT));

    // Its own and its organization's pass the rule (and then find no
    // connector service here).
    for connection in [C_P1, C_ORG] {
        let e = service
            .scaffold_into_target(
                &ctx,
                &target(P1, connection, "acme/app"),
                "x",
                &file(),
                false,
            )
            .await
            .unwrap_err();
        assert!(refused(&e).is_none(), "{e}");
        assert!(e.to_string().contains(NO_HOST), "{e}");
    }
}

/// The organization's own gear repository, scaffolded into for a project,
/// is allowed; a repository is not created through the root's connection,
/// and nothing is recorded.
#[tokio::test]
async fn the_organizations_own_is_written_and_nothing_is_created_through_the_roots() {
    let service = service();
    let ctx = reached(ORG);
    let e = service
        .scaffold_into_target(&ctx, &target(ORG, C_ORG, "acme/gears"), "x", &file(), false)
        .await
        .unwrap_err();
    assert!(refused(&e).is_none(), "{e}");

    let project = P1.to_string();
    let e = service
        .create_project_repo(
            &ctx,
            &project,
            P1,
            Some(C_ROOT),
            None,
            false,
            "app-gears",
            true,
        )
        .await
        .unwrap_err();
    assert_eq!(refused(&e).map(|r| r.holder), Some(ROOT));
    assert!(
        service
            .get_project_repo(&ctx, &project)
            .await
            .unwrap()
            .is_none()
    );
}

/// The platform, acting for itself in the root, writes its own repository
/// through the root's connection (publish); a Declare for a project through
/// it is refused.
#[tokio::test]
async fn the_root_writes_its_own_repository_with_its_own_connection() {
    let service = service();
    let text = super::super::port::PullRequestText {
        message: "m".into(),
        title: "t".into(),
        body: "b".into(),
    };
    let platform = target(ROOT, C_ROOT, "platform/gears");
    let e = service
        .write_to_repository(&reached(ROOT), &platform, "publish/x", &file(), &text)
        .await
        .unwrap_err();
    assert!(refused(&e).is_none(), "{e}");

    let e = service
        .write_to_repository(
            &reached(P1),
            &target(P1, C_ROOT, "acme/app"),
            "declare/x",
            &file(),
            &text,
        )
        .await
        .unwrap_err();
    assert_eq!(refused(&e).map(|r| r.holder), Some(ROOT));
}
