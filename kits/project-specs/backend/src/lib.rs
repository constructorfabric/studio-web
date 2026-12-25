//! studio-spec-quality — a thin, authenticated wrapper over the external
//! spec-quality service (the detector API whose Swagger lives at the
//! configured `base_url`/docs).
//!
//! The service analyses specification documents with four async detectors —
//! `bloat` (cross-doc duplication), `purpose` (section roles + a purpose
//! gate), `leak` (foreign-content verdicts) and `traceability` (an ID graph
//! or LLM drift judging) — and authenticates with its OWN shared secret. This
//! gear exposes those endpoints under the Studio gateway
//! (`/cf/studio-spec-quality/v1/*`) and forwards a submission to the upstream
//! verbatim, attaching the server-held key. Callers authenticate with their normal Studio token —
//! the spec-quality key never leaves the backend (it lives in this gear's
//! config, same pattern as `studio-llm-proxy`).
//!
//! The upstream is asynchronous — submit → 202 `TaskCreated`, then read
//! `GET /v1/tasks/{id}` until it is done — and that second half used to be the
//! caller's. It is not any more: a submit records a `spec_quality.analyze` run
//! ([`analyze_task`]) that watches the upstream task to its verdict, so a
//! minutes-long analysis is a background run like every other one in the
//! assembly and the portal is told about it on `studio-events` rather than
//! polling for it.
//!
//! A finished analysis is read as a verdict (`GET /verdicts`): the upstream
//! task interpreted once, here, rather than relayed and judged in every
//! client. The raw task passthrough that used to sit beside it (and a second
//! status vocabulary beside studio-tasks) is gone; the run's handler reads the
//! upstream directly.
//!
//! The Specs kit's crate (`kits/project-specs/`, #1201): it names the core
//! only through `studio_kit_ports` -- its kit and API domain, whether it
//! starts, the installation's API gate, its MCP tools, the task queue, and
//! the spec-quality port (`studio_kit_ports::spec_quality`), through which
//! studio-documents queues a batch and a run records its verdicts.
//!
//! Its other gear, studio-documents ([`documents`]), moved here from the
//! core's crate (#1201): a project's documents, their types and the project
//! domain model read from them. It reaches the core through the ports and
//! the kits it works with through the contracts between kits (ADR-0079
//! Amendment 4), and does its step of a project's creation through the
//! creation-step port (`studio_kit_ports::creation`).

// Its `kit.json`, which Studio reads as a built-in kit's once it links this
// crate (`studio_kit_ports::composition::LinkedKit`): the core compiles no
// kit's manifest in, and a kit at a git tag registers its own the same way.
inventory::submit! {
    studio_kit_ports::composition::LinkedKit {
        kit_json: include_str!("../../kit.json"),
    }
}

// Its gears' sections in the deployment profiles Studio ships, which name no
// kit (`kits/<slug>/config/<profile>.yaml`), laid under the profile when the
// backend loads it (`studio_kit_ports::composition::KitConfig`).
inventory::submit! {
    studio_kit_ports::composition::KitConfig {
        kit: "project-specs",
        profiles: &[
            ("dev", include_str!("../../config/dev.yaml")),
            ("docker", include_str!("../../config/docker.yaml")),
            ("k8s", include_str!("../../config/k8s.yaml")),
            ("oidc", include_str!("../../config/oidc.yaml")),
            ("postgres", include_str!("../../config/postgres.yaml")),
            ("stand-product", include_str!("../../config/stand-product.yaml")),
        ],
    }
}

// What an IDE session calls of this kit's gears through its `/studio-api`
// bridge where the edition guarantees closed session egress (#1330): a
// Studio document opened, saved and checked in the IDE, the project's
// document bindings, a quality analysis started and its verdicts, and the
// specification model the IDE shows. Documents stay in Studio.
inventory::submit! {
    studio_kit_ports::session_api::SessionApiRoutes {
        kit: Some("project-specs"),
        routes: &[
            "GET /studio-documents/v1/workspaces/{workspace_id}/documents/{id}",
            "PUT /studio-documents/v1/workspaces/{workspace_id}/documents/{id}",
            "POST /studio-documents/v1/workspaces/{workspace_id}/documents/{id}/validate",
            "GET /studio-documents/v1/workspaces/{workspace_id}/document-bindings",
            "GET /studio-documents/v1/workspaces/{workspace_id}/projects/{project_id}/document-bindings",
            "POST /studio-documents/v1/workspaces/{workspace_id}/projects/{project_id}/quality/{detector}",
            "GET /studio-documents/v1/spec-model",
            "GET /studio-documents/v1/spec-model/{*rest}",
            "GET /studio-spec-quality/v1/verdicts",
        ],
    }
}

use studio_kit_ports::composition;
use studio_kit_ports::mcp as mcp_port;

