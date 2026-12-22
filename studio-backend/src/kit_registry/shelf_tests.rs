use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use super::*;
use crate::kit_registry::installed::{
    InstalledDocument, InstalledKit, InstalledStore, KitAuthority, KitInstaller, Refusal,
};
use crate::kit_registry::manifest::STRATEGY_CONTRACTS;
use crate::kit_registry::service::{builtin_catalogue, official_catalogue};
use crate::kit_registry::testing::{
    FakeKitSet, KitSetReset, NOTES, SHELF_ONE, fake_kits, use_kit_set,
};

const ORG: Uuid = Uuid::from_u128(0xc31d);
const OTHER_ORG: Uuid = Uuid::from_u128(0xc31e);
const PROJECT: Uuid = Uuid::from_u128(0x9a0e);
const ADMIN: Uuid = Uuid::from_u128(0x0a);
const MEMBER: Uuid = Uuid::from_u128(0x3e);
const CONNECTION: Uuid = Uuid::from_u128(0xc0);
const PLATFORM_ADMIN: Uuid = Uuid::from_u128(0x0b);

#[derive(Default)]
struct Memory {
    docs: Mutex<HashMap<Uuid, InstalledDocument>>,
}

#[async_trait]
impl InstalledStore for Memory {
    async fn read(&self, _: &SecurityContext, tenant: Uuid) -> anyhow::Result<InstalledDocument> {
        Ok(self
            .docs
            .lock()
            .unwrap()
            .get(&tenant)
            .cloned()
            .unwrap_or_default())
    }

    async fn update(
        &self,
        tenant: Uuid,
        change: &mut (
                 dyn for<'d> FnMut(
            &'d mut InstalledDocument,
        ) -> Result<Option<InstalledKit>, Refusal>
                     + Send
             ),
    ) -> Result<Option<InstalledKit>, Refusal> {
        let mut docs = self.docs.lock().unwrap();
        let mut doc = docs.get(&tenant).cloned().unwrap_or_default();
        let answer = change(&mut doc)?;
        docs.insert(tenant, doc);
        Ok(answer)
    }

    async fn organization_of(&self, _: &SecurityContext, tenant: Uuid) -> Uuid {
        if tenant == PROJECT { ORG } else { tenant }
    }

    async fn is_project(&self, _: &SecurityContext, tenant: Uuid) -> bool {
        tenant == PROJECT
    }

    async fn organizations(&self) -> anyhow::Result<Vec<Uuid>> {
        let mut orgs: Vec<Uuid> = self
            .docs
            .lock()
            .unwrap()
            .keys()
            .copied()
            .filter(|t| *t != PLATFORM_TENANT && *t != PROJECT)
            .collect();
        orgs.sort();
        Ok(orgs)
    }
}

struct Admins;

#[async_trait]
impl KitAuthority for Admins {
    async fn is_platform_admin(&self, ctx: &SecurityContext) -> bool {
        ctx.subject_id() == PLATFORM_ADMIN
    }
    async fn may_manage(&self, ctx: &SecurityContext, org: Uuid) -> bool {
        ctx.subject_id() == ADMIN && (org == ORG || org == OTHER_ORG)
    }
}

/// A repository that answers one manifest, pinned to whatever commit the
/// test sets.
struct Repo {
    body: Mutex<String>,
    commit: Mutex<String>,
}

#[async_trait]
impl KitSourceReader for Repo {
    async fn fetch(
        &self,
        _: &SecurityContext,
        _: Uuid,
        _: &SourceInput,
    ) -> Result<Fetched, Refusal> {
        Ok(Fetched {
            provider: "github".into(),
            commit: self.commit.lock().unwrap().clone(),
            file: KIT_JSON,
            body: self.body.lock().unwrap().clone(),
            repository_url: "https://github.com/acme/kits".into(),
        })
    }
}

fn manifest(slug: &str) -> String {
    format!(
        r#"{{"slug": "{slug}", "name": "Ops", "levels": ["organization", "project"],
            "screens": [{{"kind": "tab", "level": "project", "label": "Runbooks"}}]}}"#
    )
}

const C1: &str = "1111111111111111111111111111111111111111";
const C2: &str = "2222222222222222222222222222222222222222";

fn setup(slug: &str) -> (KitInstaller, Arc<Repo>) {
    let mut library = builtin_catalogue();
    library.extend(official_catalogue());
    let repo = Arc::new(Repo {
        body: Mutex::new(manifest(slug)),
        commit: Mutex::new(C1.into()),
    });
    let installer = KitInstaller::new(library, Arc::new(Memory::default()), Arc::new(Admins))
        .with_reader(repo.clone());
    (installer, repo)
}

