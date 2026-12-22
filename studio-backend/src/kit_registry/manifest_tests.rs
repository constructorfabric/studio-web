use super::*;
use crate::kit_registry::testing::{DEAL, DOCS, GLASS, NOTES, fake_kits};

const OPS: &str = r#"{
  "slug": "ops-runbooks",
  "name": "Ops runbooks",
  "description": "Runbooks and an on-call tab",
  "publisher": "Acme",
  "version": "1.2.0",
  "levels": ["organization", "project"],
  "screens": [{"kind": "tab", "level": "project", "label": "Runbooks"}],
  "model": {"types": [{"name": "runbook", "label": "Runbook", "description": "A procedure"}]},
  "rules": [{"name": "page-on-call"}],
  "functions": [{"name": "summarize", "runtime": "agent"}],
  "inbox": [{"id": "stale-runbooks", "label": "Runbooks nobody checked this quarter"}],
  "mcp_tools": [{"name": "runbook_run", "description": "Run a runbook"}],
  "permissions": {"reads": ["gts.cf.studio.domain.project.v1~"]},
  "material": [{"path": "runbooks/"}],
  "kinds": ["RUNBOOK"]
}"#;

/// A kit that brings a model as the core's types once were: a type of its
/// own, a type it moves out of the core whole (`id` and `entity`), fields
/// and a lifecycle on `project`, a tab of the workspace (a `shows` relation
/// it moves out), and an Inbox source over the project's fields.
const PLAN: &str = r#"{
  "slug": "fx-plan",
  "name": "Fixture plan",
  "levels": ["organization", "project"],
  "model": {
    "types": [
      {"name": "stage", "label": "Stage", "description": "One of the stages a project moves through",
       "fields": [{"name": "order", "type": "integer", "description": "Where the stage sits"}]},
      {"name": "fx-checkpoint", "id": "fx-checkpoint", "label": "Checkpoint",
       "entity": {"id": "fx-checkpoint", "name": "Checkpoint", "properties": [
         {"name": "name", "type": "string", "required": true, "description": ""},
         {"name": "tracks", "type": "Project", "description": "", "relation": "project",
          "relationType": "references", "relationLabel": "tracks", "required": false, "extends": "edge"}
       ]}}
    ],
    "fields": [
      {"on": "project", "name": "stage", "type": "draft | done", "description": "The stage the project is in"},
      {"on": "project", "name": "stage_owner", "type": "string?", "description": "Who moves it on"}
    ],
    "lifecycles": [
      {"on": "project", "field": "stage", "states": ["draft", "done"], "initial": "draft",
       "transitions": [{"name": "finish", "from": ["draft"], "to": "done"}]}
    ],
    "properties": [
      {"on": "workspace", "property": {"name": "stages", "type": "stage", "relation": "stage",
        "extends": "edge", "relationType": "shows", "relationLabel": "Stages and checkpoints",
        "description": "A tab of the workspace: what it shows."}}
    ]
  },
  "inbox": [
    {"id": "fx-plan-waiting", "label": "A project waiting in its stage on its owner",
     "query": {"type": "project", "where": {"stage_owner": {"_eq": "$me"}},
               "fields": ["name", "tenant_id", "parent_tenant_id", "stage"]},
     "title": "{name} waits in its {stage} stage",
     "workspace_field": "parent_tenant_id"}
  ]
}"#;

#[test]
fn a_kit_json_says_every_section_a_kit_brings() {
    let m = read_kit_json(OPS).unwrap();
    assert_eq!(m.slug, "ops-runbooks");
    let c = contents_of(&m);
    assert_eq!(c.screens.len(), 1);
    assert_eq!(c.screens[0].kind, "tab");
    assert_eq!(
        c.types[0].gts, "gts.cf.studio.kit.ops_runbooks.runbook.v1~",
        "a kit's type is catalogued under the kit's namespace"
    );
    assert_eq!(c.types[0].name, "Runbook");
    assert_eq!(c.rules[0].name, "page-on-call");
    assert_eq!(c.functions[0].runtime, "agent");
    assert_eq!(c.inbox[0].id, "stale-runbooks");
    assert_eq!(c.mcp_tools[0].name, "runbook_run");
    assert_eq!(c.permissions.reads.len(), 1);
    assert_eq!(c.material[0].path, "runbooks/");
    assert_eq!(c.kinds, ["RUNBOOK"]);
}

/// A built-in kit is what its compiled-in `kit.json` says: its model, read
/// as an overlay, its types under the kit's namespace, its Inbox sources;
/// a kit with no model and no gear, a section of the product menu, too
/// (ADR-0071 §6).
#[test]
fn a_built_in_kit_brings_the_model_and_sources_its_kit_json_says() {
    let _kits = fake_kits();
    let m = builtin_manifest(NOTES).expect("compiled in");
    let overlay = overlay_of(&m).unwrap().expect("it brings a model");
    assert_eq!(overlay.types[0].name, "fx-note");
    assert_eq!(contents_of(&m).types[0].gts, kit_type_gts(NOTES, "fx-note"));
    let docs = builtin_manifest(DOCS).expect("compiled in");
    assert!(docs.model.is_none() && docs.gears.is_empty());
    assert_eq!(docs.permissions.reads, ["GET /fx-docs.json"]);
    // And its one Inbox source.
    let source = &m.inbox[0];
    assert_eq!(source.id, "fx-notes-review");
    assert_eq!(source.kind(), INBOX_KIND_ENDPOINT);
}

/// A kit's model as an overlay: its fields on Studio's types, a lifecycle of
/// one of them, and a `query` Inbox source over them for the person reading.
#[test]
fn a_kit_s_model_reads_as_an_overlay_with_its_fields_and_lifecycles() {
    let m = read_kit_json(PLAN).unwrap();
    let overlay = overlay_of(&m).unwrap().expect("it brings a model");
    assert!(
        overlay
            .fields
            .iter()
            .any(|f| f.on == "project" && f.name == "stage")
    );
    assert_eq!(overlay.lifecycles[0].field, "stage");
    assert_eq!(
        contents_of(&m).types[0].gts,
        "gts.cf.studio.kit.fx_plan.stage.v1~"
    );
    // A project waiting in its stage on its owner.
    let source = &m.inbox[0];
    assert_eq!(source.kind(), INBOX_KIND_QUERY);
    assert_eq!(source.query.as_ref().unwrap()["type"], "project");
    assert!(source.query.as_ref().unwrap().to_string().contains("$me"));
}

