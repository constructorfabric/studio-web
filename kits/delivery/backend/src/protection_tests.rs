//! Build protection (#1306): the masking, the image check, the protected
//! Job and the deploy's runtime check.

use super::*;
use crate::protection_deploy::findings;
use crate::protection_image::{
    Finding, IMPORTS_ENV, TreeIndex, VendorImportRef, protect_job, protected_script, scan_tar,
};

const VENDOR: &str = "export function priceWithDiscount(order: Order): number {\n  \
                      const base = order.items.reduce((s, i) => s + i.price, 0);\n  \
                      return applyLoyaltyRules(base, order.customer);\n}\n";

fn index() -> ProtectedLines {
    let mut i = ProtectedLines::default();
    i.add(VENDOR);
    i
}

/// A compiler's code frame and a `RUN cat` both quote the code: every
/// quoted line is withheld, one placeholder for the run; what the tools
/// said in their own words stays.
#[test]
fn a_log_quoting_protected_code_is_masked_and_the_rest_stays() {
    let log = "#9 [build 4/6] RUN pnpm build\n\
               #9 1.204 src/price.ts:2:9 - error TS2339: Property 'price' does not exist\n\
               #9 1.204   2   const base = order.items.reduce((s, i) => s + i.price, 0);\n\
               #9 1.301 export function priceWithDiscount(order: Order): number {\n\
               > 3 |   return applyLoyaltyRules(base, order.customer);\n\
               #9 DONE 2.1s";
    let m = index().mask(log);
    assert!(!m.text.contains("order.items.reduce"), "{}", m.text);
    assert!(!m.text.contains("applyLoyaltyRules"), "{}", m.text);
    assert!(m.text.contains("error TS2339"), "{}", m.text);
    assert!(m.text.contains("#9 DONE 2.1s"), "{}", m.text);
    assert!(m.text.contains(WITHHELD), "{}", m.text);
    assert_eq!(m.withheld, 3, "{}", m.text);
    assert_eq!(m.text.matches(WITHHELD).count(), 1, "{}", m.text);
}

/// Short and common lines identify nothing: a log of them is untouched.
#[test]
fn short_lines_and_other_code_pass() {
    let log = "}\nreturn 0;\nconst other = somethingElse(entirely);";
    let m = index().mask(log);
    assert_eq!(m.text, log);
    assert_eq!(m.withheld, 0);
}

#[test]
fn secrets_are_removed_from_a_log() {
    let m = ProtectedLines::default().mask(&format!("token ghp_{}", "a".repeat(36)));
    assert_eq!(m.secrets, 1);
    assert!(m.text.contains("[secret removed]"));
}

#[test]
fn a_log_that_cannot_be_masked_is_withheld_whole() {
    assert_eq!(withheld_whole("any\nlines").text, WITHHELD_WHOLE);
    assert_eq!(withheld_whole("").text, "");
}

/// A file quoted at length is withheld as one block even when the index
/// does not know it: twenty code lines in a row, blank lines between them.
#[test]
fn a_long_code_block_is_withheld_whatever_file_it_is() {
    let mut log = String::from("#7 [build 5/6] RUN cat src/big-generated.ts\n");
    for i in 0..15 {
        log.push_str(&format!(
            "#7 0.12{i} export const value{i} = compute({i}, options);\n"
        ));
        if i % 5 == 0 {
            log.push_str("#7 0.130 \n");
        }
    }
    log.push_str("#7 0.140 function tail(state: State) {\n");
    for i in 0..5 {
        log.push_str(&format!(
            "#7 0.15{i}   return transform(state.items[{i}]);\n"
        ));
    }
    log.push_str("#7 DONE 0.2s");
    let m = mask_code_blocks(ProtectedLines::default().mask(&log));
    assert_eq!(m.blocks, 1, "{}", m.text);
    assert_eq!(m.withheld, 21, "{}", m.text);
    assert!(!m.text.contains("compute("), "{}", m.text);
    assert!(m.text.contains(BLOCK_WITHHELD), "{}", m.text);
    assert!(
        m.text.contains("RUN cat src/big-generated.ts"),
        "{}",
        m.text
    );
    assert!(m.text.contains("#7 DONE 0.2s"), "{}", m.text);
}