fn caller(subject: Uuid, home: Uuid) -> SecurityContext {
    SecurityContext::builder()
        .subject_id(subject)
        .subject_type("user")
        .subject_tenant_id(home)
        .token_scopes(vec!["studio".into()])
        .build()
        .unwrap()
}

fn source() -> SourceInput {
    SourceInput {
        connection_id: CONNECTION,
        repository: "acme/kits".into(),
        path: "/ops/".into(),
        git_ref: Some("main".into()),
        slug: None,
    }
}

#[tokio::test]
async fn an_organization_adds_a_kit_from_its_repository_and_installs_it() {
    let (installer, _) = setup("ops");
    let admin = caller(ADMIN, ORG);
    let added = installer
        .add_shelf_kit(&admin, ORG, source())
        .await
        .unwrap();
    assert_eq!(added.kit.shelf, "organization");
    assert_eq!(added.kit.default_version, C1, "pinned to the commit read");
    assert_eq!(added.kit.manifest_path, "ops/kit.json");
    assert_eq!(added.origin.repository, "acme/kits");
    assert_eq!(added.origin.path, "ops");
    assert_eq!(added.origin.commit, C1);

    // Visible to the organization only.
    let member = caller(MEMBER, ORG);
    assert_eq!(installer.shelf(&member, ORG).await.unwrap().len(), 1);
    assert!(
        installer
            .shelf(&member, OTHER_ORG)
            .await
            .unwrap()
            .is_empty()
    );

    // Installed like any kit, at its pin.
    let kit = installer
        .install_for_organization(&admin, ORG, "ops", None)
        .await
        .unwrap();
    assert_eq!(
        (kit.version.as_str(), kit.shelf.as_str()),
        (C1, "organization")
    );
    let installed = installer.installed(&member, ORG).await.unwrap();
    assert!(installed.effective.iter().any(|k| k.kit_slug == "ops"));
    // Another commit than the pin is the shelf's to move.
    assert!(matches!(
        installer
            .install_for_organization(&admin, ORG, "ops", Some(C2))
            .await,
        Err(Refusal::Invalid(_))
    ));
    // And for a project of the organization.
    installer
        .install_for_project(&admin, PROJECT, "ops", None)
        .await
        .unwrap();

    // Another organization does not have it.
    let other = caller(ADMIN, OTHER_ORG);
    assert!(matches!(
        installer
            .install_for_organization(&other, OTHER_ORG, "ops", None)
            .await,
        Err(Refusal::NotFound(..))
    ));
}

#[tokio::test]
async fn only_kit_administrators_change_the_shelf() {
    let (installer, _) = setup("ops");
    let member = caller(MEMBER, ORG);
    assert!(matches!(
        installer.add_shelf_kit(&member, ORG, source()).await,
        Err(Refusal::Forbidden(_))
    ));
    assert!(matches!(
        installer.preview_shelf_kit(&member, ORG, source()).await,
        Err(Refusal::Forbidden(_))
    ));
}

