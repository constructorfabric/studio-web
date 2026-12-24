//! `GET /studio-kits/v1/edition`: the edition this deployment runs and its
//! kit set (#1222, `docs/design/studio-kits.md` §3.25), as its file
//! (`studio-backend/editions/<edition>.json`) says and as the deployment runs
//! it. The Kits screens show each kit's level from it; `kits_edition` is the
//! same read for an agent.

use axum::Router;
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};

use crate::composition::{self, KitLevel};

/// One kit of the edition.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitEditionKitDto {
    pub slug: String,
    /// The kit's name, from its `kit.json`.
    pub name: String,
    /// `required` (always on; not removed or switched off), `default` (on, a
    /// base kit of every organization; a deployment may switch it off) or
    /// `optional` (on, installed only where somebody asks for it).
    pub level: String,
    /// For a `required` kit: the sentence a refusal shows. Null otherwise.
    pub reason: Option<String>,
    /// For a `required` kit: the semver range its version is held to, when
    /// the edition names one. Null otherwise.
    pub version_range: Option<String>,
    /// The kit's version, from its `kit.json`.
    pub version: Option<String>,
    /// Whether this deployment runs it: `false` for a kit the deployment
    /// switched off (`vendor.studio.kits`, `STUDIO_KITS_DISABLED`), or one
    /// built for another Studio. A `required` kit always runs.
    pub runs: bool,
}

/// The deployment's edition and its kit set.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitEditionDto {
    /// The edition this deployment runs: `studio` or `glasshouse`.
    pub edition: String,
    /// The levels a kit of an edition is on, strongest first.
    pub levels: Vec<String>,
    /// Every kit the edition lists, strongest level first, in the file's
    /// order within a level. A built-in kit not listed is not part of the
    /// edition and does not run.
    pub kits: Vec<KitEditionKitDto>,
    pub total: u32,
    /// What the core guarantees where this edition runs, as its file says
    /// (ADR-0092 D2): `audit`, a gated action whose audit event is not kept
    /// is refused with `AUDIT_UNAVAILABLE`; `opencode-only`, no agent harness
    /// but OpenCode is driven from Studio: an IDE agent run goes to OpenCode,
    /// read-only, its answer filtered, and any other run is refused with
    /// `AGENT_NOT_ALLOWED_IN_GLASSHOUSE` (ADR-0094 D11). Empty: nothing
    /// guaranteed.
    pub guarantees: Vec<String>,
}

/// The edition `edition`'s kit set, each kit's state read through `runs`.
pub(crate) fn edition_dto(
    edition: &str,
    runs: &dyn Fn(&str) -> bool,
) -> Result<KitEditionDto, String> {
    let manifest = composition::edition_manifest(edition)?;
    let kits: Vec<KitEditionKitDto> = manifest
        .levels()
        .into_iter()
        .map(|(slug, level)| {
            let kit = super::builtin_manifest(&slug);
            let required = (level == KitLevel::Required)
                .then(|| manifest.kits.required.iter().find(|r| r.slug == slug))
                .flatten();
            KitEditionKitDto {
                name: kit
                    .as_ref()
                    .map_or_else(|| slug.clone(), |k| k.name.clone()),
                version: kit.and_then(|k| k.version),
                level: level.as_str().to_owned(),
                reason: required.and_then(|r| r.reason.clone()),
                version_range: required.and_then(|r| r.version.clone()),
                runs: runs(&slug),
                slug,
            }
        })
        .collect();
    Ok(KitEditionDto {
        edition: edition.to_owned(),
        levels: KitLevel::ALL
            .iter()
            .map(|l| l.as_str().to_owned())
            .collect(),
        total: u32::try_from(kits.len()).unwrap_or(u32::MAX),
        kits,
        guarantees: manifest.guarantees.clone(),
    })
}

async fn get_edition() -> ApiResult<JsonBody<KitEditionDto>> {
    edition_dto(&composition::edition(), &composition::kit_on)
        .map(Json)
        .map_err(|e| CanonicalError::internal(format!("the edition does not read: {e}")).create())
}

