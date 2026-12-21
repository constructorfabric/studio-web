//! A project's status, its creation, its own settings and its archive, as MCP tools
//! (`crate::mcp`).

use serde_json::json;

use crate::mcp::sdk::{Effect, Run, Tool, object, project_id};

pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "project_status",
            description: "Where a project stands, as its Overview says: a verdict (`blocked`, \
                `at_risk`, `on_track`) with its reason, the signals behind it worst first (a \
                refused repository connection, a failed build or deploy, a product that does \
                not resolve, high findings, failing specs, stuck pull requests), each with \
                where to act on it, and the path from connecting a repository to a build with \
                the step to do next. `stages` is the project's one path from its sources to \
                its running product (Sources, Documents, Domain model, Findings, Product, \
                Build, Images, Environment, Deploy), each with its state, cause, the tab that \
                holds the evidence and what moves it on; the one to look at has `focus`. \
                `unread` names the sources that could not be read.",
            input_schema: || object(json!({ "project_id": project_id() }), &["project_id"]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-organizations/v1/project-status"),
        },
        Tool {
            name: "project_create",
            description: "Create a project in a workspace, as one background run: the project \
                tenant, its configuration (mode, brief, owner, the workspace's required \
                stages), the repositories taken as its sources, a repository made or attached \
                for its gears with an optional starter gear, a PRD from the brief, and the kits \
                it asks for. What you ask for is checked as you now (the connections must be \
                the organization's own, not personal); the run then acts as Studio. Answers the \
                `run_id` and the new `project_id`; follow it with `project_create_status`. \
                Pass an `idempotency_key` so a resend does not make a second project. Creates \
                things in the organization and its repositories: say what you create first.",
            input_schema: || {
                object(
                    json!({
                        "workspace_id": { "type": "string", "format": "uuid" },
                    "required_approvals":{"type":"integer","minimum":1,"maximum":100},
                        "name": { "type": "string", "maxLength": 200 },
                        "mode": { "type": "string", "enum": ["greenfield", "modernize"] },
                        "brief": { "type": "string",
                            "description": "What is being built; also the PRD's first answer." },
                        "type": { "type": "string", "description": "The project type." },
                        "project_type_kit": { "type": "string", "description": "The kit that defines the new project's type, from GET /studio-organizations/v1/project-creation-types." },
                        "project_type_id": { "type": "string", "description": "Which of the kit's project types, its type_id from GET /studio-organizations/v1/project-creation-types: a kit may define several; its first when absent." },
                        "owner_id": { "type": "string", "description": "You when absent." },
                        "sources": { "type": "array", "maxItems": 100, "items": { "type": "object",
                            "properties": {
                                "connection_id": { "type": "string", "format": "uuid" },
                                "full_path": { "type": "string", "description": "owner/name" },
                                "clone_url": { "type": "string" },
                                "default_branch": { "type": "string" }
                            },
                            "required": ["connection_id", "full_path", "clone_url"] } },
                        "repository": { "type": "object",
                            "properties": {
                                "mode": { "type": "string", "enum": ["new", "existing"] },
                                "connection_id": { "type": "string", "format": "uuid" },
                                "name": { "type": "string" },
                                "owner": { "type": "string" },
                                "is_org": { "type": "boolean" },
                                "private": { "type": "boolean" },
                                "full_path": { "type": "string" },
                                "clone_url": { "type": "string" },
                                "default_branch": { "type": "string" }
                            },
                            "required": ["mode", "connection_id"] },
                        "starter_gear": { "type": "object",
                            "properties": {
                                "slug": { "type": "string" },
                                "gear_kind": { "type": "string",
                                    "enum": ["service", "minimal", "plugin"] },
                                "parent_dir": { "type": "string" },
                                "plugin_host": { "type": "string" },
                                "plugin_spec": { "type": "string" },
                                "open_pr": { "type": "boolean" }
                            },
                            "required": ["slug"] },
                        "prd": { "type": "boolean",
                            "description": "Write a PRD from the brief (default: yes, unless a starter gear writes its own)." },
                        "kits": { "type": "array", "items": { "type": "object",
                            "properties": { "slug": { "type": "string" },
                                "version": { "type": "string" } },
                            "required": ["slug"] } },
                        "idempotency_key": { "type": "string" }
                    }),
                    &["workspace_id", "name"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-organizations/v1/project-creations",
                query: &[],
            },
        },
        Tool {
            name: "project_create_status",
            description: "Where a project's creation stands: the run's state (`queued`, \
                `running`, `succeeded`, `failed`, `cancelled`), each step's with a line on what \
                it did, the project's id and why it stopped. A failed run is retried with \
                `task_retry`, and continues where it stopped.",
            input_schema: || {
                object(
                    json!({
                        "run_id": { "type": "string", "format": "uuid" },
                        "organization_id": { "type": "string", "format": "uuid" }
                    }),
                    &["run_id", "organization_id"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-organizations/v1/project-creations/{run_id}"),
        },
        Tool {
            name: "organization_vendor",
            description: "Whether an organization is a vendor (ADR-0073 Amendment 4): a vendor \
                shares any of its projects' code with companies (Vendor code's snapshots, from \
                a project's Shared with tab); an organization that is no vendor may not.",
            input_schema: || {
                object(
                    json!({ "organization_id": { "type": "string", "format": "uuid" } }),
                    &["organization_id"],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-organizations/v1/vendor"),
        },
        Tool {
            name: "organization_vendor_set",
            description: "Mark an organization a vendor, or not (ADR-0073 Amendment 4). A \
                platform administrator only. A vendor may share any of its projects' code \
                with companies; one that is not may not, and its projects lose their Shared \
                with tab. Ask your person first.",
            input_schema: || {
                object(
                    json!({
                        "organization_id": { "type": "string", "format": "uuid" },
                        "vendor": { "type": "boolean" }
                    }),
                    &["organization_id", "vendor"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-organizations/v1/vendor",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "organization_ci",
            description: "Where an organization's builds and pipelines run (ADR-0090): `ci` is \
                `studio` (the default: Studio's own CI on Kubernetes, the BuildKit build Job) \
                or a CI a kit brings, which needs that kit. `effective_ci` is what is in force \
                (`studio` while a kit the choice needs is not installed), `build_on` the build \
                configuration's default for a project that chose none, `options` every value \
                with the kit it needs and whether it may be chosen.",
            input_schema: || {
                object(
                    json!({ "organization_id": { "type": "string", "format": "uuid" } }),
                    &["organization_id"],
                )
            },
            effect: Effect::Read,
            experimental: true,
            run: Run::Get("/studio-organizations/v1/ci"),
        },
        Tool {
            name: "organization_ci_set",
            description: "Choose where an organization's builds and pipelines run (ADR-0090): \
                `studio` or a CI a kit brings. Whoever administers the organization's builds, \
                or a platform administrator. A kit's CI is refused (`KIT_NOT_INSTALLED`) \
                unless its kit is installed for the organization; read `organization_ci` for \
                the values that may be chosen. Changes where every project of the \
                organization builds by default: ask your person first.",
            input_schema: || {
                // The values as registered: Studio's own and the kits'.
                let values: Vec<&str> = super::ci::Ci::all()
                    .into_iter()
                    .map(super::ci::Ci::as_str)
                    .collect();
                object(
                    json!({
                        "organization_id": { "type": "string", "format": "uuid" },
                        "ci": { "type": "string", "enum": values }
                    }),
                    &["organization_id", "ci"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-organizations/v1/ci",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "project_settings",
            description: "A project's own settings, as Project › Settings shows them: its \
                `name`, `description` (what it is for, in its team's words) and icon \
                (`icon_glyph` and `icon_color`, both null when none was chosen), with \
                `glyphs` and `colors`, the values an icon may take.",
            input_schema: || object(json!({ "project_id": project_id() }), &["project_id"]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-organizations/v1/project-settings"),
        },
        Tool {
            name: "project_settings_set",
            description: "Change a project's own settings: each field sent changes, each left \
                out stays. `name` renames it; `description` (empty clears it); `icon_glyph` \
                with `icon_color`, out of the `glyphs` and `colors` `project_settings` lists \
                (both empty clear the icon). The project's other configuration is kept. \
                Answers the settings as they now read.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "name": { "type": "string" },
                        "description": { "type": "string" },
                        "icon_glyph": { "type": "string" },
                        "icon_color": { "type": "string" }
                    }),
                    &["project_id"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-organizations/v1/project-settings",
                query: &["project_id"],
            },
        },
        Tool {
            name: "project_archive_set",
            description: "Archive a project (`archived: true`) or restore it (`archived: \
                false`). An archived project stays as it is but is read only: every write \
                that names it, through any tool or screen, answers `PROJECT_ARCHIVED` until \
                it is restored, and its workspace's list hides it by default (the rollup's \
                `archived`). Only an administrator of its organization may. \
                `project_settings` says whether it is archived now.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "archived": { "type": "boolean" }
                    }),
                    &["project_id", "archived"],
                )
            },
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Put {
                path: "/studio-organizations/v1/project-archive",
                query: &["project_id"],
            },
        },
    ]
}