#[tokio::test]
async fn a_preview_keeps_nothing() {
    let (installer, _) = setup("ops");
    let admin = caller(ADMIN, ORG);
    let kit = installer
        .preview_shelf_kit(&admin, ORG, source())
        .await
        .unwrap();
    assert_eq!(kit.kit.slug, "ops");
    assert!(installer.shelf(&admin, ORG).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_shelf_kit_may_not_shadow_the_library() {
    let _kits = fake_kits();
    let (installer, _) = setup(SHELF_ONE);
    let admin = caller(ADMIN, ORG);
    assert!(matches!(
        installer.add_shelf_kit(&admin, ORG, source()).await,
        Err(Refusal::SlugTaken(slug)) if slug == SHELF_ONE
    ));
}

#[tokio::test]
async fn refresh_re_pins_and_an_installed_kit_stays_on_the_shelf() {
    let (installer, repo) = setup("ops");
    let admin = caller(ADMIN, ORG);
    installer
        .add_shelf_kit(&admin, ORG, source())
        .await
        .unwrap();
    installer
        .install_for_organization(&admin, ORG, "ops", None)
        .await
        .unwrap();

    *repo.commit.lock().unwrap() = C2.into();
    let fresh = installer
        .refresh_shelf_kit(&admin, ORG, "ops")
        .await
        .unwrap();
    assert_eq!(fresh.kit.default_version, C2);
    assert!(fresh.origin.refreshed_at.is_some());
    // The installation keeps the commit it was installed at.
    let installed = installer.installed(&admin, ORG).await.unwrap();
    assert_eq!(installed.organization[0].version, C1);

    assert!(matches!(
        installer.remove_shelf_kit(&admin, ORG, "ops").await,
        Err(Refusal::KitInstalled(_))
    ));
    installer
        .uninstall_for_organization(&admin, ORG, "ops")
        .await
        .unwrap();
    installer
        .remove_shelf_kit(&admin, ORG, "ops")
        .await
        .unwrap();
    assert!(installer.shelf(&admin, ORG).await.unwrap().is_empty());
    assert!(matches!(
        installer.remove_shelf_kit(&admin, ORG, "ops").await,
        Err(Refusal::NotFound(..))
    ));
}

#[test]
fn a_source_is_checked_before_anything_is_read() {
    let bad = |repository: &str, path: &str, git_ref: Option<&str>| {
        normalize_input(SourceInput {
            connection_id: CONNECTION,
            repository: repository.into(),
            path: path.into(),
            git_ref: git_ref.map(str::to_owned),
            slug: None,
        })
        .is_err()
    };
    assert!(!bad("acme/kits", "", None));
    assert!(!bad("group/sub/kits", "a/b", Some("v1.2")));
    assert!(bad("kits", "", None));
    assert!(bad("acme/../x", "", None));
    assert!(bad("acme/kits", "../etc", None));
    assert!(bad("acme/kits", "", Some("--upload-pack")));
}

#[tokio::test]
async fn refreshing_the_shelf_keeps_the_installed_manifest_until_upgrade() {
    let (installer, repo) = setup("ops");
    let admin = caller(ADMIN, ORG);
    let mut first: serde_json::Value = serde_json::from_str(&manifest("ops")).unwrap();
    first["inbox"] = serde_json::json!([{
        "id": "waiting", "label": "Waiting", "query": {"type": "project"}
    }]);
    first["model"] = serde_json::json!({"types": [{"name": "runbook"}]});
    *repo.body.lock().unwrap() = first.to_string();
    installer
        .add_shelf_kit(&admin, ORG, source())
        .await
        .unwrap();
    installer
        .install_for_organization(&admin, ORG, "ops", None)
        .await
        .unwrap();

    *repo.commit.lock().unwrap() = C2.into();
    *repo.body.lock().unwrap() = manifest("ops");
    installer
        .refresh_shelf_kit(&admin, ORG, "ops")
        .await
        .unwrap();
    let sources = installer.inbox_sources(&admin, ORG).await.unwrap();
    let source = sources.iter().find(|s| s.kit_slug == "ops").unwrap();
    assert_eq!(source.kit_version, C1);
    assert_eq!(source.source.id, "waiting");
    let kit = installer.kit_for(ORG, "ops").await.unwrap();
    assert!(matches!(
        installer.model_of(ORG, &kit, C1).await.unwrap(),
        crate::kit_registry::models::KitModel::Overlay(_)
    ));

    installer
        .install_for_organization(&admin, ORG, "ops", None)
        .await
        .unwrap();
    assert!(
        installer
            .inbox_sources(&admin, ORG)
            .await
            .unwrap()
            .iter()
            .all(|s| s.kit_slug != "ops")
    );
    assert!(matches!(
        installer.model_of(ORG, &kit, C2).await.unwrap(),
        crate::kit_registry::models::KitModel::Nothing
    ));
}

/// The pipeline kit whose gear matches run a service strategy: a built-in
/// kit an organization asks for, its strategy run by a service.
const PIPELINE: &str = "fx-match";

/// A base kit whose strategy Studio runs itself, with no service.
const MAPPING: &str = "fx-map";

const MAPPING_JSON: &str = r#"{
  "manifest_version": "1",
  "slug": "fx-map",
  "version": "0.1.0",
  "name": "Map",
  "description": "A fixture kit whose assembly strategy Studio runs itself.",
  "publisher": "Fixture",
  "levels": ["organization", "project"],
  "assembly_strategy": { "id": "fx_map", "name": "Map", "description": "Maps what is asked to what exists." }
}"#;

/// The standard Studio edition with [`MAPPING`] by default and
/// [`PIPELINE`] as an option.
const STUDIO_WITH_STRATEGIES: &str = r#"{
  "edition": "studio",
  "kits": {
    "required": [],
    "default": ["fx-notes", "fx-board", "fx-shared", "fx-guard", "fx-docs", "fx-map"],
    "optional": ["fx-tools", "fx-deal", "fx-match"]
  }
}"#;