/// A code frame, a stack trace and a tool's own lines stay: they are
/// short, or not shaped like code.
#[test]
fn a_short_code_frame_a_stack_trace_and_tool_output_stay() {
    let mut log = String::from(
        "src/a.ts:3:5 - error TS2322: Type 'string' is not assignable\n\
         > 3 |   const total: number = order.name;\n\
         \x20   |     ^^^^^\n",
    );
    for i in 0..30 {
        log.push_str(&format!("    at handler{i} (/app/dist/server.js:{i}:7)\n"));
    }
    for i in 0..30 {
        log.push_str(&format!(
            "dist/assets/chunk-{i}.js   12.{i} kB | gzip: 4.1 kB\n"
        ));
    }
    let m = mask_code_blocks(ProtectedLines::default().mask(&log));
    assert_eq!(m.blocks, 0, "{}", m.text);
    assert_eq!(m.text, log);
}

/// The index's placeholders do not break a run of code: a block partly
/// known and partly not is withheld whole.
#[test]
fn a_block_around_indexed_lines_is_one_block() {
    let mut log = String::new();
    for i in 0..10 {
        log.push_str(&format!("import {{ part{i} }} from './parts/{i}';\n"));
    }
    log.push_str(VENDOR);
    for i in 0..10 {
        log.push_str(&format!("const step{i} = part{i}(base);\n"));
    }
    let m = mask_code_blocks(index().mask(&log));
    assert_eq!(m.blocks, 1, "{}", m.text);
    assert_eq!(m.text.trim(), BLOCK_WITHHELD, "{}", m.text);
}

#[test]
fn code_files_are_known_by_their_extension() {
    assert!(is_code("src/app.ts"));
    assert!(is_code("web/.eslintrc.js"));
    assert!(!is_code("README.md"));
    assert!(!is_code("dist/.js"));
}

/* ── the image check ── */

/// One ustar entry: its header, then its data padded to a block.
fn entry(out: &mut Vec<u8>, name: &str, kind: u8, data: &[u8]) {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[100..107].copy_from_slice(b"0000644");
    h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
    h[136..147].copy_from_slice(b"00000000000");
    h[156] = kind;
    h[257..263].copy_from_slice(b"ustar\0");
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
    h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    out.extend_from_slice(&h);
    out.extend_from_slice(data);
    out.resize(out.len().div_ceil(512) * 512, 0);
}

fn tar(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, kind, data) in entries {
        entry(&mut out, name, *kind, data);
    }
    out.extend_from_slice(&[0u8; 1024]);
    out
}

fn tree() -> TreeIndex {
    let mut t = TreeIndex::default();
    t.add("src/price.ts", VENDOR.as_bytes());
    t.add(
        "src/cart.ts",
        b"export const cart = () => 'a cart of a sufficient length to count';\n",
    );
    t.add(
        "src/user.ts",
        b"export const user = () => 'a user of a sufficient length to count';\n",
    );
    t.add(
        "src/index.ts",
        b"export * from './price';\nexport * from './cart';\nexport * from './user';\n",
    );
    t
}

/// A multi-stage image of compiled output passes; nothing is found.
#[test]
fn an_image_of_compiled_output_passes() {
    let image = tar(&[
        ("app/", b'5', b""),
        (
            "app/dist/main.js",
            b'0',
            b"console.log('compiled and bundled, nothing like the source');",
        ),
        ("app/node_modules/x/index.js.map", b'0', b"{\"version\":3}"),
    ]);
    assert_eq!(
        scan_tar(&image[..], &tree()).unwrap(),
        Vec::<Finding>::new()
    );
}

/// `COPY . .` in the last stage: the tracked files by their bytes and the
/// tree by its paths.
#[test]
fn an_image_carrying_the_source_tree_is_found() {
    let image = tar(&[
        ("app/src/price.ts", b'0', VENDOR.as_bytes()),
        (
            "app/src/cart.ts",
            b'0',
            b"changed since, but at the same path",
        ),
        ("app/src/user.ts", b'0', b"changed since, too"),
    ]);
    let found = scan_tar(&image[..], &tree()).unwrap();
    assert!(
        found.contains(&Finding::Source("app/src/price.ts".into())),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|f| matches!(f, Finding::SourceTree(p) if p.len() == 3)),
        "{found:?}"
    );
}

