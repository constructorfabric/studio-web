//! A kit's `requires` (ADR-0071 §5) and an edition's required kits (#1222),
//! on fixture kits in place of the built-in ones ([`REQUIRES_KITS`], and
//! the standard fake kits for what the library declares). What the real
//! kits require is held against what they read by the assembly's tests, over
//! `requires_reads.rs`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex};

use async_trait::async_trait;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::super::installed::{
    InstalledDocument, InstalledStore, KitAuthority, PLATFORM_TENANT, Refusal,
};
use super::*;
use crate::kit_registry::claims::builtin_manifests;
use crate::kit_registry::manifest::needs_id_ok;
use crate::kit_registry::service::{builtin_catalogue, official_catalogue};
use crate::kit_registry::testing::{
    BOARD, FakeKitSet, GLASS, NOTES, TOOLS, fake_kits, use_kit_set,
};

const ORG: Uuid = Uuid::from_u128(0x7e01);
const PROJECT: Uuid = Uuid::from_u128(0x7e02);
const PLATFORM_ADMIN: Uuid = Uuid::from_u128(0xad);
const ORG_ADMIN: Uuid = Uuid::from_u128(0x0a);

/// A kit an organization or a project takes on its own, which requires
/// [`SHIP`].
const PROBE: &str = "fx-probe";
/// A base kit [`PROBE`] requires.
const SHIP: &str = "fx-ship";
/// A base kit three base kits require.
const SPECS: &str = "fx-specs";
/// The base kits that require [`SPECS`], by slug.
const READERS: [&str; 3] = ["fx-reader-a", "fx-reader-b", "fx-reader-c"];
/// A base kit an organization may uninstall for itself (ADR-0074).
const REMOVABLE: &str = "fx-removable";
/// A base kit the Glasshouse edition requires.
const ASSIST: &str = "fx-assist";

/// One fixture `kit.json`: `slug` on `levels`, requiring `requires`.
fn fixture_kit(slug: &str, levels: &[&str], requires: &[&str], removable: bool) -> &'static str {
    let mut kit = serde_json::json!({
        "manifest_version": "1",
        "slug": slug,
        "version": "0.1.0",
        "name": slug,
        "description": "A fixture kit of the requires tests.",
        "publisher": "Fixture",
        "levels": levels,
        "requires": requires,
    });
    if removable {
        kit["organization_removable"] = true.into();
    }
    leak(kit.to_string())
}

/// `body`, kept for the test binary's life, as a fixture kit set holds it.
fn leak(body: String) -> &'static str {
    Box::leak(body.into_boxed_str())
}

/// The kits of these tests: [`SHIP`], [`PROBE`], [`SPECS`] and its
/// [`READERS`], [`REMOVABLE`] and [`ASSIST`]. Studio has every one but
/// [`PROBE`] by default and requires none; Glasshouse requires [`ASSIST`].
static REQUIRES_KITS: LazyLock<FakeKitSet> = LazyLock::new(|| {
    let mut kits = vec![
        fixture_kit(SHIP, &["organization", "project"], &[], false),
        fixture_kit(PROBE, &["organization", "project"], &[SHIP], false),
        fixture_kit(SPECS, &["project"], &[], false),
    ];
    for reader in READERS {
        kits.push(fixture_kit(reader, &["project"], &[SPECS], false));
    }
    kits.push(fixture_kit(REMOVABLE, &["organization"], &[], true));
    kits.push(fixture_kit(ASSIST, &["organization"], &[], false));
    let default = |with: &[&'static str]| -> Vec<&'static str> {
        [SHIP, SPECS, READERS[0], READERS[1], READERS[2], REMOVABLE]
            .into_iter()
            .chain(with.iter().copied())
            .collect()
    };
    let studio = serde_json::json!({
        "edition": crate::composition::EDITION_STUDIO,
        "kits": {"required": [], "default": default(&[ASSIST]), "optional": [PROBE]}
    });
    let glasshouse = serde_json::json!({
        "edition": crate::composition::EDITION_GLASSHOUSE,
        "kits": {
            "required": [{"slug": ASSIST, "version": "^0.1",
                          "reason": "Glasshouse does not run without it."}],
            "default": default(&[]),
            "optional": [PROBE]
        }
    });
    FakeKitSet::new(
        &kits,
        &[],
        &[
            (crate::composition::EDITION_STUDIO, leak(studio.to_string())),
            (
                crate::composition::EDITION_GLASSHOUSE,
                leak(glasshouse.to_string()),
            ),
        ],
    )
});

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
}

struct Roles;