/// The standard fake kits with [`PIPELINE`] and [`MAPPING`]. The pipeline's
/// `kit.json` names the contract Studio speaks, [`STRATEGY_CONTRACTS`].
static STRATEGY_KITS: LazyLock<FakeKitSet> = LazyLock::new(|| {
    let pipeline: &'static str = Box::leak(
        format!(
            r#"{{
  "manifest_version": "1",
  "slug": "fx-match",
  "version": "0.1.0",
  "name": "Match",
  "description": "A fixture kit whose gear matches run a service strategy.",
  "publisher": "Fixture",
  "levels": ["organization", "project"],
  "assembly_strategy": {{ "id": "fx_match", "name": "Match", "service": {{ "contract": "{}" }} }}
}}"#,
            STRATEGY_CONTRACTS[0]
        )
        .into_boxed_str(),
    );
    let standard = FakeKitSet::standard();
    let mut manifests: Vec<&'static str> = standard.index.iter().map(|(_, body)| *body).collect();
    manifests.extend([pipeline, MAPPING_JSON]);
    let editions: Vec<(&'static str, &'static str)> = standard
        .editions
        .iter()
        .map(|&(edition, body)| {
            if edition == crate::composition::EDITION_STUDIO {
                (edition, STUDIO_WITH_STRATEGIES)
            } else {
                (edition, body)
            }
        })
        .collect();
    FakeKitSet::new(&manifests, &standard.gears, &editions)
        .with_official(standard.official, standard.official_copies)
});

fn strategy_kits() -> KitSetReset {
    use_kit_set(&STRATEGY_KITS)
}

/// An organization's kit whose strategy a service runs, speaking the
/// contract Studio speaks, `requires` as given.
fn service_strategy_kit(requires: &str) -> String {
    format!(
        r#"{{"slug": "acme-matcher", "name": "Acme",
        "levels": ["organization", "project"]{requires},
        "assembly_strategy": {{"id": "acme_matcher", "name": "Acme matcher",
            "service": {{"contract": "{}"}}}}}}"#,
        STRATEGY_CONTRACTS[0]
    )
}

/// ADR-0074, amendment: an organization's own kit provides an assembly
/// strategy run by a service; the shelf checks the section when the kit is
/// added, and the strategies read where the kit applies include it.
#[tokio::test]
async fn an_organization_kit_provides_a_service_strategy() {
    use crate::kit_registry::port::KitPresence;
    let _kits = strategy_kits();
    let (installer, repo) = setup("acme-matcher");
    let admin = caller(ADMIN, ORG);
    // Without requiring the pipeline kit the section does not check.
    *repo.body.lock().unwrap() = service_strategy_kit("");
    assert!(
        installer
            .add_shelf_kit(&admin, ORG, source())
            .await
            .is_err()
    );
    *repo.body.lock().unwrap() = service_strategy_kit(r#", "requires": ["fx-match"]"#);
    installer
        .add_shelf_kit(&admin, ORG, source())
        .await
        .unwrap();
    installer
        .install_for_organization(&admin, ORG, PIPELINE, None)
        .await
        .unwrap();
    installer
        .install_for_organization(&admin, ORG, "acme-matcher", None)
        .await
        .unwrap();
    let presence = crate::kit_registry::port::InstalledKits::new(Arc::new(installer));
    // The base kit applies by default.
    assert!(
        presence
            .applies(&caller(MEMBER, ORG), ORG, MAPPING)
            .await
            .unwrap()
    );
    let ids: Vec<(String, Option<String>)> = presence
        .strategies(&caller(MEMBER, ORG), ORG)
        .await
        .unwrap()
        .into_iter()
        .map(|p| (p.id, p.service))
        .collect();
    let contract = Some(STRATEGY_CONTRACTS[0].to_owned());
    assert!(
        ids.contains(&("acme_matcher".into(), contract.clone())),
        "{ids:?}"
    );
    assert!(ids.contains(&("fx_match".into(), contract)), "{ids:?}");
    // A base kit's own, which Studio runs.
    assert!(ids.contains(&("fx_map".into(), None)), "{ids:?}");
}

fn manifest_with(slug: &str, extra: &str) -> String {
    format!(
        r#"{{"slug": "{slug}", "name": "Ops", "levels": ["organization", "project"]{extra},
            "screens": [{{"kind": "tab", "level": "project", "label": "Runbooks"}}]}}"#
    )
}