pub(super) fn register_edition_route(router: Router, openapi: &dyn OpenApiRegistry) -> Router {
    OperationBuilder::get("/studio-kits/v1/edition")
        .operation_id("studio_kits.get_edition")
        .summary("The edition this deployment runs and its kits, by level")
        .description(
            "Any signed-in user. The edition (`studio` or `glasshouse`) and every built-in kit \
             its file lists (`studio-backend/editions/<edition>.json`, the single source of an \
             edition's kit set), each with its `level`: `required` (always on; removing it is \
             refused with `KIT_REQUIRED_BY_EDITION` and a deployment cannot switch it off), \
             `default` (a base kit of every organization; a deployment may switch it off) or \
             `optional` (installed only where somebody asks for it). `runs` says whether this \
             deployment runs the kit. A built-in kit the edition does not list is not part of \
             it. `guarantees` is what the core guarantees there (ADR-0092): `audit`, a gated \
             action whose audit event is not kept is refused with `AUDIT_UNAVAILABLE`; \
             `opencode-only`, an IDE agent run goes to OpenCode, read-only, its answer filtered, \
             and any other is refused with `AGENT_NOT_ALLOWED_IN_GLASSHOUSE` (ADR-0094 D11).",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<super::rest::License>([])
        .handler(get_edition)
        .json_response_with_schema::<KitEditionDto>(
            openapi,
            StatusCode::OK,
            "The edition and its kits",
        )
        .error_401(openapi)
        .error_500(openapi)
        .register(router, openapi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit_registry::testing::{BOARD, DEAL, DOCS, GLASS, GUARD, fake_kits};

    /// The issue's read: Glasshouse lists its required kit with the reason,
    /// its default and optional kits, and what the deployment switched off.
    #[test]
    fn the_edition_lists_its_kits_by_level_with_what_runs() {
        let _kits = fake_kits();
        let dto = edition_dto(composition::EDITION_GLASSHOUSE, &|slug| slug != BOARD).unwrap();
        assert_eq!(dto.edition, "glasshouse");
        assert_eq!(dto.levels, ["required", "default", "optional"]);
        assert_eq!(dto.total as usize, dto.kits.len());
        assert_eq!(
            dto.guarantees,
            composition::edition_manifest(composition::EDITION_GLASSHOUSE)
                .unwrap()
                .guarantees
        );
        let guard = &dto.kits[0];
        assert_eq!(
            (guard.slug.as_str(), guard.level.as_str()),
            (GUARD, "required")
        );
        assert!(guard.reason.as_deref().is_some_and(|r| !r.is_empty()));
        assert_eq!(guard.version_range.as_deref(), Some("^0.1"));
        assert_eq!(guard.version.as_deref(), Some("0.1.3"));
        assert_eq!(guard.name, "Guard");
        let level = |slug: &str| {
            dto.kits
                .iter()
                .find(|k| k.slug == slug)
                .map(|k| (k.level.as_str(), k.runs, k.reason.is_none()))
        };
        assert_eq!(level(BOARD), Some(("default", false, true)));
        assert_eq!(level(GLASS), Some(("optional", true, true)));
        assert_eq!(level(DOCS), None, "Studio's only");
        // Strongest level first.
        let order: Vec<&str> = dto.kits.iter().map(|k| k.level.as_str()).collect();
        let mut sorted = order.clone();
        sorted.sort_by_key(|l| {
            ["required", "default", "optional"]
                .iter()
                .position(|x| x == l)
        });
        assert_eq!(order, sorted);
    }

    #[test]
    fn studio_requires_nothing_and_lists_its_optional_kits() {
        let _kits = fake_kits();
        let dto = edition_dto(composition::EDITION_STUDIO, &|_| true).unwrap();
        assert!(dto.kits.iter().all(|k| k.level != "required"));
        assert!(dto.guarantees.is_empty(), "Studio guarantees nothing");
        assert!(
            dto.kits
                .iter()
                .any(|k| k.slug == DEAL && k.level == "optional")
        );
        assert!(edition_dto("nowhere", &|_| true).is_err());
    }
}
