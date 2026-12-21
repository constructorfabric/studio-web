#!/usr/bin/env node
// A kit acts only on the core's proof (ADR-0079 Amendment 3): no kit's
// backend crate (kits/*/backend) makes an identity of its own. Outside its
// tests a kit's code builds no `SecurityContext` (`SecurityContext::builder`,
// `::anonymous`, a `SecurityContextBuilder`, a context deserialized from
// data), takes no `Voucher` and vouches for nothing (`::vouch`): it hands on
// what the core gave it -- `Reached::acting()`, a run's `TaskContext`, the
// objects port's `KeptByGear`, and the like.
//
//   node scripts/check-kit-identity.mjs        exit 1 names each new use, and
//                                              each allowlist entry that no
//                                              longer matches
//
// Test code is left out: a file reached only through a `#[cfg(test)]` (or
// `test-support`) module, a crate's tests/, benches/ and examples/, and an
// item under such a `#[cfg]` inside a file. Comments and string literals are
// blanked first, so a doc comment that names the builder is not a use.
//
// A lint over the text, not a proof: a kit that renames the type on import
// gets past it. Kits from another publisher are still reviewed before they
// are linked (ADR-0079 §6, Amendment 1); this keeps Studio's own kits honest.
//
// ALLOWED names each use that stays, with the residual it stands for (the
// ADR-0079 Amendment 3 list) and why it is not fixed yet. The count is exact:
// one more use fails, and so does one fewer (shrink the entry).