/// #1156: a platform administrator adds a kit from a repository once, every
/// organization is offered it, and it installs as a base kit or by an
/// organization.
#[tokio::test]
async fn the_platform_shelf_offers_a_kit_to_every_organization() {
    let (installer, repo) = setup("ops");
    let platform_admin = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    let admin = caller(ADMIN, ORG);
    let member = caller(MEMBER, ORG);

    // Only a platform administrator adds to it.
    assert!(matches!(
        installer.add_platform_shelf_kit(&admin, source()).await,
        Err(Refusal::Forbidden(_))
    ));
    let added = installer
        .add_platform_shelf_kit(&platform_admin, source())
        .await
        .unwrap();
    assert_eq!(added.kit.shelf, "platform");
    assert_eq!(added.kit.visibility, "public");
    assert_eq!(installer.platform_shelf().await.unwrap().len(), 1);
    // Not an organization's own shelf.
    assert!(installer.shelf(&member, ORG).await.unwrap().is_empty());

    // An organization installs it, at its pin.
    let kit = installer
        .install_for_organization(&admin, ORG, "ops", None)
        .await
        .unwrap();
    assert_eq!((kit.version.as_str(), kit.shelf.as_str()), (C1, "platform"));
    // Another organization's kit may not take its slug.
    assert!(matches!(
        installer
            .add_shelf_kit(&caller(ADMIN, OTHER_ORG), OTHER_ORG, source())
            .await,
        Err(Refusal::SlugOnPlatformShelf(slug)) if slug == "ops"
    ));

    // A base kit applies to every organization.
    installer
        .install_base(&platform_admin, "ops", None)
        .await
        .unwrap();
    let other = installer
        .installed(&caller(MEMBER, OTHER_ORG), OTHER_ORG)
        .await
        .unwrap();
    assert!(other.effective.iter().any(|k| k.kit_slug == "ops"));
    // It stays on the shelf while it is a base kit.
    assert!(matches!(
        installer
            .remove_platform_shelf_kit(&platform_admin, "ops")
            .await,
        Err(Refusal::KitInstalled(_))
    ));

    // A refresh re-pins; the organization keeps the commit it installed.
    *repo.commit.lock().unwrap() = C2.into();
    installer
        .refresh_platform_shelf_kit(&platform_admin, "ops")
        .await
        .unwrap();
    assert!(
        installer
            .pinned_manifest(ORG, "ops", C1)
            .await
            .unwrap()
            .is_some(),
        "the installed commit's manifest is kept"
    );

    // Taken off the shelf once no longer a base kit: nobody new is offered
    // it, and the organization's installation still reads its manifest.
    installer
        .uninstall_base(&platform_admin, "ops")
        .await
        .unwrap();
    installer
        .remove_platform_shelf_kit(&platform_admin, "ops")
        .await
        .unwrap();
    assert!(installer.platform_shelf().await.unwrap().is_empty());
    assert!(
        installer
            .pinned_manifest(ORG, "ops", C1)
            .await
            .unwrap()
            .is_some()
    );
    assert!(matches!(
        installer
            .install_for_organization(&caller(ADMIN, OTHER_ORG), OTHER_ORG, "ops", None)
            .await,
        Err(Refusal::NotFound(..))
    ));
}