#[test]
fn a_kit_json_that_does_not_check_is_refused() {
    let with = |key: &str, value: &str| {
        let mut v: serde_json::Value = serde_json::from_str(OPS).unwrap();
        v[key] = serde_json::from_str(value).unwrap();
        v.to_string()
    };
    // A key the manifest does not have: a typo, never ignored.
    assert!(read_kit_json(&with("screnes", "[]")).is_err());
    assert!(read_kit_json(&with("slug", "\"Ops Runbooks\"")).is_err());
    assert!(read_kit_json(&with("name", "\"\"")).is_err());
    // The platform's level is the base kits'.
    assert!(read_kit_json(&with("levels", r#"["platform"]"#)).is_err());
    assert!(
        read_kit_json(&with(
            "screens",
            r#"[{"kind": "tab", "level": "workspace", "label": "x"}]"#
        ))
        .is_err(),
        "a screen on a level the kit does not name"
    );
    assert!(
        read_kit_json(&with(
            "screens",
            r#"[{"kind": "page", "level": "project", "label": "x"}]"#
        ))
        .is_err()
    );
    assert!(read_kit_json(&with("functions", r#"[{"name": "f", "runtime": "lua"}]"#)).is_err());
    assert!(
        read_kit_json(&with(
            "inbox",
            r#"[{"id": "a", "label": "x"}, {"id": "a", "label": "y"}]"#
        ))
        .is_err()
    );
    assert!(read_kit_json(&with("model", "[]")).is_err());
    assert!(
        read_kit_json(&with(
            "inbox",
            r#"[{"id": "a", "label": "x", "query": {"where": {}}}]"#
        ))
        .is_err(),
        "an inbox query names its type"
    );
    // An endpoint source names a gear's route its permissions read, and
    // nothing a query source has.
    let endpoint = |source: &str, reads: &str| {
        let mut v: serde_json::Value = serde_json::from_str(OPS).unwrap();
        v["inbox"] = serde_json::from_str(source).unwrap();
        v["permissions"]["reads"] = serde_json::from_str(reads).unwrap();
        read_kit_json(&v.to_string())
    };
    let ok = r#"[{"id": "a", "label": "x", "kind": "endpoint", "path": "/studio-fx-env/v1/inbox/deploys"}]"#;
    let reads = r#"["GET /studio-fx-env/v1/inbox/deploys"]"#;
    let m = endpoint(ok, reads).unwrap();
    assert_eq!(m.inbox[0].kind(), INBOX_KIND_ENDPOINT);
    assert!(
        endpoint(ok, "[]").is_err(),
        "a route the administrator was not shown"
    );
    for bad in [
        r#"[{"id": "a", "label": "x", "kind": "endpoint"}]"#,
        r#"[{"id": "a", "label": "x", "kind": "endpoint", "path": "https://evil.example/v1/x"}]"#,
        r#"[{"id": "a", "label": "x", "kind": "endpoint", "path": "/studio-fx-env/v1/x?all=1"}]"#,
        r#"[{"id": "a", "label": "x", "kind": "endpoint", "path": "/studio-fx-env/v1/{id}"}]"#,
        r#"[{"id": "a", "label": "x", "kind": "endpoint", "path": "/studio-fx-env/v1/../v2"}]"#,
        r#"[{"id": "a", "label": "x", "kind": "endpoint", "path": "/studio-fx-env/v1/inbox/deploys", "query": {"type": "project"}}]"#,
        r#"[{"id": "a", "label": "x", "kind": "webhook", "path": "/studio-fx-env/v1/inbox/deploys"}]"#,
        r#"[{"id": "a", "label": "x", "path": "/studio-fx-env/v1/inbox/deploys"}]"#,
    ] {
        assert!(
            endpoint(
                bad,
                r#"["GET /studio-fx-env/v1/inbox/deploys", "GET https://evil.example/v1/x", "GET /studio-fx-env/v1/x?all=1", "GET /studio-fx-env/v1/{id}", "GET /studio-fx-env/v1/../v2"]"#
            )
            .is_err(),
            "{bad}"
        );
    }
    // The model overlay is read and checked with the manifest.
    assert!(read_kit_json(&with("model", r#"{"types": [{"name": "Bad Name"}]}"#)).is_err());
    assert!(read_kit_json(&with("model", r#"{"tables": []}"#)).is_err());
    assert!(read_kit_json(&with("manifest_version", "\"2\"")).is_err());
    assert!(read_kit_json("not json").is_err());
}

const TOML_TWO: &str = r#"
manifest_version = "1.0"

[[kits]]
slug = "prd"
name = "Product requirements"

[[kits.resources]]
id = "t"
install_path = "artifacts/PRD/template.md"
type = "file"

[kits.resources.artifacts.PRD]
x = 1

[[kits]]
slug = "adr"
name = "Decisions"
"#;

#[test]
fn a_cf_studio_kit_toml_brings_material_for_one_kit() {
    assert_eq!(
        toml_kits(TOML_TWO),
        [
            ("prd".to_owned(), "Product requirements".to_owned()),
            ("adr".to_owned(), "Decisions".to_owned())
        ]
    );
    // Several kits: the caller says which.
    assert!(read_cf_studio_kit(TOML_TWO, None).is_err());
    let m = read_cf_studio_kit(TOML_TWO, Some("prd")).unwrap();
    assert_eq!(m.name, "Product requirements");
    assert_eq!(m.levels, ["project"]);
    assert_eq!(m.material[0].path, "artifacts/PRD/template.md");
    assert_eq!(m.kinds, ["PRD"]);
    assert!(m.model.is_none());
    assert!(read_cf_studio_kit(TOML_TWO, Some("nope")).is_err());
    assert!(read_cf_studio_kit("", None).is_err());
}

/// A built-in project type whose model is its subtypes of Project and
/// nothing else (ADR-0073): every organization carries it, so it is still
/// installed for one project. A built-in kit's endpoint sources are its
/// gear's routes; the catalogue and the kit.json agree.
#[test]
fn a_built_in_project_type_s_model_is_its_types_and_the_catalogue_agrees() {
    let _kits = fake_kits();
    let m = builtin_manifest(GLASS).expect("compiled in");
    assert_eq!(m.levels, ["organization", "project"]);
    let overlay = overlay_of(&m).unwrap().expect("a project type");
    assert_eq!(overlay.types.len(), 2);
    assert_eq!(overlay.project_subtypes().len(), 2);
    assert!(overlay.fields.is_empty() && overlay.relations.is_empty() && overlay.tabs.is_empty());
    let notes = builtin_manifest(NOTES).expect("compiled in");
    let sources: Vec<(&str, &str, Option<&str>)> = notes
        .inbox
        .iter()
        .map(|s| (s.id.as_str(), s.kind(), s.path.as_deref()))
        .collect();
    assert_eq!(
        sources,
        [(
            "fx-notes-review",
            INBOX_KIND_ENDPOINT,
            Some("/studio-fx-notes/v1/inbox")
        )]
    );
    let catalogue = crate::kit_registry::service::builtin_catalogue();
    for m in [m, notes] {
        let kit = catalogue.iter().find(|k| k.slug == m.slug).unwrap();
        assert_eq!(kit.levels, m.levels, "the catalogue and the kit.json agree");
        assert_eq!(kit.name, m.name);
    }
}

#[test]
fn a_kit_json_names_the_kits_it_requires() {
    let body = r#"{"slug": "ops-runbooks", "name": "Ops", "levels": ["project"],
                   "requires": ["fx-specs"]}"#;
    let m = read_kit_json(body).unwrap();
    assert_eq!(m.requires, ["fx-specs"]);
    assert_eq!(contents_of(&m).requires, ["fx-specs"]);
    for (bad, why) in [
        (r#"["ops-runbooks"]"#, "itself"),
        (r#"["fx-specs", "fx-specs"]"#, "twice"),
        (r#"["Fx-Specs"]"#, "lowercase"),
    ] {
        let body = body.replace(r#"["fx-specs"]"#, bad);
        let err = read_kit_json(&body).unwrap_err();
        assert!(err.contains(why), "{bad}: {err}");
    }
}

#[test]
fn a_kit_json_names_its_bundles_screen_needs_and_inbox_destinations() {
    let body = r#"{
      "slug": "ops-runbooks", "name": "Ops", "levels": ["project"],
      "mfe": ["mfe/runbooks"],
      "screens": [{"kind": "tab", "level": "project", "label": "Runbooks",
                   "route": "/projects/runbooks", "needs": ["gts.cf.studio.domain.milestone.v1~"]}],
      "mcp_tools": [{"name": "runbook_run"}],
      "inbox": [{"id": "due", "label": "Due",
                 "query": {"type": "runbook"},
                 "destination": {"route": "/projects/runbooks", "mcp_tool": "runbook_run"}}]
    }"#;
    let m = read_kit_json(body).unwrap();
    let c = contents_of(&m);
    assert_eq!(c.mfe, ["mfe/runbooks"]);
    assert_eq!(c.screens[0].needs, ["gts.cf.studio.domain.milestone.v1~"]);
    // A bare entity id is not a need (ADR-0071 §5).
    let bare = body.replace("gts.cf.studio.domain.milestone.v1~", "milestone");
    assert!(read_kit_json(&bare).unwrap_err().contains("GTS id"));
    let d = c.inbox[0].destination.as_ref().unwrap();
    assert_eq!(d.route.as_deref(), Some("/projects/runbooks"));
    assert_eq!(d.mcp_tool.as_deref(), Some("runbook_run"));

    let bad_mfe = body.replace("mfe/runbooks", "dist/runbooks");
    assert!(
        read_kit_json(&bad_mfe)
            .unwrap_err()
            .contains("mfe/<package>")
    );
    let bad_route = body.replace(
        r#""destination": {"route": "/projects/runbooks""#,
        r#""destination": {"route": "/projects/elsewhere""#,
    );
    assert!(
        read_kit_json(&bad_route)
            .unwrap_err()
            .contains("screens[].route")
    );
    let bad_tool = body.replace(r#""mcp_tool": "runbook_run""#, r#""mcp_tool": "nope""#);
    assert!(read_kit_json(&bad_tool).unwrap_err().contains("mcp_tools"));
}

#[test]
fn a_studio_source_is_one_studio_reads_and_its_kit_declares() {
    let studio = |source: &str| {
        let mut v: serde_json::Value = serde_json::from_str(OPS).unwrap();
        v["inbox"] = serde_json::from_str(source).unwrap();
        read_kit_json(&v.to_string())
    };
    // One no gear of this build registers is not one.
    assert!(studio(r#"[{"id": "fx-anything", "label": "x", "kind": "studio"}]"#).is_err());
    // Studio's own sources are what the kits' gears of this build register
    // (`studio_kit_ports::inbox::InboxSource`): one of them, by its id.
    let Some(id) = studio_kit_ports::inbox::sources().map(|s| s.id).min() else {
        return;
    };
    let source = |extra: serde_json::Value| {
        let mut s = serde_json::json!({"id": id, "label": "x", "kind": "studio"});
        for (k, v) in extra.as_object().unwrap() {
            s[k] = v.clone();
        }
        studio(&serde_json::json!([s]).to_string())
    };
    let m = source(serde_json::json!({})).unwrap();
    assert_eq!(m.inbox[0].kind(), INBOX_KIND_STUDIO);
    // Studio reads it: a kit says nothing of how.
    for extra in [
        serde_json::json!({"path": "/studio-fx-notes/v1/inbox"}),
        serde_json::json!({"query": {"type": "document"}}),
        serde_json::json!({"title": "{title}"}),
    ] {
        assert!(source(extra.clone()).is_err(), "{extra}");
    }
}

/// Every source of Studio's own a gear of this build registers is declared,
/// as a `studio` source, by the built-in kit that turns it on (ADR-0070 §7):
/// whichever kits are linked.
#[test]
fn every_registered_studio_source_is_a_built_in_kit_s() {
    for registered in studio_kit_ports::inbox::sources() {
        assert!(
            builtin_manifests_ref().iter().any(|m| m
                .inbox
                .iter()
                .any(|s| s.id == registered.id && s.kind() == INBOX_KIND_STUDIO)),
            "{} (registered by {}) is no built-in kit's `studio` source",
            registered.id,
            registered.gear
        );
    }
}

/// OPS with `key` set to the JSON `value`.
fn ops_with(key: &str, value: &str) -> Result<KitManifest, String> {
    let mut v: serde_json::Value = serde_json::from_str(OPS).unwrap();
    v[key] = serde_json::from_str(value).unwrap();
    read_kit_json(&v.to_string())
}

#[test]
fn a_kit_files_itself_under_one_of_the_library_s_categories() {
    // The library's sections, read from the kit, so the portal names none.
    let m = ops_with("category", r#""delivery""#).unwrap();
    assert_eq!(m.category.as_deref(), Some("delivery"));
    assert_eq!(read_kit_json(OPS).unwrap().category, None);
    for bad in [r#""Delivery""#, r#""other""#, r#""""#, r#""ops""#] {
        let why = ops_with("category", bad).unwrap_err();
        assert!(why.contains("category"), "{bad}: {why}");
    }
}

#[test]
fn the_catalogue_carries_each_built_in_kit_s_category() {
    let catalogue = crate::kit_registry::service::builtin_catalogue();
    let manifests = builtin_manifests_ref();
    // The built-in kits file themselves: the library has sections to show.
    assert!(manifests.iter().any(|m| m.category.is_some()));
    for m in manifests {
        let listed = catalogue.iter().find(|k| k.slug == m.slug).expect("listed");
        assert_eq!(listed.category, m.category, "{}", m.slug);
    }
}

#[test]
fn an_inbox_source_names_the_events_that_move_it() {
    let m = ops_with(
        "inbox",
        r#"[{"id": "stale-runbooks", "label": "x", "moves_on": ["review_request", "task_run"]}]"#,
    )
    .unwrap();
    assert_eq!(m.inbox[0].moves_on, ["review_request", "task_run"]);
    // Not written back when empty, so a stored manifest reads the same.
    assert!(
        !serde_json::to_string(&read_kit_json(OPS).unwrap().inbox[0])
            .unwrap()
            .contains("moves_on")
    );
    for bad in [
        r#"["Review_Request"]"#,
        r#"["review-request"]"#,
        r#"[""]"#,
        r#"["a","b","c","d","e","f","g","h","i"]"#,
    ] {
        let source = format!(r#"[{{"id": "stale-runbooks", "label": "x", "moves_on": {bad}}}]"#);
        let why = ops_with("inbox", &source).unwrap_err();
        assert!(why.contains("moves_on"), "{bad}: {why}");
    }
}

#[test]
fn a_next_step_carries_its_words_in_other_languages() {
    let body = TYPED.replace(
        r#""label": "Connect the data room","#,
        r#""label": "Connect the data room",
                    "labels": {"ru": "Подключите комнату данных", "pt-BR": "Conecte a sala"},
                    "descriptions": {"ar": "اربط غرفة البيانات"},"#,
    );
    let m = read_kit_json(&body).unwrap();
    let step = &m.project_creation.as_ref().unwrap().next_steps[0];
    assert_eq!(step.labels["ru"], "Подключите комнату данных");
    assert_eq!(step.descriptions["ar"], "اربط غرفة البيانات");
    for (from, to) in [
        (r#""ru": "Подключите комнату данных""#, r#""russian": "x""#),
        (r#""ru": "Подключите комнату данных""#, r#""RU": "x""#),
        (r#""ru": "Подключите комнату данных""#, r#""ru": " ""#),
    ] {
        let why = read_kit_json(&body.replace(from, to)).unwrap_err();
        assert!(why.contains("labels"), "{to}: {why}");
    }
    let long = format!(r#""ar": "{}""#, "x".repeat(401));
    let why = read_kit_json(&body.replace(r#""ar": "اربط غرفة البيانات""#, &long)).unwrap_err();
    assert!(why.contains("descriptions"), "{why}");
    assert!(language_code_ok("ru") && language_code_ok("pt-BR") && language_code_ok("es-419"));
    assert!(!language_code_ok("r") && !language_code_ok("ru-ru") && !language_code_ok("ru_RU"));
}

/// OPS with `icon` and, when given, the bundles it declares.
fn with_icon(icon: &str, mfe: &[&str]) -> Result<KitManifest, String> {
    let mut v: serde_json::Value = serde_json::from_str(OPS).unwrap();
    v["icon"] = icon.into();
    if !mfe.is_empty() {
        v["mfe"] = mfe.to_vec().into();
    }
    read_kit_json(&v.to_string())
}

#[test]
fn a_kit_names_its_icon_by_lucide_name() {
    let m = with_icon("lucide:book-open", &[]).unwrap();
    assert_eq!(m.icon.as_deref(), Some("lucide:book-open"));
    assert_eq!(
        kit_icon("lucide:book-open", &[]),
        Ok(KitIcon::Lucide("book-open"))
    );
    for bad in [
        "lucide:",
        "lucide:Book",
        "lucide:book open",
        "lucide:-x",
        "iconify:mdi-home",
    ] {
        assert!(with_icon(bad, &[]).is_err(), "{bad}");
    }
}

#[test]
fn a_kit_names_an_svg_in_a_bundle_it_declares() {
    let m = with_icon("mfe/runbooks/icons/kit.svg", &["mfe/runbooks"]).unwrap();
    assert_eq!(
        kit_icon(m.icon.as_deref().unwrap(), &m.mfe),
        Ok(KitIcon::Bundled {
            package: "runbooks",
            file: "icons/kit.svg"
        })
    );
    // A bundle the kit does not declare, or a file that is not an SVG.
    assert!(with_icon("mfe/other/kit.svg", &["mfe/runbooks"]).is_err());
    assert!(with_icon("mfe/runbooks/kit.svg", &[]).is_err());
    assert!(with_icon("mfe/runbooks/kit.png", &["mfe/runbooks"]).is_err());
    assert!(with_icon("mfe/runbooks/remoteEntry.js", &["mfe/runbooks"]).is_err());
    assert!(with_icon("runbooks/kit.svg", &["mfe/runbooks"]).is_err());
}

#[test]
fn a_bundled_icon_never_leaves_its_bundle() {
    for escaping in [
        "mfe/runbooks/../../kit.json.svg",
        "mfe/runbooks/../secret.svg",
        "mfe/runbooks//kit.svg",
        "mfe/runbooks/.hidden/kit.svg",
        "mfe/runbooks/%2e%2e/kit.svg",
        "/mfe/runbooks/kit.svg",
        "mfe/../runbooks/kit.svg",
        "mfe/runbooks/",
    ] {
        assert!(
            with_icon(escaping, &["mfe/runbooks"]).is_err(),
            "{escaping} is refused"
        );
    }
}

#[test]
fn builtin_kits_name_their_icon_once() {
    for kit in super::super::service::builtin_catalogue() {
        let icon = kit
            .icon
            .as_deref()
            .unwrap_or_else(|| panic!("`{}` has an icon", kit.slug));
        assert!(
            matches!(kit_icon(icon, &[]), Ok(KitIcon::Lucide(_))),
            "`{}`: {icon}",
            kit.slug
        );
        if let Some(manifest) = builtin_manifest(&kit.slug) {
            assert_eq!(
                manifest.icon.as_deref(),
                Some(icon),
                "`{}`: its kit.json and the catalogue name one icon",
                kit.slug
            );
        }
    }
}

#[test]
fn a_model_says_its_types_fields_relations_and_tabs_by_model_id() {
    // Its own `stage` with declared fields, a type moved out of the core
    // (adopted by id, fields and relations as the core had them), fields on
    // `project`, and a tab it writes.
    let c = contents_of(&read_kit_json(PLAN).unwrap());
    let stage = c.types.iter().find(|t| t.id == "fx-plan-stage");
    let stage = stage.expect("a kit's own type is `<slug>-<name>`");
    assert!(!stage.adopts);
    assert!(!stage.fields.is_empty());
    assert!(
        stage
            .fields
            .iter()
            .all(|f| f.origin == ORIGIN_KIT && f.on.is_none())
    );

    let checkpoint = c.types.iter().find(|t| t.id == "fx-checkpoint");
    let checkpoint = checkpoint.expect("declared by id");
    assert!(checkpoint.adopts, "a type the core has is adopted");
    assert!(!checkpoint.fields.is_empty());
    assert!(checkpoint.fields.iter().all(|f| f.origin == ORIGIN_CORE));
    assert!(
        c.model.relations.iter().any(|r| r.on == "fx-checkpoint"
            && r.target == "project"
            && r.label.as_deref() == Some("tracks")),
        "a moved type's relations are edges, labelled"
    );
    assert!(
        c.model
            .fields
            .iter()
            .any(|f| f.on.as_deref() == Some("project")
                && f.name == "stage"
                && f.origin == ORIGIN_KIT)
    );
    // The stage is a field of the project: no project tab lists the `stage`
    // type's objects. A `shows` relation the kit moved out of the core is a
    // tab, not an edge.
    assert!(
        !c.model
            .tabs
            .iter()
            .any(|t| t.level == "project" && t.target == "fx-plan-stage")
    );
    assert!(
        c.model
            .tabs
            .iter()
            .any(|t| t.level == "workspace" && t.label == "Stages and checkpoints")
    );
    assert!(
        !c.model
            .relations
            .iter()
            .any(|r| r.verb.as_deref() == Some("shows"))
    );
}

#[test]
fn a_kit_without_a_model_brings_no_model() {
    let m = read_kit_json(r#"{"slug": "plain", "name": "Plain"}"#).unwrap();
    let c = contents_of(&m);
    assert!(c.types.is_empty());
    assert_eq!(c.model, KitModel::default());
}

/// A manifest with `gears` (and `writes`) as given.
fn with_gears(gears: serde_json::Value, writes: &[&str]) -> Result<KitManifest, String> {
    read_kit_json(
        &serde_json::json!({
            "slug": "claims", "name": "Claims",
            "permissions": {"writes": writes},
            "gears": gears,
        })
        .to_string(),
    )
}

#[test]
fn a_kit_claims_a_gears_types_tools_and_write_routes() {
    let m = with_gears(
        serde_json::json!([{
            "gear": "studio-fx-usage",
            "types": ["budget"],
            "mcp_tools": ["budget_set"],
            "routes": ["PUT /studio-fx-usage/v1/budgets"],
            "sync_only_with_kit": true
        }]),
        &["PUT /studio-fx-usage/v1/budgets"],
    )
    .unwrap();
    assert_eq!(m.gears[0].types, ["budget"]);
    assert!(m.gears[0].sync_only_with_kit);
    let c = contents_of(&m);
    assert_eq!(c.gears, m.gears);
    assert!(
        c.mcp_tools.iter().any(|t| t.name == "budget_set"),
        "a claimed tool is one of the kit's tools"
    );
    // Off by default, and written back as it was read.
    let plain = with_gears(serde_json::json!([{"gear": "studio-fx-usage"}]), &[]).unwrap();
    assert!(!plain.gears[0].sync_only_with_kit);
    let back = serde_json::to_value(&plain).unwrap();
    assert_eq!(
        back["gears"],
        serde_json::json!([{"gear": "studio-fx-usage"}])
    );
    assert!(
        serde_json::to_value(read_kit_json(OPS).unwrap())
            .unwrap()
            .get("gears")
            .is_none()
    );
}

#[test]
fn a_claim_is_refused_when_it_names_no_write_route_of_its_gear() {
    let refused =
        |gears: serde_json::Value, writes: &[&str]| with_gears(gears, writes).expect_err("refused");
    // A read is never claimed.
    assert!(
        refused(
            serde_json::json!([{"gear": "studio-fx-usage", "routes": ["GET /studio-fx-usage/v1/budgets"]}]),
            &[],
        )
        .contains("reads are not claimed")
    );
    // Another gear's route.
    assert!(
        refused(
            serde_json::json!([{"gear": "studio-fx-usage", "routes": ["PUT /studio-fx-reports/v1/x"]}]),
            &["PUT /studio-fx-reports/v1/x"],
        )
        .contains("not a route of `studio-fx-usage`")
    );
    // A claimed route is one the kit writes.
    assert!(
        refused(
            serde_json::json!([{"gear": "studio-fx-usage", "routes": ["PUT /studio-fx-usage/v1/budgets"]}]),
            &[],
        )
        .contains("permissions.writes")
    );
    // Twice, or under a name that is not a gear's.
    assert!(
        refused(
            serde_json::json!([{"gear": "studio-fx-usage", "types": ["budget", "budget"]}]),
            &[],
        )
        .contains("claimed twice")
    );
    assert!(
        refused(
            serde_json::json!([{"gear": "studio-fx-usage"}, {"gear": "studio-fx-usage"}]),
            &[]
        )
        .contains("named twice")
    );
    assert!(refused(serde_json::json!([{"gear": "usage"}]), &[]).contains("gear's name"));
    assert!(
        refused(
            serde_json::json!([{"gear": "studio-fx-usage", "unknown": []}]),
            &[]
        )
        .contains("does not read")
    );
}

const TYPED: &str = r#"{
  "slug": "deals",
  "name": "Deals",
  "description": "Mergers and acquisitions",
  "levels": ["project"],
  "model": {"types": [{"name": "project", "extends": "project", "label": "Deal",
                       "description": "A deal worked as a project"}]},
  "project_creation": {
    "mode": "modernize",
    "steps": ["sources"],
    "next_steps": [{"id": "connect-data-room", "label": "Connect the data room",
                    "route": "/projects/sources", "done_when": "repos"}]
  }
}"#;

#[test]
fn a_kit_is_a_project_type_by_the_subtype_of_project_its_model_derives() {
    let m = read_kit_json(TYPED).unwrap();
    let t = m.project_subtype().expect("a project type");
    assert_eq!(t.entity, "deals-project");
    assert_eq!(
        t.gts,
        "gts.cf.studio.domain.project.v1~cf.studio.kit_deals.project.v1~"
    );
    assert_eq!(
        (t.name.as_str(), t.description.as_str()),
        ("Deal", "A deal worked as a project")
    );
    assert_eq!(t.creation_mode(), "modernize");
    assert!(t.creation_takes("sources"));
    assert!(!t.creation_takes("prd"));
    // Without the section every optional step is the request's to ask for.
    let bare = read_kit_json(&TYPED.replace(
        r#""project_creation": {
    "mode": "modernize",
    "steps": ["sources"],
    "next_steps": [{"id": "connect-data-room", "label": "Connect the data room",
                    "route": "/projects/sources", "done_when": "repos"}]
  }"#,
        r#""project_type": true"#,
    ))
    .unwrap();
    let bare = bare.project_subtype().expect("a project type");
    assert!(bare.creation_takes("prd") && bare.creation_takes("repository"));
    assert_eq!(bare.creation_mode(), "greenfield");
    // The built-in types are such kits, and nothing else built in is.
    {
        let _kits = fake_kits();
        for slug in [DEAL, GLASS] {
            let kit = project_type_kit(slug).expect(slug);
            assert!(kit.project_subtype().is_some());
            assert!(
                kit.project_creation
                    .is_some_and(|c| !c.next_steps.is_empty())
            );
        }
        let types: Vec<String> = project_type_kits().map(|k| k.slug).collect();
        assert_eq!(types, [DEAL, GLASS]);
    }
    // A kit may declare several (ADR-0073 Amendment 3).
    let two = read_kit_json(&TYPED.replace(
        r#""description": "A deal worked as a project"}]"#,
        r#""description": "A deal worked as a project"},
                       {"name": "fund", "extends": "project", "label": "Fund",
                        "fields": [{"name": "vintage", "type": "number?"}]}]"#,
    ))
    .expect("two project types");
    let subtypes = two.project_subtypes();
    let keys: Vec<&str> = subtypes.iter().map(|t| t.key.as_str()).collect();
    assert_eq!(keys, ["project", "fund"]);
    assert_eq!(
        subtypes[1].gts,
        "gts.cf.studio.domain.project.v1~cf.studio.kit_deals.fund.v1~"
    );
    // Without its own creation a type takes the kit's.
    assert_eq!(subtypes[1].creation_mode(), "modernize");
    // A built-in kit's two, offered alike (sharing is the vendor
    // organization's, ADR-0073 Amendment 4, not a project type's).
    let _kits = fake_kits();
    let glass = project_type_kit(GLASS).expect(GLASS);
    let names: Vec<String> = glass
        .project_subtypes()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(names, ["Work on glass", "Existing glass"]);
}

/// Every built-in project type, whichever kits are linked, says how a
/// project of it is created and what to do next: what the project creation
/// screen and the project's next steps read.
#[test]
fn every_built_in_project_type_says_its_creation_and_next_steps() {
    for kit in every_project_type_kit() {
        assert!(kit.project_subtype().is_some(), "{}", kit.slug);
        assert!(
            kit.project_creation
                .as_ref()
                .is_some_and(|c| !c.next_steps.is_empty()),
            "{}: a built-in project type names its next steps",
            kit.slug
        );
    }
}

#[test]
fn a_project_types_creation_is_checked() {
    let refused = |from: &str, to: &str| {
        let body = TYPED.replace(from, to);
        assert_ne!(body, TYPED, "{from}");
        read_kit_json(&body).expect_err(to)
    };
    // The flag is a cache of the model: it is refused without a subtype.
    assert!(
        read_kit_json(r#"{"slug": "x", "name": "X", "levels": ["project"], "project_type": true}"#)
            .unwrap_err()
            .contains("derives no type")
    );
    assert!(
        refused(r#""levels": ["project"]"#, r#""levels": ["organization"]"#)
            .contains("project level")
    );
    assert!(refused(r#""mode": "modernize""#, r#""mode": "import""#).contains("mode"));
    assert!(
        refused(
            r#""steps": ["sources"]"#,
            r#""steps": ["sources", "sources"]"#
        )
        .contains("twice")
    );
    assert!(refused(r#""steps": ["sources"]"#, r#""steps": ["deploy"]"#).contains("none of"));
    assert!(refused(r#""steps": ["sources"]"#, r#""steps": ["scaffold"]"#).contains("repository"));
    assert!(refused(r#""done_when": "repos""#, r#""done_when": "deployed""#).contains("done_when"));
    // `field:<name>` names a field of the kit's own project type.
    assert!(
        refused(r#""done_when": "repos""#, r#""done_when": "field:thesis""#)
            .contains("names no field")
    );
    let with_field = TYPED
        .replace(
            r#""description": "A deal worked as a project"}]}"#,
            r#""description": "A deal worked as a project",
                       "fields": [{"name": "thesis", "type": "string?"}]}]}"#,
        )
        .replace(r#""done_when": "repos""#, r#""done_when": "field:thesis""#);
    assert!(read_kit_json(&with_field).is_ok());
    assert!(refused(r#""route": "/projects/sources""#, r#""route": "projects""#).contains("route"));
    assert!(refused(r#""id": "connect-data-room""#, r#""id": "Connect""#).contains("id"));
    // `project_types` names the kit's own project types, each once, and
    // each creation passes on its own.
    let two = TYPED.replace(
        r#""description": "A deal worked as a project"}]"#,
        r#""description": "A deal worked as a project"},
                       {"name": "fund", "extends": "project", "label": "Fund"}]"#,
    );
    let with_types = |entries: &str| {
        two.replace(
            r#""project_creation": {"#,
            &format!(
                r#""project_types": {entries},
  "project_creation": {{"#
            ),
        )
    };
    assert!(read_kit_json(&with_types(r#"[{"type": "fund"}]"#)).is_ok());
    // The grant it once took (ADR-0073 Amendment 3) is read and ignored
    // (Amendment 4): it offers the type to every organization, and is not
    // written back.
    let legacy = read_kit_json(&with_types(r#"[{"type": "fund", "granted": true}]"#)).unwrap();
    assert_eq!(legacy.project_types[0].legacy_granted, Some(true));
    assert!(
        !serde_json::to_string(&legacy.project_types[0])
            .unwrap()
            .contains("granted")
    );
    assert!(
        read_kit_json(&with_types(r#"[{"type": "nope"}]"#))
            .unwrap_err()
            .contains("is no type")
    );
    assert!(
        read_kit_json(&with_types(r#"[{"type": "fund"}, {"type": "fund"}]"#))
            .unwrap_err()
            .contains("twice")
    );
    assert!(
        read_kit_json(&with_types(
            r#"[{"type": "fund", "project_creation": {"steps": ["deploy"]}}]"#
        ))
        .unwrap_err()
        .contains("project_types[0].project_creation")
    );
    // A kit that is no project type says nothing of a project's creation.
    assert!(
        read_kit_json(
            r#"{"slug": "x", "name": "X", "levels": ["project"],
                "project_creation": {"steps": ["prd"]}}"#
        )
        .unwrap_err()
        .contains("only a project type")
    );
}

/// Every built-in kit names its own version (kit isolation, P0, 2026-12-01):
/// `MAJOR.MINOR.PATCH`, the step towards releasing a kit on its own. Until
/// the catalogue reads it, it is Studio's, the version a built-in kit is
/// installed at (`service::BUILTIN_VERSION`); a kit that moves on is changed
/// here together with the catalogue.
#[test]
fn every_built_in_kit_names_its_version() {
    let semver = |v: &str| {
        let parts: Vec<&str> = v.split('.').collect();
        parts.len() == 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    };
    for kit in crate::kit_registry::service::builtin_catalogue() {
        let manifest = builtin_manifest(&kit.slug)
            .unwrap_or_else(|| panic!("builtin/{}.kit.json does not read", kit.slug));
        let version = manifest
            .version
            .unwrap_or_else(|| panic!("builtin/{}.kit.json names no version", kit.slug));
        assert!(
            semver(&version),
            "builtin/{}.kit.json: version `{version}` is not MAJOR.MINOR.PATCH",
            kit.slug
        );
        assert_eq!(
            version,
            crate::kit_registry::service::BUILTIN_VERSION,
            "builtin/{}.kit.json: a built-in kit is installed at Studio's version until the catalogue reads its own",
            kit.slug
        );
    }
}

/// #1200: a kit's `studio` range, held against a Studio version.
#[test]
fn a_studio_range_admits_the_versions_it_names() {
    assert!(studio_range_admits(None, "0.1.0"));
    assert!(studio_range_admits(Some(">=0.1.0, <0.3.0"), "0.2.5"));
    assert!(!studio_range_admits(Some(">=0.1.0, <0.3.0"), "0.3.0"));
    assert!(studio_range_admits(Some("^0.1"), "0.1.9"));
    assert!(!studio_range_admits(Some("^0.1"), "0.2.0"));
    assert!(!studio_range_admits(Some("not a range"), "0.1.0"));
    // This Studio's own version is one a range can name.
    assert!(studio_admits(Some(&format!("={STUDIO_VERSION}"))));
}

/// #1200: every built-in kit that names a `studio` range runs in this Studio:
/// they are built with it.
#[test]
fn every_builtin_kit_runs_in_this_studio() {
    for m in builtin_manifests_ref() {
        assert!(
            studio_admits(m.studio.as_deref()),
            "{}: `studio` {:?} does not admit {STUDIO_VERSION}",
            m.slug,
            m.studio
        );
    }
}

/// #1200: each kit crate registers its own `kit.json`
/// (`studio_kit_ports::composition::LinkedKit`); the library lists them in
/// the order the assembly registers (`LibraryOrder`), then the ones it does
/// not order, by slug, each slug once whatever the order they were linked in.
#[test]
fn linked_kits_are_listed_in_the_library_order_then_by_slug() {
    const FIRST: &str = r#"{"slug": "first", "name": "First"}"#;
    const SECOND: &str = r#"{"slug": "second", "name": "Second"}"#;
    const PARTNER: &str = r#"{"slug": "partner", "name": "Partner", "studio": ">=0.1.0"}"#;
    const ANOTHER: &str = r#"{"slug": "another", "name": "Another"}"#;
    const AGAIN: &str = r#"{"slug": "second", "name": "Second again"}"#;
    let order = ["second", "first", "absent"];
    let index = in_library_order(&order, [PARTNER, FIRST, AGAIN, ANOTHER, SECOND, PARTNER]);
    assert_eq!(
        index.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(),
        ["second", "first", "another", "partner"]
    );
    // The same slug twice: the text that sorts first, whatever the link order.
    assert_eq!(index[0].1, AGAIN);
    let reversed = in_library_order(&order, [SECOND, ANOTHER, AGAIN, FIRST, PARTNER]);
    assert_eq!(index, reversed);
    // No order registered: every kit by slug.
    assert_eq!(
        in_library_order(&[], [SECOND, FIRST])
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
}

/// #1200: whatever kit crates this build links register their own
/// `kit.json`, as a kit at a git tag would; Studio lists each once. (That a
/// kit's crate registers it is tested in the crate.)
#[test]
fn a_linked_kit_s_kit_json_is_listed_once() {
    for body in studio_kit_ports::composition::linked_kits() {
        let slug =
            serde_json::from_str::<serde_json::Value>(body).expect("a kit.json reads")["slug"]
                .as_str()
                .expect("a kit.json has a slug")
                .to_owned();
        assert_eq!(
            builtin_manifests_ref()
                .iter()
                .filter(|m| m.slug == slug)
                .count(),
            1,
            "{slug}"
        );
    }
}

/// The pilot's kit (ADR-0077 Amendment 2, decision 1).
const PHASE_KIT: &str = "project-lifecycle-phase";

/// One gear of `PHASE_KIT` named `id`, as its `kit.json` says it: two
/// routes, one MCP tool on one of them, a digest, resources, a database.
fn gear_named(id: &str) -> serde_json::Value {
    serde_json::json!({
        "gear": id,
        "package": {"name": "cf-kit-project-lifecycle", "version": "0.1.0"},
        "image": format!("sha256:{}", "0a".repeat(32)),
        "routes": [format!("GET /{id}/v1/project-phase"), format!("PUT /{id}/v1/project-phase")],
        "mcp_tools": [{"name": format!("{}_set", id.replace('-', "_")),
                       "route": format!("PUT /{id}/v1/project-phase")}],
        "resources": {"memory_mb": 128, "cpu_m": 100},
        "database": true
    })
}

fn pilot_gear() -> serde_json::Value {
    gear_named("kit-project-lifecycle-phase")
}

/// `PHASE_KIT`'s `kit.json` with these `run_gears`, read.
fn with_run_gears(gears: Vec<serde_json::Value>) -> Result<KitManifest, String> {
    read_kit_json(
        &serde_json::json!({
            "slug": PHASE_KIT, "name": "Project phase",
            "levels": ["organization", "project"],
            "run_gears": gears,
        })
        .to_string(),
    )
}

#[test]
fn a_kit_json_names_the_gears_it_runs() {
    let m = with_run_gears(vec![pilot_gear()]).unwrap();
    let g = &m.run_gears[0];
    assert_eq!(g.gear, "kit-project-lifecycle-phase");
    assert_eq!(g.package.name, "cf-kit-project-lifecycle");
    assert_eq!(g.package.version, "0.1.0");
    assert_eq!(g.routes.len(), 2);
    assert_eq!(g.mcp_tools[0].route, g.routes[1]);
    assert_eq!(
        g.resources,
        ManifestGearResources {
            memory_mb: 128,
            cpu_m: 100
        }
    );
    assert!(g.database);
    // What the kit is described by, and what a shelf keeps: the same.
    assert_eq!(contents_of(&m).run_gears, m.run_gears);
    let kept: KitManifest = serde_json::from_value(serde_json::to_value(&m).unwrap()).unwrap();
    assert_eq!(kept, m);
    // A kit without the section keeps no trace of it.
    assert!(serde_json::to_value(read_kit_json(OPS).unwrap()).unwrap()["run_gears"].is_null());

    // A lone gear may also take a name of its own; several gears each do.
    with_run_gears(vec![gear_named("kit-project-lifecycle-phase-main")]).unwrap();
    let two = with_run_gears(vec![
        gear_named("kit-project-lifecycle-phase-api"),
        gear_named("kit-project-lifecycle-phase-2"),
    ])
    .unwrap();
    assert_eq!(two.run_gears.len(), 2);
    // A route may take a parameter.
    let mut g = pilot_gear();
    g["routes"]
        .as_array_mut()
        .unwrap()
        .push("DELETE /kit-project-lifecycle-phase/v1/phases/{phase_id}".into());
    with_run_gears(vec![g]).unwrap();
}

/// Every rule of `run_gears`, one case each: what is changed of the pilot's
/// one gear, and what the refusal says.
#[test]
fn a_run_gear_that_does_not_check_is_refused() {
    type Change = fn(&mut serde_json::Value);
    let id = "kit-project-lifecycle-phase";
    let cases: &[(&str, Change, &str)] = &[
        (
            "another kit's id",
            |g| *g = gear_named("kit-other"),
            "is not `kit-project-lifecycle-phase`",
        ),
        (
            "a Studio gear's id",
            |g| *g = gear_named("studio-phase"),
            "is not `kit-project-lifecycle-phase`",
        ),
        (
            "a name that is not lowercase",
            |g| *g = gear_named("kit-project-lifecycle-phase-Main"),
            "is not `kit-",
        ),
        (
            "an empty name",
            |g| *g = gear_named("kit-project-lifecycle-phase-"),
            "is not `kit-",
        ),
        (
            "a name ending in `-`",
            |g| *g = gear_named("kit-project-lifecycle-phase-main-"),
            "ending in a letter",
        ),
        (
            "an id longer than a release name",
            |g| *g = gear_named(&format!("kit-project-lifecycle-phase-{}", "a".repeat(30))),
            "at most 53",
        ),
        (
            "a package that is not semver",
            |g| g["package"]["version"] = "latest".into(),
            "semver",
        ),
        (
            "a package that is not a name",
            |g| g["package"]["name"] = "Phase Kit".into(),
            "package's name",
        ),
        (
            "an image by tag",
            |g| g["image"] = "ghcr.io/acme/phase:latest".into(),
            "not a digest",
        ),
        (
            "an image digest in capitals",
            |g| g["image"] = format!("sha256:{}", "0A".repeat(32)).into(),
            "not a digest",
        ),
        (
            "a short digest",
            |g| g["image"] = "sha256:0a0a".into(),
            "not a digest",
        ),
        (
            "another hash",
            |g| g["image"] = format!("sha512:{}", "0a".repeat(64)).into(),
            "not a digest",
        ),
        (
            "a route of another gear",
            |g| g["routes"][0] = "GET /studio-kits/v1/catalog".into(),
            "not under the gear's own",
        ),
        (
            "a route of another version",
            |g| g["routes"][0] = "GET /kit-project-lifecycle-phase/v2/x".into(),
            "not under the gear's own",
        ),
        (
            "a method it does not take",
            |g| g["routes"][0] = "HEAD /kit-project-lifecycle-phase/v1/x".into(),
            "one of GET",
        ),
        (
            "a route without a method",
            |g| g["routes"][0] = "/kit-project-lifecycle-phase/v1/x".into(),
            "METHOD /path",
        ),
        (
            "a query string",
            |g| g["routes"][0] = "GET /kit-project-lifecycle-phase/v1/x?all=1".into(),
            "no query string",
        ),
        (
            "`..`",
            |g| {
                g["routes"][0] = "GET /kit-project-lifecycle-phase/v1/../../studio-kits/v1/x".into()
            },
            "no query string",
        ),
        (
            "an empty segment",
            |g| g["routes"][0] = "GET /kit-project-lifecycle-phase/v1/x/".into(),
            "no query string",
        ),
        (
            "the prefix alone",
            |g| g["routes"][0] = "GET /kit-project-lifecycle-phase/v1/".into(),
            "no query string",
        ),
        (
            "a malformed parameter",
            |g| g["routes"][0] = "GET /kit-project-lifecycle-phase/v1/{Id}".into(),
            "no query string",
        ),
        (
            "a route named twice",
            |g| {
                let first = g["routes"][0].clone();
                g["routes"][1] = first;
            },
            "named twice",
        ),
        (
            "a tool on no route of the gear",
            |g| g["mcp_tools"][0]["route"] = "PUT /kit-project-lifecycle-phase/v1/other".into(),
            "none of the gear's `routes`",
        ),
        (
            "a tool that is not a tool name",
            |g| g["mcp_tools"][0]["name"] = "Phase-Set".into(),
            "not a tool name",
        ),
        (
            "a tool named twice",
            |g| {
                let t = g["mcp_tools"][0].clone();
                g["mcp_tools"].as_array_mut().unwrap().push(t);
            },
            "named twice in the kit",
        ),
        (
            "too little memory",
            |g| g["resources"]["memory_mb"] = 32.into(),
            "resources",
        ),
        (
            "too much memory",
            |g| g["resources"]["memory_mb"] = 65536.into(),
            "resources",
        ),
        (
            "no CPU",
            |g| g["resources"]["cpu_m"] = 0.into(),
            "resources",
        ),
        (
            "no resources",
            |g| {
                g.as_object_mut().unwrap().remove("resources");
            },
            "does not read",
        ),
        (
            "no image",
            |g| {
                g.as_object_mut().unwrap().remove("image");
            },
            "does not read",
        ),
        (
            "no package",
            |g| {
                g.as_object_mut().unwrap().remove("package");
            },
            "does not read",
        ),
        (
            "a key it does not have",
            |g| g["replicas"] = 2.into(),
            "does not read",
        ),
    ];
    for &(case, change, says) in cases {
        let mut g = pilot_gear();
        change(&mut g);
        match with_run_gears(vec![g]) {
            Err(why) => assert!(why.contains(says), "{case}: {why}"),
            Ok(_) => panic!("{case}: read, though it should not ({id})"),
        }
    }
}

#[test]
fn a_kit_s_several_gears_each_name_themselves_once() {
    let refused = |gears: Vec<serde_json::Value>, says: &str| match with_run_gears(gears) {
        Err(why) => assert!(why.contains(says), "{why}"),
        Ok(m) => panic!("read: {:?}", m.run_gears),
    };
    // `kit-<slug>` is a lone gear's name.
    refused(
        vec![pilot_gear(), gear_named("kit-project-lifecycle-phase-api")],
        "a kit that runs several",
    );
    let api = gear_named("kit-project-lifecycle-phase-api");
    refused(
        vec![api.clone(), api.clone()],
        "named twice; one entry per gear",
    );
    // One tool name across the kit's gears.
    let mut web = gear_named("kit-project-lifecycle-phase-web");
    web["mcp_tools"][0]["name"] = api["mcp_tools"][0]["name"].clone();
    refused(vec![api, web], "named twice in the kit");
    refused(
        (0..=MAX_RUN_GEARS)
            .map(|i| gear_named(&format!("kit-project-lifecycle-phase-g{i}")))
            .collect(),
        "at most 8 gears",
    );
    // A tool the kit claims of a Studio gear is not also its gear's.
    let mut v: serde_json::Value = serde_json::json!({
        "slug": PHASE_KIT, "name": "Project phase", "levels": ["organization"],
        "gears": [{"gear": "studio-kits", "mcp_tools": ["kit_project_lifecycle_phase_set"]}],
        "run_gears": [pilot_gear()],
    });
    let why = read_kit_json(&v.to_string()).unwrap_err();
    assert!(why.contains("named twice in the kit"), "{why}");
    v["gears"][0]["mcp_tools"][0] = "fx_stage_read".into();
    read_kit_json(&v.to_string()).unwrap();
}

/// ADR-0077 Amendment 1: what an organization's kit may not bring, and what
/// it may (an `agent` function, screens, a model).
#[test]
fn own_code_names_gears_wasm_functions_and_services() {
    assert!(own_code(&read_kit_json(OPS).unwrap()).is_empty());
    let with = |key: &str, value: serde_json::Value| {
        let mut v: serde_json::Value = serde_json::from_str(OPS).unwrap();
        v[key] = value;
        own_code(&read_kit_json(&v.to_string()).unwrap())
    };
    assert_eq!(
        with(
            "functions",
            serde_json::json!([{"name": "add", "runtime": "wasm"}, {"name": "ask", "runtime": "agent"}])
        ),
        ["the `wasm` function `add`"]
    );
    assert_eq!(
        with("services", serde_json::json!([{"name": "indexer"}])),
        ["the service `indexer` (`services`)"]
    );
    assert_eq!(
        own_code(&with_run_gears(vec![pilot_gear()]).unwrap()),
        ["the gear `kit-project-lifecycle-phase` (`run_gears`)"]
    );
}

/// `kit-a-b` is kit `a`'s gear `b` and kit `a-b`'s only gear: the id rule
/// alone does not keep two kits apart, the shelf does.
#[test]
fn a_gear_another_kit_runs_is_taken() {
    let kit = |slug: &str, gear: &str| {
        read_kit_json(
            &serde_json::json!({
                "slug": slug, "name": slug, "levels": ["organization"],
                "run_gears": [{
                    "gear": gear, "package": {"name": "p", "version": "1.0.0"},
                    "image": format!("sha256:{}", "f".repeat(64)),
                    "resources": {"memory_mb": 64, "cpu_m": 10}
                }],
            })
            .to_string(),
        )
        .unwrap()
    };
    let a = kit("a", "kit-a-b");
    let a_b = kit("a-b", "kit-a-b");
    assert_eq!(
        run_gear_taken(&a, [&a_b]),
        Some(("kit-a-b".to_owned(), "a-b".to_owned()))
    );
    // Its own earlier version is not another kit.
    assert_eq!(run_gear_taken(&a, [&a]), None);
    assert_eq!(run_gear_taken(&a, [&kit("c", "kit-c")]), None);
}

/// ADR-0086 Amendment 4: what of a built-in kit reaches the organizations
/// that did not install it is named in its `every_organization`, and only
/// there: an `endpoint` Inbox source of its own and tools its `gears` claim,
/// each once. An organization's own kit reaches no other organization.
#[test]
fn every_organization_names_a_built_in_kit_s_endpoint_sources_and_claimed_tools() {
    let kit = |every: serde_json::Value| {
        serde_json::json!({
            "slug": "fx-share", "name": "Share", "levels": ["organization"],
            "inbox": [
                {"id": "invites", "label": "Invitations", "kind": "endpoint",
                 "path": "/studio-fx-share/v1/inbox"},
                {"id": "stale", "label": "Stale", "query": {"type": "fx-thing"}}
            ],
            "permissions": {"reads": ["GET /studio-fx-share/v1/inbox"]},
            "gears": [{"gear": "studio-fx-share",
                       "mcp_tools": ["fx_share_accept", "fx_share_start"]}],
            "every_organization": every,
        })
        .to_string()
    };
    let builtin = |every: serde_json::Value| read_manifest(&kit(every), Shelf::Builtin);
    let read = builtin(serde_json::json!({
        "inbox": ["invites"], "mcp_tools": ["fx_share_accept"]
    }))
    .unwrap();
    assert_eq!(read.every_organization.inbox, ["invites"]);
    assert_eq!(read.every_organization.mcp_tools, ["fx_share_accept"]);
    // Absent, or empty, is nothing, and is not written back.
    let none = builtin(serde_json::json!({})).unwrap();
    assert!(none.every_organization.is_empty());
    assert!(
        serde_json::to_value(&none)
            .unwrap()
            .get("every_organization")
            .is_none()
    );

    let refused = |every: serde_json::Value, says: &str| {
        let why = builtin(every).unwrap_err();
        assert!(why.contains(says), "{why}");
    };
    refused(
        serde_json::json!({"inbox": ["stale"]}),
        "only an `endpoint` source reaches",
    );
    refused(
        serde_json::json!({"inbox": ["nobody"]}),
        "none of the kit's inbox sources",
    );
    refused(
        serde_json::json!({"mcp_tools": ["fx_share_other"]}),
        "no MCP tool the kit's `gears` claim",
    );
    refused(
        serde_json::json!({"mcp_tools": ["fx_share_accept", "fx_share_accept"]}),
        "named twice",
    );
    refused(serde_json::json!({"anything": ["else"]}), "unknown field");
    // An organization's own kit, or one on the platform's shelf, does not
    // reach organizations that did not install it.
    let why = read_kit_json(&kit(serde_json::json!({"inbox": ["invites"]}))).unwrap_err();
    assert!(why.contains("only a kit built into Studio"), "{why}");
    read_kit_json(&kit(serde_json::json!({}))).unwrap();
}