import { readdirSync, readFileSync, statSync, existsSync } from "node:fs";
import { dirname, join, relative, basename, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");

/** @type {{file: string, hits: number, residual: string, reason: string}[]} */
const ALLOWED = [
  {
    file: "kits/components/backend/src/components_catalog/registry.rs",
    hits: 1,
    residual: "the catalogue's own acting-in (registry::in_tenant)",
    reason:
      "the catalogue's walk, curation, extract, publish and readiness act in a project or the " +
      "platform as their caller re-tenanted, at some twenty sites, several of them inside runs; " +
      "each moves onto reach / reach_for_run / reach_platform in a change of its own",
  },
  {
    file: "kits/delivery/backend/src/research.rs",
    hits: 1,
    residual: "a run acting as the person who asked for it",
    reason:
      "a build run reads the member's own Research connection as that member (ADR-0049 §1); the " +
      "core's RunReach proves the run's worker, not the person, and no port yet proves a person for a run",
  },
  {
    file: "kits/delivery/backend/src/store.rs",
    hits: 1,
    residual: "the kits' records",
    reason:
      "environments are account-management rows the kit writes as its own service subject; the " +
      "records port (records::KitRecords) still takes a bare tenant id, so there is no proof to hand on yet",
  },
  {
    file: "kits/org-costs/backend/src/service.rs",
    hits: 1,
    residual: "the kits' records",
    reason: "prices and budgets are account-management rows written as the kit's service subject, as delivery's store",
  },
  {
    file: "kits/project-product/backend/src/product/explanations.rs",
    hits: 1,
    residual: "the kits' records",
    reason: "an organization's explanations row is written as the kit's service subject, as delivery's store",
  },
  {
    file: "kits/ide/backend/src/sink.rs",
    hits: 1,
    residual: "a gear's own identity on the event broker",
    reason:
      "behind the opt-in event-broker feature, with the broker not linked: the IDE bridge publishes " +
      "as its own subject in the tenant it resolved, and the core has no port for a gear's broker identity",
  },
];

const FORBIDDEN = [
  [/\bSecurityContext\s*::\s*(builder|anonymous)\b/g, "builds a SecurityContext"],
  [/\bSecurityContextBuilder\b/g, "builds a SecurityContext"],
  [/\bfrom_(?:str|slice|value|reader)\s*::\s*<\s*(?:\w+\s*::\s*)*SecurityContext\s*>/g, "deserializes a SecurityContext"],
  [/\bVoucher\s*::\s*take\b/g, "takes the core's Voucher"],
  [/::\s*vouch\s*\(/g, "vouches for a proof"],
];

// Blank comments, string and char literals, keeping every offset and newline.
function strip(src, { keepStrings = false } = {}) {
  const out = src.split("");
  const blank = (from, to) => {
    for (let i = from; i < to; i++) if (out[i] !== "\n") out[i] = " ";
  };
  let i = 0;
  const n = src.length;
  while (i < n) {
    const c = src[i];
    const d = src[i + 1];
    if (c === "/" && d === "/") {
      let j = i;
      while (j < n && src[j] !== "\n") j++;
      blank(i, j);
      i = j;
    } else if (c === "/" && d === "*") {
      let j = i + 2;
      let depth = 1;
      while (j < n && depth > 0) {
        if (src[j] === "/" && src[j + 1] === "*") (depth++, (j += 2));
        else if (src[j] === "*" && src[j + 1] === "/") (depth--, (j += 2));
        else j++;
      }
      blank(i, j);
      i = j;
    } else if ((c === "r" || (c === "b" && d === "r")) && /^b?r#*"/.test(src.slice(i, i + 40)) && !/[\w]/.test(src[i - 1] ?? "")) {
      const m = /^b?r(#*)"/.exec(src.slice(i));
      const close = '"' + m[1];
      const start = i + m[0].length;
      const end = src.indexOf(close, start);
      const j = end < 0 ? n : end + close.length;
      if (!keepStrings) blank(start, j - close.length);
      i = j;
    } else if (c === '"') {
      let j = i + 1;
      while (j < n && src[j] !== '"') j += src[j] === "\\" ? 2 : 1;
      if (!keepStrings) blank(i + 1, j);
      i = j + 1;
    } else if (c === "'") {
      const m = /^'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])'/.exec(src.slice(i, i + 12));
      if (m) {
        blank(i + 1, i + m[0].length - 1);
        i += m[0].length;
      } else i++;
    } else i++;
  }
  return out.join("");
}

// Where the item an attribute ending at `from` stands on ends: past any
// further attributes, at a `;` on its own level, at the `}` that closes the
// block it opened, or where its enclosing block closes.
function itemEnd(code, from) {
  let i = from;
  const n = code.length;
  for (;;) {
    while (i < n && /\s/.test(code[i])) i++;
    if (code[i] === "#" && code[i + 1] === "[") i = bracketEnd(code, i + 1);
    else break;
  }
  let depth = 0;
  for (; i < n; i++) {
    const c = code[i];
    if (c === "(" || c === "[" || c === "{") depth++;
    else if (c === ")" || c === "]" || c === "}") {
      depth--;
      if (depth < 0) return i;
      if (depth === 0 && c === "}") return i + 1;
    } else if (c === ";" && depth === 0) return i + 1;
  }
  return n;
}

function bracketEnd(code, open) {
  let depth = 0;
  for (let i = open; i < code.length; i++) {
    if (code[i] === "[") depth++;
    else if (code[i] === "]" && --depth === 0) return i + 1;
  }
  return code.length;
}

// A cfg that holds only in a test build: names `test` or the
// `test-support` feature, and is not a `not(...)` of them.
const isTestCfg = (pred) =>
  /\btest\b|"test-support"/.test(pred) && !/\bnot\s*\(\s*(test|feature\s*=\s*"test-support")/.test(pred);

// The file's test regions, as [from, to) offsets, and whether all of it is.
function testRegions(src) {
  const attrs = strip(src, { keepStrings: true });
  const code = strip(src);
  const inner = /#!\[\s*cfg\s*\(([^\]]*)\)\s*\]/.exec(attrs);
  if (inner && isTestCfg(inner[1])) return { whole: true, regions: [] };
  const regions = [];
  const re = /#\[\s*cfg\s*\(/g;
  let m;
  while ((m = re.exec(attrs))) {
    const end = bracketEnd(attrs, m.index + 1);
    if (!isTestCfg(attrs.slice(m.index, end))) continue;
    regions.push([m.index, itemEnd(code, end)]);
  }
  return { whole: false, regions };
}

const inRegion = (regions, at) => regions.some(([a, b]) => at >= a && at < b);

// The files a module declaration `mod name;` in `file` names.
function modFile(file, name, pathAttr) {
  const dir = dirname(file);
  if (pathAttr) return join(dir, pathAttr);
  const stem = basename(file, ".rs");
  const base = ["lib", "main", "mod"].includes(stem) ? dir : join(dir, stem);
  for (const f of [join(base, `${name}.rs`), join(base, name, "mod.rs")]) if (existsSync(f)) return f;
  return null;
}

// Walk a crate's module tree from its roots: each file, and whether only a
// test build compiles it.
function crateFiles(crate) {
  const seen = new Map();
  const visit = (file, test) => {
    if (seen.has(file) && (seen.get(file) === false || test)) return;
    seen.set(file, test);
    const src = readFileSync(file, "utf8");
    const attrs = strip(src, { keepStrings: true });
    const code = strip(src);
    const { whole, regions } = testRegions(src);
    const re = /\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;/g;
    let m;
    while ((m = re.exec(code))) {
      const before = attrs.slice(Math.max(0, m.index - 400), m.index);
      const path = /#\[\s*path\s*=\s*"([^"]+)"\s*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?$/.exec(before);
      const target = modFile(file, m[1], path && path[1]);
      if (target) visit(target, test || whole || inRegion(regions, m.index));
    }
  };
  const src = join(crate, "src");
  for (const r of ["lib.rs", "main.rs"]) if (existsSync(join(src, r))) visit(join(src, r), false);
  if (existsSync(join(src, "bin"))) for (const f of rsFiles(join(src, "bin"))) visit(f, false);
  for (const d of ["tests", "benches", "examples"]) if (existsSync(join(crate, d))) for (const f of rsFiles(join(crate, d))) visit(f, true);
  // A file no module names is not compiled; read it as production anyway,
  // so a module the walk missed is not a way past the check.
  for (const f of rsFiles(src)) if (!seen.has(f)) seen.set(f, false);
  return seen;
}

function rsFiles(dir) {
  const out = [];
  for (const e of readdirSync(dir)) {
    const p = join(dir, e);
    if (statSync(p).isDirectory()) out.push(...rsFiles(p));
    else if (e.endsWith(".rs")) out.push(p);
  }
  return out;
}

const found = new Map();
for (const kit of readdirSync(join(root, "kits")).sort()) {
  const crate = join(root, "kits", kit, "backend");
  if (!existsSync(join(crate, "Cargo.toml"))) continue;
  for (const [file, test] of crateFiles(crate)) {
    if (test) continue;
    const src = readFileSync(file, "utf8");
    const code = strip(src);
    const { whole, regions } = testRegions(src);
    if (whole) continue;
    for (const [re, what] of FORBIDDEN) {
      re.lastIndex = 0;
      let m;
      while ((m = re.exec(code))) {
        if (inRegion(regions, m.index)) continue;
        const rel = relative(root, file).split("\\").join("/");
        const line = code.slice(0, m.index).split("\n").length;
        if (!found.has(rel)) found.set(rel, []);
        found.get(rel).push(`${rel}:${line}: ${what}`);
      }
    }
  }
}

let failures = 0;
for (const [file, hits] of [...found].sort()) {
  const allowed = ALLOWED.find((a) => a.file === file);
  if (allowed && allowed.hits === hits.length) continue;
  failures++;
  for (const h of hits) console.error(`  FAIL  ${h}`);
  if (allowed) console.error(`        (allowed ${allowed.hits} in this file, found ${hits.length})`);
}
for (const a of ALLOWED) {
  if (found.has(a.file)) continue;
  failures++;
  console.error(`  FAIL  ${a.file}: allowed ${a.hits}, found none: remove the entry (${a.residual})`);
}
for (const a of ALLOWED) if (found.get(a.file)?.length === a.hits) console.log(`  ok    ${a.file}: ${a.hits} allowed -- ${a.residual}`);

if (failures) {
  console.error(
    "\nA kit acts on the core's proof, not an identity of its own (ADR-0079 Amendment 3).\n" +
      "Hand on Reached::acting(), the run's TaskContext or KeptByGear; where the core offers\n" +
      "no proof yet, add the narrowest port, or an ALLOWED entry naming the residual.",
  );
  process.exitCode = 1;
} else console.log("  ok    no kit crate makes an identity of its own");