/// #1157: a shelf kit declaring editions is offered only in those.
#[tokio::test]
async fn a_shelf_kit_of_another_edition_is_refused() {
    let (installer, repo) = setup("ops");
    *repo.body.lock().unwrap() = manifest_with("ops", r#", "editions": ["glasshouse"]"#);
    let admin = caller(ADMIN, ORG);
    {
        let _studio = crate::composition::edition_for_test("studio");
        let refused = installer.add_shelf_kit(&admin, ORG, source()).await;
        assert!(
            matches!(
                refused,
                Err(Refusal::Precondition(_, _, KIT_NOT_IN_EDITION))
            ),
            "{refused:?}"
        );
    }
    {
        let _glasshouse = crate::composition::edition_for_test("glasshouse");
        let added = installer
            .add_shelf_kit(&admin, ORG, source())
            .await
            .unwrap();
        assert_eq!(added.manifest.editions, vec!["glasshouse".to_owned()]);
    }
    // Installed in another edition: refused too.
    let _studio = crate::composition::edition_for_test("studio");
    let refused = installer
        .install_for_organization(&admin, ORG, "ops", None)
        .await;
    assert!(
        matches!(
            refused,
            Err(Refusal::Precondition(_, _, KIT_NOT_IN_EDITION))
        ),
        "{refused:?}"
    );
}

/// #1155: a kit built for a newer kit API than this Studio offers is not read.
#[tokio::test]
async fn a_kit_built_for_a_newer_kit_api_is_refused() {
    let (installer, repo) = setup("ops");
    let admin = caller(ADMIN, ORG);
    *repo.body.lock().unwrap() = manifest_with(
        "ops",
        &format!(r#", "kit_api": {}"#, super::super::manifest::KIT_API + 1),
    );
    assert!(matches!(
        installer.preview_shelf_kit(&admin, ORG, source()).await,
        Err(Refusal::Invalid(why)) if why.contains("kit_api")
    ));
    *repo.body.lock().unwrap() = manifest_with(
        "ops",
        &format!(r#", "kit_api": {}"#, super::super::manifest::KIT_API),
    );
    installer
        .preview_shelf_kit(&admin, ORG, source())
        .await
        .unwrap();
}

/// #1200: a kit built for other Studio versions (`studio`) is not added to a
/// shelf and not installed, with a reason naming both versions; one whose
/// range admits this Studio is.
#[tokio::test]
async fn a_kit_built_for_another_studio_is_refused() {
    use super::super::manifest::STUDIO_VERSION;
    let (installer, repo) = setup("ops");
    let admin = caller(ADMIN, ORG);
    *repo.body.lock().unwrap() = manifest_with("ops", r#", "studio": ">=999.0.0""#);
    let refused = installer.add_shelf_kit(&admin, ORG, source()).await;
    match refused {
        Err(Refusal::Precondition(_, why, KIT_STUDIO_INCOMPATIBLE)) => {
            assert!(
                why.contains(">=999.0.0") && why.contains(STUDIO_VERSION),
                "{why}"
            );
        }
        other => panic!("{other:?}"),
    }
    *repo.body.lock().unwrap() =
        manifest_with("ops", &format!(r#", "studio": "^{STUDIO_VERSION}""#));
    let added = installer
        .add_shelf_kit(&admin, ORG, source())
        .await
        .unwrap();
    assert_eq!(added.manifest.studio, Some(format!("^{STUDIO_VERSION}")));
    installer
        .install_for_organization(&admin, ORG, "ops", None)
        .await
        .unwrap();
}

/// #1200: a `studio` that is not a semver range does not read.
#[tokio::test]
async fn a_studio_range_that_does_not_read_is_refused() {
    let (installer, repo) = setup("ops");
    let admin = caller(ADMIN, ORG);
    *repo.body.lock().unwrap() = manifest_with("ops", r#", "studio": "the latest""#);
    assert!(matches!(
        installer.preview_shelf_kit(&admin, ORG, source()).await,
        Err(Refusal::Invalid(why)) if why.contains("`studio`")
    ));
}

/// #1156: one slug is one kit across both shelves. A platform shelf kit may
/// not take a slug organizations' own shelves have; the refusal names each
/// of them. A refresh is not an addition.
#[tokio::test]
async fn the_platform_shelf_may_not_take_an_organizations_slug() {
    let _kits = fake_kits();
    let (installer, repo) = setup("ops");
    let platform_admin = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    for org in [ORG, OTHER_ORG] {
        installer
            .add_shelf_kit(&caller(ADMIN, org), org, source())
            .await
            .unwrap();
    }
    for refused in [
        installer
            .preview_platform_shelf_kit(&platform_admin, source())
            .await,
        installer
            .add_platform_shelf_kit(&platform_admin, source())
            .await,
        installer.add_platform_shelf_kit_as_gear(source()).await,
    ] {
        match refused {
            Err(Refusal::SlugOnOrganizationShelves {
                slug,
                organizations,
            }) => {
                assert_eq!(slug, "ops");
                assert_eq!(organizations, vec![ORG, OTHER_ORG]);
            }
            other => panic!("expected the organizations' slug clash, got {other:?}"),
        }
    }
    assert!(installer.platform_shelf().await.unwrap().is_empty());

    // Another slug is free.
    *repo.body.lock().unwrap() = manifest("runbooks");
    installer
        .add_platform_shelf_kit(&platform_admin, source())
        .await
        .unwrap();
    // A built-in or official kit's slug is refused as before.
    for taken in [NOTES, SHELF_ONE] {
        *repo.body.lock().unwrap() = manifest(taken);
        assert!(matches!(
            installer.add_platform_shelf_kit(&platform_admin, source()).await,
            Err(Refusal::SlugTaken(slug)) if slug == taken
        ));
    }
}

/// #1156: a refresh is not an addition on an organization's shelf either. A
/// clash with the platform shelf that predates the rule does not stop the
/// organization's kit re-pinning; a new addition is still refused.
#[tokio::test]
async fn an_organization_kit_refreshes_past_an_older_platform_clash() {
    let (installer, repo) = setup("ops");
    let admin = caller(ADMIN, ORG);
    let kit = installer
        .add_shelf_kit(&admin, ORG, source())
        .await
        .unwrap();
    // The platform shelf took the same slug before the rule held.
    installer.put_on_shelf(PLATFORM_TENANT, kit).await.unwrap();

    *repo.commit.lock().unwrap() = C2.into();
    let fresh = installer
        .refresh_shelf_kit(&admin, ORG, "ops")
        .await
        .unwrap();
    assert_eq!(fresh.kit.default_version, C2);
    assert!(matches!(
        installer
            .add_shelf_kit(&caller(ADMIN, OTHER_ORG), OTHER_ORG, source())
            .await,
        Err(Refusal::SlugOnPlatformShelf(slug)) if slug == "ops"
    ));
}

/// `slug`'s `kit.json` running one gear, `gear`, as a platform kit's does
/// (ADR-0077 §3, Amendment 2). Its tool's name is one no built-in kit claims:
/// a kit gear may not take one (`Claims::conflict_with`).
fn manifest_running(slug: &str, gear: &str) -> String {
    let digest = format!("sha256:{}", "0a".repeat(32));
    manifest_with(
        slug,
        &format!(
            r#", "run_gears": [{{"gear": "{gear}",
                "package": {{"name": "cf-kit-phase", "version": "0.1.0"}},
                "image": "{digest}",
                "routes": ["GET /{gear}/v1/project-phase", "PUT /{gear}/v1/project-phase"],
                "mcp_tools": [{{"name": "kit_phase_set", "route": "PUT /{gear}/v1/project-phase"}}],
                "resources": {{"memory_mb": 128, "cpu_m": 100}}, "database": true}}]"#
        ),
    )
}

/// ADR-0077 Amendment 1 (studio-kits §3.23, step 1): an organization's kit
/// runs no code of its own. One that brings a gear, a `wasm` function or a
/// service is refused on its shelf, to a preview, an addition and a refresh
/// alike; an `agent` function is not code it runs.
#[tokio::test]
async fn an_organization_kit_that_runs_code_is_refused() {
    let (installer, repo) = setup("ops");
    let admin = caller(ADMIN, ORG);
    for (case, body) in [
        ("a gear", manifest_running("ops", "kit-ops")),
        (
            "a wasm function",
            manifest_with(
                "ops",
                r#", "functions": [{"name": "add", "runtime": "wasm"}]"#,
            ),
        ),
        (
            "a service",
            manifest_with("ops", r#", "services": [{"name": "indexer"}]"#),
        ),
    ] {
        *repo.body.lock().unwrap() = body;
        for refused in [
            installer.preview_shelf_kit(&admin, ORG, source()).await,
            installer.add_shelf_kit(&admin, ORG, source()).await,
        ] {
            match refused {
                Err(Refusal::Precondition("kit", why, KIT_RUN_GEARS_NOT_ALLOWED)) => {
                    assert!(why.contains("`ops`"), "{case}: {why}");
                }
                other => panic!("{case}: {other:?}"),
            }
        }
    }
    assert!(installer.shelf(&admin, ORG).await.unwrap().is_empty());
    // An agent function runs as an agent, through Studio's tools.
    *repo.body.lock().unwrap() = manifest_with(
        "ops",
        r#", "functions": [{"name": "summarize", "runtime": "agent"}]"#,
    );
    installer
        .add_shelf_kit(&admin, ORG, source())
        .await
        .unwrap();

    // A kit kept from before the rule is refused when it is read again.
    *repo.body.lock().unwrap() = manifest_running("runbooks", "kit-runbooks");
    let platform_admin = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    let kit = installer
        .preview_platform_shelf_kit(&platform_admin, source())
        .await
        .unwrap();
    installer.put_on_shelf(ORG, kit).await.unwrap();
    assert!(matches!(
        installer.refresh_shelf_kit(&admin, ORG, "runbooks").await,
        Err(Refusal::Precondition(_, _, KIT_RUN_GEARS_NOT_ALLOWED))
    ));
}

/// ADR-0077 §3: a platform shelf kit runs gears; the preview answers them as
/// read and checked, the kit is `runtime`, and its description and rendered
/// `kit.gdl` carry them.
#[tokio::test]
async fn a_platform_kit_runs_gears_and_the_preview_shows_them() {
    let (installer, repo) = setup("phase");
    *repo.body.lock().unwrap() = manifest_running("phase", "kit-phase");
    let platform_admin = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    let preview = installer
        .preview_platform_shelf_kit(&platform_admin, source())
        .await
        .unwrap();
    assert!(installer.platform_shelf().await.unwrap().is_empty());
    let gear = &preview.manifest.run_gears[0];
    assert_eq!(gear.gear, "kit-phase");
    assert_eq!(gear.mcp_tools[0].route, "PUT /kit-phase/v1/project-phase");

    let added = installer
        .add_platform_shelf_kit(&platform_admin, source())
        .await
        .unwrap();
    let detail = detail(&added);
    assert_eq!(detail.contents.run_gears, added.manifest.run_gears);
    assert_eq!(
        crate::kit_registry::kind::kind_of(&detail).kind,
        crate::kit_registry::kind::KIND_RUNTIME
    );
    // On the wire, as `kits_describe` and the preview answer it.
    let dto = crate::kit_registry::rest::KitDetailDto::from(detail.clone());
    let json = serde_json::to_value(&dto).unwrap();
    let wire = &json["contents"]["run_gears"][0];
    assert_eq!(wire["gear"], "kit-phase");
    assert_eq!(wire["package"]["version"], "0.1.0");
    assert_eq!(wire["image"], format!("sha256:{}", "0a".repeat(32)));
    assert_eq!(wire["mcp_tools"][0]["name"], "kit_phase_set");
    assert_eq!(wire["resources"]["memory_mb"], 128);
    assert_eq!(wire["database"], true);
    let kind = crate::kit_registry::kind::kind_of(&detail);
    let gdl = crate::kit_registry::gdl::render(&crate::kit_registry::gdl::GdlInput {
        detail: &detail,
        rendered_from: "kit.json",
        overlay: false,
        kind: &kind,
    });
    assert!(
        gdl.contains(r#"kit_gear(gear = "kit-phase", package = "cf-kit-phase""#),
        "{gdl}"
    );

    // An organization installs it: what it contributes is switched on there;
    // no process starts (nothing deploys a gear yet).
    installer
        .install_for_organization(&caller(ADMIN, ORG), ORG, "phase", None)
        .await
        .unwrap();
    // A refresh reads it again.
    *repo.commit.lock().unwrap() = C2.into();
    installer
        .refresh_platform_shelf_kit(&platform_admin, "phase")
        .await
        .unwrap();
}

/// ADR-0077 §6: a kit gear's tools are served beside Studio's own, so one
/// may not take a name a built-in kit claims (`fx_note_write` is the fake
/// Notes kit's).
#[tokio::test]
async fn a_kit_gear_serving_a_tool_a_built_in_kit_claims_is_refused() {
    let _kits = fake_kits();
    let (installer, repo) = setup("phase");
    *repo.body.lock().unwrap() =
        manifest_running("phase", "kit-phase").replace("kit_phase_set", "fx_note_write");
    let platform_admin = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    match installer
        .preview_platform_shelf_kit(&platform_admin, source())
        .await
    {
        Err(Refusal::ModelConflict(why)) => assert!(
            why.contains("`fx_note_write`") && why.contains("`fx-notes`"),
            "{why}"
        ),
        other => panic!("{other:?}"),
    }
    assert!(installer.platform_shelf().await.unwrap().is_empty());
}

/// One gear name, one kit: `kit-a-b` is kit `a`'s gear `b` and kit `a-b`'s
/// only gear, so the platform shelf refuses the second kit to name it.
#[tokio::test]
async fn a_gear_another_platform_kit_runs_is_refused() {
    let (installer, repo) = setup("a-b");
    let platform_admin = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    *repo.body.lock().unwrap() = manifest_running("a-b", "kit-a-b");
    installer
        .add_platform_shelf_kit(&platform_admin, source())
        .await
        .unwrap();
    *repo.body.lock().unwrap() = manifest_running("a", "kit-a-b");
    for refused in [
        installer
            .preview_platform_shelf_kit(&platform_admin, source())
            .await,
        installer
            .add_platform_shelf_kit(&platform_admin, source())
            .await,
    ] {
        match refused {
            Err(Refusal::Precondition(_, why, KIT_GEAR_TAKEN)) => {
                assert!(why.contains("`kit-a-b`") && why.contains("`a-b`"), "{why}");
            }
            other => panic!("{other:?}"),
        }
    }
    // Under a name of its own it is added.
    *repo.body.lock().unwrap() = manifest_running("a", "kit-a-c");
    installer
        .add_platform_shelf_kit(&platform_admin, source())
        .await
        .unwrap();
    // The kit itself re-reads its own gear.
    *repo.body.lock().unwrap() = manifest_running("a-b", "kit-a-b");
    installer
        .refresh_platform_shelf_kit(&platform_admin, "a-b")
        .await
        .unwrap();
}