#[test]
fn source_maps_and_inline_maps_are_found() {
    let image = tar(&[
        (
            "usr/share/nginx/html/assets/index-3f2a.js.map",
            b'0',
            b"{\"version\":3}",
        ),
        (
            "usr/share/nginx/html/assets/index-3f2a.js",
            b'0',
            b"x();\n//# sourceMappingURL=data:application/json;base64,eyJ2ZXJzaW9uIjozfQ==",
        ),
    ]);
    let found = scan_tar(&image[..], &tree()).unwrap();
    assert!(found.contains(&Finding::SourceMap(
        "usr/share/nginx/html/assets/index-3f2a.js.map".into()
    )));
    assert!(found.contains(&Finding::InlineSourceMap(
        "usr/share/nginx/html/assets/index-3f2a.js".into()
    )));
}

/// A repository folder copied into the image carries its whole history,
/// compressed: refused, named once, where the project has vendor's code.
#[test]
fn a_repository_folder_in_the_image_is_found() {
    let image = tar(&[
        ("app/.git/HEAD", b'0', b"ref: refs/heads/main\n"),
        (
            "app/.git/objects/pack/pack-1.pack",
            b'0',
            b"PACK compressed",
        ),
        ("app/.gitignore", b'0', b"node_modules\n"),
        (
            "app/node_modules/dep/.git/HEAD",
            b'0',
            b"ref: refs/heads/main\n",
        ),
    ]);
    let found = scan_tar(&image[..], &tree()).unwrap();
    assert_eq!(found, vec![Finding::GitMetadata("app/.git".into())]);
    assert!(
        crate::protection_image::describe("web", &found)
            .contains("1 repository folders (.git) (app/.git)"),
        "{}",
        crate::protection_image::describe("web", &found)
    );
    // No vendor's import: the company's own repository passes, as its code
    // does.
    assert_eq!(
        scan_tar(&image[..], &TreeIndex::default()).unwrap(),
        Vec::<Finding>::new()
    );
}

/// A long name comes in a PAX header before its entry.
#[test]
fn a_pax_path_names_the_next_entry() {
    let long = format!("app/{}/src/price.ts", "deep".repeat(30));
    let record = format!("path={long}\n");
    let pax = format!("{} {record}", record.len() + 4);
    let image = tar(&[
        ("PaxHeader", b'x', pax.as_bytes()),
        ("short-name", b'0', VENDOR.as_bytes()),
    ]);
    let found = scan_tar(&image[..], &tree()).unwrap();
    assert_eq!(found, vec![Finding::Source(long)]);
}

#[test]
fn what_is_not_a_tar_is_refused() {
    assert!(scan_tar(&[1u8; 512][..], &tree()).is_err());
}

/* ── the protected Job ── */

fn job() -> serde_json::Value {
    let payload: crate::build::BuildPayload = serde_json::from_value(serde_json::json!({
        "build_id": "studio-0123456789ab",
        "organization_id": uuid::Uuid::nil(),
        "project_id": uuid::Uuid::nil(),
        "connection_id": uuid::Uuid::nil(),
        "registry_connection_id": uuid::Uuid::nil(),
        "namespace": "shop-dev",
        "prefix": "registry.example/acme/shop",
        "profile": "prod",
        "product_file": "product.gdl",
        "repo": { "tenant": uuid::Uuid::nil(), "connection_id": uuid::Uuid::nil(), "repo": "acme/shop", "branch": "main" },
        "builder_image": "registry.example/studio-builder@sha256:00",
    }))
    .expect("a build payload");
    crate::build::job_manifest(&payload, false)
}

/// The build step's script is one the protection knows: each image
/// exported as an OCI layout and pushed by nobody, no source maps asked
/// for, no log text kept; `prepare` is told the vendor's imports.
#[test]
fn the_build_script_is_protected() {
    let imports = vec![VendorImportRef {
        home: true,
        repository: "acme/shop".into(),
        revisions: vec!["0123456789abcdef".into()],
        runtime_paths: vec!["public/*".into()],
    }];
    let job = protect_job(job(), "/work", &imports);
    let init = job["spec"]["template"]["spec"]["initContainers"]
        .as_array()
        .unwrap();
    let build = init.iter().find(|c| c["name"] == "build").unwrap();
    let script = build["command"][2].as_str().unwrap();
    assert!(script.contains("type=oci,"), "{script}");
    assert!(script.contains("dest=/work/images/$app"), "{script}");
    assert!(!script.contains("push=true"), "{script}");
    assert!(
        script.contains("build-arg:GENERATE_SOURCEMAP=false"),
        "{script}"
    );
    assert!(script.contains("/dev/termination-log"), "{script}");
    assert_eq!(build["terminationMessagePolicy"], "File");
    let prepare = init.iter().find(|c| c["name"] == "prepare").unwrap();
    let told = prepare["env"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == IMPORTS_ENV)
        .and_then(|e| e["value"].as_str())
        .unwrap();
    let back: Vec<VendorImportRef> = serde_json::from_str(told).unwrap();
    assert_eq!(back, imports);
    for c in init.iter().chain(
        job["spec"]["template"]["spec"]["containers"]
            .as_array()
            .unwrap(),
    ) {
        assert!(
            c["env"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["name"] == ENV && e["value"] == "/work"),
            "{}",
            c["name"]
        );
    }
}