pub mod analysis;
pub mod analyze_task;
pub mod batch_task;
pub mod config;
pub mod documents;
pub mod findings;
mod flight_cache; // single-flight reads under a key, kept a few seconds
pub mod gear;
mod idempotency;
mod mcp;
mod object_store; // studio-documents' seam to the file-storage gear
mod plural; // "1 document", "2 documents"
#[cfg(all(test, feature = "test-support"))]
mod test_pg; // one PostgreSQL for the documents' store tests

/// This test binary's voucher, for the core's proofs its fakes make: taken
/// once, here only (`studio_kit_ports::reach::Voucher`).
#[cfg(test)]
pub(crate) fn test_voucher() -> &'static studio_kit_ports::reach::Voucher {
    static V: std::sync::OnceLock<&'static studio_kit_ports::reach::Voucher> =
        std::sync::OnceLock::new();
    V.get_or_init(|| {
        studio_kit_ports::reach::Voucher::take().expect("nothing else in this binary takes it")
    })
}

/// The core's check as a test that is not about who reaches what has it:
/// every caller reaches every tenant, and a scope is its own organization.
#[cfg(test)]
pub(crate) struct ReachesEverything;

#[cfg(test)]
mod reaches_everything {
    use studio_kit_ports::reach::{NotReached, Reached, RunReach, TenantReach};
    use toolkit_security::SecurityContext;
    use uuid::Uuid;

    fn vouched(ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
        Reached::vouch(super::test_voucher(), ctx, tenant)
            .map_err(|e| NotReached::Unavailable(e.to_string()))
    }

    #[async_trait::async_trait]
    impl TenantReach for super::ReachesEverything {
        async fn reach(&self, ctx: &SecurityContext, tenant: Uuid) -> Result<Reached, NotReached> {
            vouched(ctx, tenant)
        }

        async fn reach_organization_of(
            &self,
            ctx: &SecurityContext,
            scope: Uuid,
        ) -> Result<Reached, NotReached> {
            vouched(ctx, scope)
        }

        async fn reach_for_run(&self, run: &RunReach, tenant: Uuid) -> Result<Reached, NotReached> {
            vouched(run.home().caller(), tenant)
        }
    }
}

// This gear's MCP tools, collected by studio-mcp (ADR-0079).
inventory::submit! {
    mcp_port::ToolSet {
        gear: "studio-spec-quality",
        order: 70,
        tools: mcp::tools,
    }
}

// `spec_check` calls one person may make in an hour; the deployment may set
// another number (`gears.studio-mcp.config.tool_calls_per_hour`).
inventory::submit! {
    mcp_port::ToolLimit {
        tool: mcp::CHECK,
        per_hour: 60,
    }
}

// What these tools are for, in studio-mcp's `instructions`.
inventory::submit! {
    mcp_port::Instruction {
        gear: "studio-spec-quality",
        order: 30,
        phrase: "the spec-quality detectors",
    }
}
pub mod record;
pub mod rest;
#[cfg(test)]
mod test_env;
pub mod verdict;

// The kit this gear belongs to, and the API domain it serves: which kits
// start is the deployment's choice (ADR-0079 §5), and the core lists no
// kit's domain.
inventory::submit! {
    composition::KitGear {
        gear: "studio-spec-quality",
        kit: "project-specs",
    }
}
inventory::submit! { composition::ApiDomain("studio-spec-quality") }

/// The kit gears this crate registers (ADR-0079 §7): the gears the core's
/// composition switch starts and stops with the kit, held here, beside their
/// registrations, rather than in a list of every kit's in the core.
#[cfg(test)]
mod kit_gears_tests {
    #[test]
    fn the_crate_registers_its_kit_gears() {
        let mut registered: Vec<(&str, &str)> =
            inventory::iter::<studio_kit_ports::composition::KitGear>
                .into_iter()
                .map(|g| (g.gear, g.kit))
                .collect();
        registered.sort_unstable();
        assert_eq!(
            registered,
            [
                ("studio-documents", "project-specs"),
                ("studio-spec-quality", "project-specs")
            ]
        );
    }
}

/// What ADR-0071 §6 gives this kit, held to its own `kit.json`: the types
/// and tools its gears' claims name.
#[cfg(test)]
mod adr_claims_tests {
    #[test]
    fn the_kit_json_claims_what_the_adr_gives_the_kit() {
        let kit: serde_json::Value =
            serde_json::from_str(include_str!("../../kit.json")).expect("the kit.json reads");
        let claimed = |key: &str| -> Vec<String> {
            kit["gears"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g[key].as_array().into_iter().flatten())
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let types = claimed("types");
        let t = "studio-document";
        assert!(types.iter().any(|x| x == t), "the type `{t}`: {types:?}");
    }
}
