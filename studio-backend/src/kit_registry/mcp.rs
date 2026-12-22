//! The kit library and its installer, as MCP tools (`crate::mcp`): an agent
//! installs a kit the way a person does (ADR-0068 §5), through the same REST
//! routes and so under the same checks.

use serde_json::{Value, json};

use crate::mcp::sdk::{Effect, Run, Tool, object};

fn organization_id() -> Value {
    json!({ "type": "string",
        "description": "The organization (its tenant id); the caller's own when absent." })
}

fn project_id() -> Value {
    json!({ "type": "string",
        "description": "The project (its tenant id)." })
}

fn kit_slug() -> Value {
    json!({ "type": "string",
        "description": "The kit's slug, from `kits_catalog`." })
}

fn version() -> Value {
    json!({ "type": "string",
        "description": "A Git ref for an official kit; the kit's default when absent. A built-in kit takes Studio's version only." })
}

/// The library's and the installer's tools. A kit's function registers its
/// own tool set beside its routes (the kit-runtime port, `runtime.rs`).
pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "kits_catalog",
            description: "The kit library: every kit a person may install, each with its \
                `shelf` (`builtin`: shipped in Studio; `official`: Constructor's, from its own \
                repository; `organization`: an organization's own; `platform`: added from a \
                repository for every organization), the `levels` it may be \
                installed on, its `default_version`, its `icon` (`lucide:<name>`, or an SVG \
                in its bundle, `mfe/<package>/<file>.svg`, served at `icon_url`), and its \
                `kind`: `runtime` (its own code runs in Studio: bundles, functions, a service), \
                `gears` (built on Studio's gears), `model` (types and rules only) or `material` \
                (files for a checkout only), with every tier it `brings`. `required_by_edition` names \
                the edition this deployment runs when it cannot run without the kit (such a kit \
                is not uninstalled), null otherwise. Optionally one shelf.",
            input_schema: || {
                object(
                    json!({
                        "shelf": { "type": "string", "enum": ["builtin", "official", "organization", "platform"] },
                        "organization_id": { "type": "string",
                            "description": "List this organization's own kits too (its shelf)." },
                        "limit": { "type": "integer" },
                        "offset": { "type": "integer" }
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-kits/v1/catalog"),
        },
        Tool {
            name: "kits_describe",
            description: "What is inside one kit, before anyone installs it: the catalogue \
                entry and its `contents` by the sections of a kit manifest (`screens`, `types`, \
                `rules`, `functions`, `services`, `inbox`, `mcp_tools`, `permissions`, the \
                `material` cfs writes into a checkout, artifact `kinds`, `docs`, and \
                `run_gears`: the gears a platform kit runs beside Studio, each with its \
                `package`, `image` digest, `routes`, `mcp_tools` (each with the route it calls), \
                `resources` and `database`), each MCP tool \
                with its description, the kit's `kind` and what it `brings` (in `kit`), and \
                `manifest`, where that came from (`built-in`, `.cf-studio-kit.toml`, `kit.json`, \
                `kit.gdl`, or null when nothing reliable describes it). An organization's own \
                kit is described from the manifest kept at its pinned commit, with `origin`. \
                `kit_gdl` gives the same as one `kit.gdl`.",
            input_schema: || {
                object(
                    json!({ "kit_slug": kit_slug(), "organization_id": organization_id() }),
                    &["kit_slug"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-kits/v1/catalog/{kit_slug}"),
        },
        Tool {
            name: "kit_gdl",
            description: "One kit's manifest as `kit.gdl` text, in the GDL 1.7 shape of \
                ADR-0068 §3: `kit(slug, name, version, levels, types = [kit_type(...)], \
                tabs = [kit_tab(...)], mcp_tools, gears = [kit_gear_claim(...)], \
                run_gears = [kit_gear(...)], \
                permissions = permissions(reads, writes, listens), material, ...)`. A kit with \
                an authored `kit.gdl` gets it as written; any other kit's is rendered by \
                Studio from the manifest it read, and its first line says from which. \
                `kits_describe` answers the same as JSON.",
            input_schema: || {
                object(
                    json!({ "kit_slug": kit_slug(), "organization_id": organization_id() }),
                    &["kit_slug"],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-kits/v1/catalog/{kit_slug}/kit.gdl"),
        },
        Tool {
            name: "kits_installed",
            description: "The kits that apply to an organization, or to a project with \
                `project_id`: `base` (installed by the platform for every organization; the \
                organization cannot uninstall these), `organization` (installed by the \
                organization for itself), `project` (installed for that project alone; empty \
                without `project_id`) and `effective` (all together, one entry per kit at the \
                newest version). Each entry carries the kit's `icon` and, for a bundled one, \
                its `icon_url`, and `required_by_edition`: the edition that cannot run without \
                the kit, which is then not uninstalled.",
            input_schema: || {
                object(
                    json!({ "organization_id": organization_id(), "project_id": project_id() }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-kits/v1/installed-kits"),
        },
        Tool {
            name: "kits_edition",
            description: "The edition this deployment runs (`studio` or `glasshouse`) and its \
                kit set, by level, as the edition's file says (the single source of an edition's \
                kits): `required` (always on; removing it is refused with \
                `KIT_REQUIRED_BY_EDITION`, and a deployment cannot switch it off; `reason` says \
                why), `default` (a base kit of every organization; a deployment may switch it \
                off) and `optional` (installed only where somebody asks for it). Each kit says \
                whether this deployment `runs` it. A built-in kit the edition does not list is \
                not part of it. `guarantees` says what the core guarantees there: `audit`, a gated \
                action whose audit event is not kept is refused with `AUDIT_UNAVAILABLE`.",
            input_schema: || object(json!({}), &[]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-kits/v1/edition"),
        },
        Tool {
            name: "kit_base_install",
            description: "Install a kit for EVERY organization, as a base kit. Platform \
                administrators only. Installing it again changes its version. Ask your person \
                first: every organization's people see what the kit brings.",
            input_schema: || {
                object(
                    json!({ "kit_slug": kit_slug(), "version": version() }),
                    &["kit_slug"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-kits/v1/base-kits/{kit_slug}",
                query: &[],
            },
        },
        Tool {
            name: "kit_base_uninstall",
            description: "Stop a kit being installed for every organization. Platform \
                administrators only. A built-in kit stays removed until it is installed again; \
                organizations that installed the kit themselves keep it. A kit the deployment's \
                edition requires is refused (`KIT_REQUIRED_BY_EDITION`). Ask your person first.",
            input_schema: || object(json!({ "kit_slug": kit_slug() }), &["kit_slug"]),
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-kits/v1/base-kits/{kit_slug}"),
        },
        Tool {
            name: "kit_organization_install",
            description: "Install a kit for one organization only. Its administrators (or a \
                platform administrator) only. Installing it again changes its version; a kit \
                that is also a base kit applies at the newer of the two versions.",
            input_schema: || {
                object(
                    json!({
                        "organization_id": organization_id(),
                        "kit_slug": kit_slug(),
                        "version": version()
                    }),
                    &["kit_slug"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-kits/v1/organization-kits/{kit_slug}",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "kit_organization_uninstall",
            description: "Uninstall a kit the organization installed for itself. Its \
                administrators only. A base kit cannot be uninstalled by an organization \
                (refused with `BASE_KIT`), nor a kit the deployment's edition requires \
                (`KIT_REQUIRED_BY_EDITION`). Ask your person first.",
            input_schema: || {
                object(
                    json!({ "organization_id": organization_id(), "kit_slug": kit_slug() }),
                    &["kit_slug"],
                )
            },
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-kits/v1/organization-kits/{kit_slug}"),
        },
        Tool {
            name: "kit_project_install",
            description: "Install a kit for one project only. Whoever may install kits for the \
                project's organization (its administrators, or a platform administrator). Only \
                a kit whose `levels` include `project` (refused with `NOT_A_PROJECT_KIT`). \
                Installing it again changes its version; a kit the organization or the \
                platform also installed applies at the newest version.",
            input_schema: || {
                object(
                    json!({
                        "project_id": project_id(),
                        "kit_slug": kit_slug(),
                        "version": version()
                    }),
                    &["project_id", "kit_slug"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Put {
                path: "/studio-kits/v1/project-kits/{kit_slug}",
                query: &["project_id"],
            },
        },
        Tool {
            name: "kit_project_uninstall",
            description: "Uninstall a kit installed for one project. Whoever may install kits \
                for the project's organization. A kit the project has from its organization \
                (`ORGANIZATION_KIT`) or the platform (`BASE_KIT`) is refused. Ask your person \
                first.",
            input_schema: || {
                object(
                    json!({ "project_id": project_id(), "kit_slug": kit_slug() }),
                    &["project_id", "kit_slug"],
                )
            },
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-kits/v1/project-kits/{kit_slug}"),
        },
        Tool {
            name: "kits_shelf",
            description: "The kits an organization added from its own repositories (its \
                shelf), each described as `kits_describe` does, with `origin`: the connection, \
                repository, directory and ref it was read from and the commit it is pinned to.",
            input_schema: || {
                object(
                    json!({
                        "organization_id": organization_id(),
                        "limit": { "type": "integer" },
                        "offset": { "type": "integer" }
                    }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-kits/v1/organization-shelf"),
        },
        Tool {
            name: "kit_shelf_preview",
            description: "Read a kit from a repository the organization's connection reaches \
                without adding it: what adding it would add. An organization's kit runs no \
                code of its own: one with `run_gears`, a `wasm` function or `services` is \
                refused (`KIT_RUN_GEARS_NOT_ALLOWED`). The organization's kit administrators \
                only.",
            input_schema: shelf_source_schema,
            effect: Effect::Read,
            experimental: true,
            run: Run::Post {
                path: "/studio-kits/v1/organization-shelf/preview",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "kit_shelf_add",
            description: "Add a kit from a repository to the organization's shelf, pinned to \
                the newest commit that touched its directory on `ref`. Then install it with \
                `kit_organization_install` or `kit_project_install`. A slug Studio's library or \
                the platform shelf has is refused (`KIT_SLUG_TAKEN`). A kit that brings code of \
                its own to run (`run_gears`, a `wasm` function, `services`) is refused \
                (`KIT_RUN_GEARS_NOT_ALLOWED`): only a platform shelf kit runs code. The \
                organization's kit administrators only. Ask your person first.",
            input_schema: shelf_source_schema,
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-kits/v1/organization-shelf",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "kit_shelf_refresh",
            description: "Read a shelf kit's source again at its ref and re-pin it. Those who \
                installed it keep the commit they installed until they install it again.",
            input_schema: || {
                object(
                    json!({ "organization_id": organization_id(), "kit_slug": kit_slug() }),
                    &["kit_slug"],
                )
            },
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-kits/v1/organization-shelf/{kit_slug}/refresh",
                query: &["organization_id"],
            },
        },
        Tool {
            name: "kit_shelf_remove",
            description: "Take a kit off the organization's shelf. Refused with `KIT_INSTALLED` \
                while the organization has it installed. Ask your person first.",
            input_schema: || {
                object(
                    json!({ "organization_id": organization_id(), "kit_slug": kit_slug() }),
                    &["kit_slug"],
                )
            },
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-kits/v1/organization-shelf/{kit_slug}"),
        },
        Tool {
            name: "kits_platform_shelf",
            description: "The kits the platform added from repositories for every organization \
                (its shelf, `shelf` = `platform`), each described as `kits_describe` does, with \
                `origin`. Install one with `kit_base_install` (platform administrators) or \
                `kit_organization_install`.",
            input_schema: || {
                object(
                    json!({ "limit": { "type": "integer" }, "offset": { "type": "integer" } }),
                    &[],
                )
            },
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-kits/v1/platform-shelf"),
        },
        Tool {
            name: "kit_platform_shelf_preview",
            description: "Read a kit from a repository a platform connection reaches without \
                adding it to the platform's shelf: the kit as `kits_describe` describes it, \
                with `contents.run_gears`, the gears it would run beside Studio as read and \
                checked (id `kit-<slug>` or `kit-<slug>-<name>`, routes under `/<gear>/v1/`, \
                each MCP tool on one of its routes, a `sha256:` image digest, resources). A \
                gear another kit already runs is refused (`KIT_GEAR_TAKEN`). Platform \
                administrators only.",
            input_schema: platform_source_schema,
            effect: Effect::Read,
            experimental: true,
            run: Run::Post {
                path: "/studio-kits/v1/platform-shelf/preview",
                query: &[],
            },
        },
        Tool {
            name: "kit_platform_shelf_add",
            description: "Add a kit from a repository to the platform's shelf, offered to every \
                organization, pinned to the newest commit that touched its directory on `ref`. \
                A slug Studio's library or an organization's own shelf has is refused \
                (`KIT_SLUG_TAKEN`; each organization holding it is a violation's subject), and \
                so is a gear another kit already runs (`KIT_GEAR_TAKEN`). Platform \
                administrators only. Ask your person first.",
            input_schema: platform_source_schema,
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-kits/v1/platform-shelf",
                query: &[],
            },
        },
        Tool {
            name: "kit_platform_shelf_refresh",
            description: "Read a platform shelf kit's source again at its ref and re-pin it. \
                Installations keep the commit they installed.",
            input_schema: || object(json!({ "kit_slug": kit_slug() }), &["kit_slug"]),
            effect: Effect::Write,
            experimental: true,
            run: Run::Post {
                path: "/studio-kits/v1/platform-shelf/{kit_slug}/refresh",
                query: &[],
            },
        },
        Tool {
            name: "kit_platform_shelf_remove",
            description: "Take a kit off the platform's shelf. Refused with `KIT_INSTALLED` \
                while it is a base kit; organizations that installed it keep it. Ask your \
                person first.",
            input_schema: || object(json!({ "kit_slug": kit_slug() }), &["kit_slug"]),
            effect: Effect::Destructive,
            experimental: true,
            run: Run::Delete("/studio-kits/v1/platform-shelf/{kit_slug}"),
        },
        Tool {
            name: "kits_inbox_sources",
            description: "The Inbox sources of the kits installed for an organization: each \
                kit's query over its objects that says what waits on whom (`$me` is the person), \
                how an item is titled, and the kit. `me_inbox` runs them for you.",
            input_schema: || object(json!({ "organization_id": organization_id() }), &[]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-kits/v1/inbox-sources"),
        },
        Tool {
            name: "kit_gears",
            description: "Whether this Studio hosts kit gears, the backends a platform kit runs \
                beside Studio (ADR-0077), and which ones its directory holds. Platform \
                administrators only. `host`: `off` (the directory listens on no network address; \
                no kit gear can join) or `on` (the `kit-gears` host profile: `kube` \
                platform-plane auth enforced, gears registering from `platform_namespaces`, \
                their routes proxied when `gateway_proxy`). `instances`: each kit gear's \
                instance with its `reported_state` (`registered`, `ready`, `healthy`, \
                `quarantined`, `draining`, `unknown`; only `ready` and `healthy` serve) and \
                whether it is `routable`.",
            input_schema: || object(json!({}), &[]),
            effect: Effect::Read,
            experimental: false,
            run: Run::Get("/studio-kits/v1/kit-gears"),
        },
    ]
}

fn shelf_source_schema() -> Value {
    object(
        json!({
            "organization_id": organization_id(),
            "connection_id": { "type": "string",
                "description": "A connection of the organization's own (not personal) that reaches the repository." },
            "repository": { "type": "string", "description": "`owner/name`." },
            "path": { "type": "string", "description": "The kit's directory; the root when absent." },
            "ref": { "type": "string", "description": "A branch, tag or commit; the default branch when absent." },
            "slug": { "type": "string", "description": "Which kit of a `.cf-studio-kit.toml` that lists several." }
        }),
        &["connection_id", "repository"],
    )
}

/// A platform shelf source: as [`shelf_source_schema`], through a connection
/// the platform root holds, with no organization.
fn platform_source_schema() -> Value {
    let mut schema = shelf_source_schema();
    if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        props.remove("organization_id");
        props.insert(
            "connection_id".to_owned(),
            json!({ "type": "string",
                "description": "A connection the platform root holds that reaches the repository." }),
        );
    }
    schema
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::tools;
    use crate::mcp::sdk::{Method, request_of};

    #[test]
    fn each_tool_sends_the_route_a_person_would() {
        let all = tools();
        let r = request_of(&all, "kits_describe", json!({"kit_slug": "fx-shelf-one"}));
        assert_eq!(r.method, Method::Get);
        assert_eq!(r.path, "/studio-kits/v1/catalog/fx-shelf-one");
        assert!(r.query.is_empty());

        let r = request_of(&all, "kits_installed", json!({"organization_id": "o-1"}));
        assert_eq!(r.method, Method::Get);
        assert_eq!(r.path, "/studio-kits/v1/installed-kits");
        assert_eq!(
            r.query,
            vec![("organization_id".to_owned(), "o-1".to_owned())]
        );

        let r = request_of(
            &all,
            "kit_organization_install",
            json!({"organization_id": "o-1", "kit_slug": "fx-shelf-one", "version": "v1"}),
        );
        assert_eq!(r.method, Method::Put);
        assert_eq!(r.path, "/studio-kits/v1/organization-kits/fx-shelf-one");
        assert_eq!(
            r.query,
            vec![("organization_id".to_owned(), "o-1".to_owned())]
        );
        assert_eq!(r.body, json!({"version": "v1"}));

        let r = request_of(&all, "kit_base_install", json!({"kit_slug": "fx-notes"}));
        assert_eq!(r.path, "/studio-kits/v1/base-kits/fx-notes");
        assert_eq!(r.body, json!({}));

        let r = request_of(
            &all,
            "kit_project_install",
            json!({"project_id": "p-1", "kit_slug": "fx-shelf-one", "version": "v2"}),
        );
        assert_eq!(r.method, Method::Put);
        assert_eq!(r.path, "/studio-kits/v1/project-kits/fx-shelf-one");
        assert_eq!(r.query, vec![("project_id".to_owned(), "p-1".to_owned())]);
        assert_eq!(r.body, json!({"version": "v2"}));

        let r = request_of(
            &all,
            "kit_project_uninstall",
            json!({"project_id": "p-1", "kit_slug": "fx-shelf-one"}),
        );
        assert_eq!(r.method, Method::Delete);
        assert_eq!(r.path, "/studio-kits/v1/project-kits/fx-shelf-one");
        assert_eq!(r.query, vec![("project_id".to_owned(), "p-1".to_owned())]);

        let r = request_of(
            &all,
            "kit_shelf_add",
            json!({"organization_id": "o-1", "connection_id": "c-1", "repository": "acme/kits",
                   "path": "ops", "ref": "main"}),
        );
        assert_eq!(r.method, Method::Post);
        assert_eq!(r.path, "/studio-kits/v1/organization-shelf");
        assert_eq!(
            r.query,
            vec![("organization_id".to_owned(), "o-1".to_owned())]
        );
        assert_eq!(
            r.body,
            json!({"connection_id": "c-1", "repository": "acme/kits", "path": "ops", "ref": "main"})
        );

        let r = request_of(&all, "kit_shelf_refresh", json!({"kit_slug": "ops"}));
        assert_eq!(r.path, "/studio-kits/v1/organization-shelf/ops/refresh");

        let r = request_of(&all, "kit_shelf_remove", json!({"kit_slug": "ops"}));
        assert_eq!(r.method, Method::Delete);
        assert_eq!(r.path, "/studio-kits/v1/organization-shelf/ops");

        let r = request_of(
            &all,
            "kit_platform_shelf_add",
            json!({"connection_id": "c-1", "repository": "acme/kits", "ref": "kit-dist"}),
        );
        assert_eq!(r.method, Method::Post);
        assert_eq!(r.path, "/studio-kits/v1/platform-shelf");
        assert!(r.query.is_empty());
        assert_eq!(
            r.body,
            json!({"connection_id": "c-1", "repository": "acme/kits", "ref": "kit-dist"})
        );

        let r = request_of(
            &all,
            "kit_platform_shelf_remove",
            json!({"kit_slug": "ops"}),
        );
        assert_eq!(r.method, Method::Delete);
        assert_eq!(r.path, "/studio-kits/v1/platform-shelf/ops");

        let r = request_of(&all, "kits_installed", json!({"project_id": "p-1"}));
        assert_eq!(r.path, "/studio-kits/v1/installed-kits");
        assert_eq!(r.query, vec![("project_id".to_owned(), "p-1".to_owned())]);

        let r = request_of(
            &all,
            "kit_organization_uninstall",
            json!({"organization_id": "o-1", "kit_slug": "fx-shelf-one"}),
        );
        assert_eq!(r.method, Method::Delete);
        assert_eq!(r.path, "/studio-kits/v1/organization-kits/fx-shelf-one");
        assert_eq!(
            r.query,
            vec![("organization_id".to_owned(), "o-1".to_owned())]
        );
    }

    fn tool(name: &str) -> super::Tool {
        tools().into_iter().find(|t| t.name == name).unwrap()
    }

    /// #1222: an agent removes a kit through the same REST route a person
    /// does, so it gets the same refusal, and is told of it and of the flag.
    #[test]
    fn the_tools_say_a_kit_the_edition_requires_stays() {
        assert!(matches!(
            tool("kit_base_uninstall").run,
            crate::mcp::sdk::Run::Delete("/studio-kits/v1/base-kits/{kit_slug}")
        ));
        assert!(matches!(
            tool("kit_organization_uninstall").run,
            crate::mcp::sdk::Run::Delete("/studio-kits/v1/organization-kits/{kit_slug}")
        ));
        for name in ["kit_base_uninstall", "kit_organization_uninstall"] {
            assert!(
                tool(name).description.contains("KIT_REQUIRED_BY_EDITION"),
                "{name}"
            );
        }
        for name in ["kits_catalog", "kits_installed"] {
            assert!(
                tool(name).description.contains("required_by_edition"),
                "{name}"
            );
        }
    }

    /// ADR-0077 §3 (studio-kits §3.23, step 1): an agent sees the gears a
    /// kit runs, and that an organization's kit with code of its own or a
    /// gear another kit runs is refused, through the routes that answer both.
    #[test]
    fn the_shelf_tools_say_what_a_kit_runs_and_who_may_run_it() {
        for name in ["kits_describe", "kit_platform_shelf_preview", "kit_gdl"] {
            assert!(tool(name).description.contains("run_gears"), "{name}");
        }
        for name in ["kit_shelf_add", "kit_shelf_preview"] {
            assert!(
                tool(name).description.contains("KIT_RUN_GEARS_NOT_ALLOWED"),
                "{name}"
            );
        }
        for name in ["kit_platform_shelf_preview", "kit_platform_shelf_add"] {
            assert!(tool(name).description.contains("KIT_GEAR_TAKEN"), "{name}");
        }
        assert!(matches!(
            tool("kit_platform_shelf_preview").run,
            crate::mcp::sdk::Run::Post {
                path: "/studio-kits/v1/platform-shelf/preview",
                ..
            }
        ));
    }

    /// #1222: an agent reads the edition's kit set through the same route
    /// the Kits screens do.
    #[test]
    fn kits_edition_reads_the_edition_route() {
        let t = tool("kits_edition");
        assert!(matches!(
            t.run,
            crate::mcp::sdk::Run::Get("/studio-kits/v1/edition")
        ));
        assert!(matches!(t.effect, crate::mcp::sdk::Effect::Read));
        for level in ["required", "default", "optional"] {
            assert!(t.description.contains(level), "{level}");
        }
    }
}