#[test]
fn a_script_the_protection_does_not_know_is_not_run() {
    assert!(protected_script("echo hi").is_none());
}

/* ── the deploy's runtime ── */

#[test]
fn a_chart_turning_on_a_debugger_or_a_listing_is_found() {
    let rendered = r#"
apiVersion: apps/v1
kind: Deployment
metadata: { name: web }
spec:
  template:
    spec:
      containers:
        - name: web
          command: ["node", "--inspect=0.0.0.0:9229", "server.js"]
          env:
            - { name: NODE_ENV, value: development }
            - { name: GENERATE_SOURCEMAP, value: "true" }
---
apiVersion: v1
kind: ConfigMap
metadata: { name: nginx }
data:
  default.conf: |
    server {
      autoindex on;
    }
"#;
    let found = findings(rendered).join("\n");
    assert!(found.contains("inspector"), "{found}");
    assert!(found.contains("NODE_ENV=development"), "{found}");
    assert!(found.contains("GENERATE_SOURCEMAP=true"), "{found}");
    assert!(found.contains("autoindex"), "{found}");
}

#[test]
fn a_production_chart_passes() {
    let rendered = r#"
kind: Deployment
metadata: { name: web }
spec:
  template:
    spec:
      containers:
        - name: web
          args: ["node", "server.js"]
          env: [{ name: NODE_ENV, value: production }]
          ports: [{ containerPort: 8080 }]
"#;
    assert!(findings(rendered).is_empty());
}

/// The vendor's index goes from `prepare` to `publish` as a file.
#[test]
fn the_vendor_index_survives_its_file() {
    let index = tree();
    let back: TreeIndex = serde_json::from_slice(&serde_json::to_vec(&index).unwrap()).unwrap();
    let image = tar(&[("app/src/price.ts", b'0', VENDOR.as_bytes())]);
    assert_eq!(
        scan_tar(&image[..], &back).unwrap(),
        vec![Finding::Source("app/src/price.ts".into())]
    );
}

/// The Studio MCP's safe answers ask the same index through the port, and it
/// answers as it does for a build's log: the vendor's line, not the
/// company's own.
#[test]
fn the_index_answers_the_safe_answers_port_as_it_masks_a_log() {
    let mut incomplete = index();
    incomplete.mark_incomplete();
    let index: std::sync::Arc<dyn studio_kit_ports::session::VendorLines> =
        std::sync::Arc::new(index());
    assert!(index.holds("  const base = order.items.reduce((s, i) => s + i.price, 0);"));
    assert!(index.holds("return applyLoyaltyRules(base, order.customer);"));
    assert!(!index.holds("const ours = order.items.filter((i) => i.onSale);"));
    assert!(index.covers("src/pricing.ts"));
    assert!(
        !index.covers("docs/pricing.md"),
        "a document is not read into the index"
    );
    let index: std::sync::Arc<dyn studio_kit_ports::session::VendorLines> =
        std::sync::Arc::new(incomplete);
    assert!(
        !index.covers("src/pricing.ts"),
        "a code file was left out, so no file is covered"
    );
    assert!(index.holds("return applyLoyaltyRules(base, order.customer);"));
    assert!(!index.complete());
}

#[test]
fn a_protected_line_that_starts_with_a_minus_sign_is_still_known() {
    use studio_kit_ports::session::VendorLines as _;
    let mut index = ProtectedLines::default();
    index.add("VALUES = [\n    1,\n    -vendor_price_schedule(plan),\n]\n");
    assert!(index.holds("-vendor_price_schedule(plan),"), "as written");
    assert!(index.holds("    -vendor_price_schedule(plan),"));
    assert!(index.complete());
}