#[async_trait]
impl KitAuthority for Roles {
    async fn is_platform_admin(&self, ctx: &SecurityContext) -> bool {
        ctx.subject_id() == PLATFORM_ADMIN
    }
    async fn may_manage(&self, ctx: &SecurityContext, org: Uuid) -> bool {
        ctx.subject_id() == PLATFORM_ADMIN || (ctx.subject_id() == ORG_ADMIN && org == ORG)
    }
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

/// The installer over the built-in kits of the moment: the caller puts the
/// fixture kits in place first, and keeps them while it uses it.
fn installer() -> KitInstaller {
    let mut catalogue = builtin_catalogue();
    catalogue.extend(official_catalogue());
    KitInstaller::new(catalogue, Arc::new(Memory::default()), Arc::new(Roles))
}

/// An edition runs what its kits require: a kit whose `requires` names a kit
/// outside its edition would run there with that kit's gear stopped. The
/// edition's file is refused for it (`composition_editions.rs`); this holds
/// every edition this build has.
#[test]
fn every_built_in_kit_s_requires_run_in_its_editions() {
    for m in builtin_manifests() {
        for edition in crate::composition::kit_editions(&m.slug) {
            for r in &m.requires {
                assert!(
                    crate::composition::kit_editions(r).contains(&edition),
                    "{} runs in {edition} and requires {r}, which does not",
                    m.slug
                );
            }
        }
    }
}

/// The library says what each built-in kit requires as its `kit.json`
/// says it.
#[test]
fn the_built_in_kits_declare_what_they_require() {
    let _kits = fake_kits();
    let requires: BTreeMap<String, Vec<String>> = builtin_manifests()
        .into_iter()
        .filter(|m| !m.requires.is_empty())
        .map(|m| (m.slug, m.requires))
        .collect();
    let expected: BTreeMap<String, Vec<String>> = [(BOARD, NOTES), (TOOLS, BOARD), (GLASS, NOTES)]
        .into_iter()
        .map(|(k, r)| (k.to_owned(), vec![r.to_owned()]))
        .collect();
    assert_eq!(requires, expected);
}

/// Every kit a built-in kit requires is one of the library's built-in
/// kits, whichever are linked.
#[test]
fn every_kit_a_built_in_kit_requires_is_built_in() {
    let slugs: Vec<String> = builtin_catalogue().into_iter().map(|k| k.slug).collect();
    for m in builtin_manifests() {
        for r in &m.requires {
            assert!(
                slugs.contains(r),
                "{} requires {r}, which is no built-in kit",
                m.slug
            );
        }
    }
}

#[test]
fn no_screen_needs_a_bare_type_id() {
    for kit in builtin_catalogue() {
        let detail = crate::kit_registry::contents::describe(kit);
        for s in &detail.contents.screens {
            for n in &s.needs {
                assert!(needs_id_ok(n), "{}: `{n}` is not a GTS id", detail.kit.slug);
            }
        }
    }
    assert!(needs_id_ok("gts.cf.studio.domain.pull_request.v1~"));
    assert!(needs_id_ok("gts.cf.studio.kit.fx_plan.stage.v1~"));
    for bare in [
        "milestone",
        "pull-request",
        "gts.cf.studio.domain.pull-request.v1~",
        "gts.cf.studio.domain.milestone.v1",
        "gts.cf.studio.other.milestone.v1~",
    ] {
        assert!(!needs_id_ok(bare), "{bare}");
    }
}

#[tokio::test]
async fn installing_a_kit_whose_required_kit_does_not_apply_is_refused_naming_it() {
    let _kits = use_kit_set(&REQUIRES_KITS);
    let installer = installer();
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    let admin = caller(ORG_ADMIN, ORG);
    // Without the required kit anywhere.
    installer.uninstall_base(&platform, SHIP).await.unwrap();
    match installer
        .install_for_organization(&admin, ORG, PROBE, None)
        .await
    {
        Err(Refusal::RequiresKits { kit, missing }) => {
            assert_eq!(kit, PROBE);
            assert_eq!(missing, [SHIP]);
        }
        other => panic!("{other:?}"),
    }
    // Nor for one project, nor as a base kit.
    assert!(matches!(
        installer
            .install_for_project(&admin, PROJECT, PROBE, None)
            .await,
        Err(Refusal::RequiresKits { .. })
    ));
    assert!(matches!(
        installer.install_base(&platform, PROBE, None).await,
        Err(Refusal::RequiresKits { .. })
    ));
    // Nothing was recorded.
    let installed = installer.installed(&admin, ORG).await.unwrap();
    assert!(installed.effective.iter().all(|k| k.kit_slug != PROBE));
    // With the required kit, it installs.
    installer
        .install_for_organization(&admin, ORG, SHIP, None)
        .await
        .unwrap();
    installer
        .install_for_organization(&admin, ORG, PROBE, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn uninstalling_a_kit_another_still_needs_is_refused_naming_it() {
    let _kits = use_kit_set(&REQUIRES_KITS);
    let installer = installer();
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    let admin = caller(ORG_ADMIN, ORG);
    // A base kit other base kits require: each of them named.
    match installer.uninstall_base(&platform, SPECS).await {
        Err(Refusal::RequiredBy { kit, by }) => {
            assert_eq!(kit, SPECS);
            assert_eq!(by, READERS);
        }
        other => panic!("{other:?}"),
    }
    // All, the requiring ones first, go.
    for kit in READERS {
        installer.uninstall_base(&platform, kit).await.unwrap();
    }
    installer.uninstall_base(&platform, SPECS).await.unwrap();

    // An organization's own kit the organization's other kit requires.
    installer.uninstall_base(&platform, SHIP).await.unwrap();
    installer
        .install_for_organization(&admin, ORG, SHIP, None)
        .await
        .unwrap();
    installer
        .install_for_organization(&admin, ORG, PROBE, None)
        .await
        .unwrap();
    assert!(matches!(
        installer
            .uninstall_for_organization(&admin, ORG, SHIP)
            .await,
        Err(Refusal::RequiredBy { ref by, .. }) if by == &[PROBE]
    ));
    // A project's own: the same rule on its level.
    installer
        .uninstall_for_organization(&admin, ORG, PROBE)
        .await
        .unwrap();
    installer
        .install_for_project(&admin, PROJECT, PROBE, None)
        .await
        .unwrap();
    assert!(matches!(
        installer
            .uninstall_for_organization(&admin, ORG, SHIP)
            .await,
        Ok(())
    ));
    // The organization's level does not see the project's kit; the project
    // now reads its kit without what it requires, as any kit whose
    // requirement went away. Installing it again for the project is refused.
    installer
        .uninstall_for_project(&admin, PROJECT, PROBE)
        .await
        .unwrap();
    assert!(matches!(
        installer
            .install_for_project(&admin, PROJECT, PROBE, None)
            .await,
        Err(Refusal::RequiresKits { .. })
    ));
}

/// #1222: a kit the deployment's edition requires is not uninstalled, as a
/// base kit nor by an organization for itself, and the refusal names the
/// edition and its reason; in another edition the same uninstalls go.
#[tokio::test]
async fn uninstalling_a_kit_the_edition_requires_is_refused_naming_the_edition() {
    let _kits = use_kit_set(&REQUIRES_KITS);
    let installer = installer();
    let platform = caller(PLATFORM_ADMIN, PLATFORM_TENANT);
    let admin = caller(ORG_ADMIN, ORG);
    {
        let _glasshouse =
            crate::composition::edition_for_test(crate::composition::EDITION_GLASSHOUSE);
        match installer.uninstall_base(&platform, ASSIST).await {
            Err(Refusal::RequiredByEdition {
                kit,
                edition,
                reason,
            }) => {
                assert_eq!(kit, ASSIST);
                assert_eq!(edition, crate::composition::EDITION_GLASSHOUSE);
                assert!(reason.is_some_and(|r| !r.is_empty()));
            }
            other => panic!("{other:?}"),
        }
        let installed = installer.installed(&admin, ORG).await.unwrap();
        assert!(installed.base.iter().any(|k| k.kit_slug == ASSIST));
    }
    // A base kit an organization may remove for itself (ADR-0074), once the
    // edition requires it.
    {
        let _required = crate::composition::required_kits_for_test(&[REMOVABLE]);
        assert!(matches!(
            installer.uninstall_for_organization(&admin, ORG, REMOVABLE).await,
            Err(Refusal::RequiredByEdition { ref kit, .. }) if kit == REMOVABLE
        ));
        // Its own record of a kit that stays a base kit may go: the kit
        // still applies.
        installer
            .install_for_organization(&admin, ORG, REMOVABLE, None)
            .await
            .unwrap();
        installer
            .uninstall_for_organization(&admin, ORG, REMOVABLE)
            .await
            .unwrap();
        let installed = installer.installed(&admin, ORG).await.unwrap();
        assert!(installed.effective.iter().any(|k| k.kit_slug == REMOVABLE));
    }
    // Studio requires neither.
    installer
        .uninstall_for_organization(&admin, ORG, REMOVABLE)
        .await
        .unwrap();
    installer.uninstall_base(&platform, ASSIST).await.unwrap();
}
