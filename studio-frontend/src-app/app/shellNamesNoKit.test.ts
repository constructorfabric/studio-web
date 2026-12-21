/**
 * The core's frontend knows no kit (ADR-0068, ADR-0079): a ratchet on the
 * places where it still does (`docs/design/core-names-no-kit.md`).
 *
 * The core's frontend is the shell (`src-app/app/**`), the core MFEs and the
 * shared packages (`src-app/mfe_packages/*`, generated `*.gen.ts` aside), the
 * build scripts (`scripts/**`), and the kits' shell code still in the shell's
 * tree (`src-app/kits/**`, a kit's code: its lines are class A). Its code,
 * tests and comments aside, is read for a kit's names in its string literals.
 * The names come from the kits themselves (`kits/<slug>/kit.json`, a moved
 * kit's `mfe.json`), each looked for in the form that cannot be an ordinary
 * word:
 *
 * - a slug (`project-git`), a screen package (`spec-graph-mfe`), a gear or a
 *   REST domain (`studio-environments`), an inbox source, an MCP tool, a
 *   model type (`pull-request`, `pullRequest`): as a token inside a string,
 *   not inside a longer name; a one-word one (`ide`, `deal`) only as a whole
 *   string;
 * - a screen route (`/space`) at a string's start, or after a template's
 *   `${…}`; its first segment and its tab (`space`, `specs`) as a whole
 *   string, unless the shell draws a screen there too or it is one of the
 *   shell's own words (a level or a placement);
 * - a kit MFE's GTS namespace (`constructor_studio.releases.`) by its prefix.
 *
 * Each `file token count` is held to `shellNamesNoKit.allowlist.txt`: a count
 * above the list's fails (a new reference), and so does one below it (a
 * stale line), so the list only shrinks. When other work moved counts
 * without adding a reference, rewrite the list, reasons kept:
 *
 *   UPDATE_KIT_ALLOWLIST=1 npx vitest run --config src-app/vitest.config.ts app/shellNamesNoKit.test.ts
 *
 * `UNSEEN_LEAKS` are leaks the matcher cannot tell from words (a message
 * type, a translation): pinned by hand, they fail when they go, so their line
 * goes with them.
 */
import fs from "node:fs";
import path from "node:path";
import { listKitManifests, listMfePackages } from "../../scripts/lib/kits-layout.mjs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const SRC_APP = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
/** studio-frontend: the allowlist's paths are relative to it. */
const FRONTEND = path.resolve(SRC_APP, "..");
const ALLOWLIST = path.join(SRC_APP, "app", "shellNamesNoKit.allowlist.txt");
/** What is read, under studio-frontend. */
const CORE_DIRS = ["src-app/app", "src-app/mfe_packages", "src-app/kits", "scripts"];
/** A kit's code in the shell's tree: its lines are class A. */
const KIT_CODE = "src-app/kits/";

/** The shell's own words a kit route may start or end with: levels and placements. */
const SHELL_WORDS = new Set([
  "platform",
  "organization",
  "workspace",
  "project",
  "projects",
  "product",
  "main",
  "settings",
  "hidden",
]);

interface Leak {
  /** Relative to `src-app/`, with `/`. */
  file: string;
  literal: string;
  why: string;
}

/** Leaks the matcher cannot see, pinned by hand (a substring of the file). */
const UNSEEN_LEAKS: Leak[] = [];

type Form = "exact" | "token" | "prefix" | "route";

interface Needle {
  form: Form;
  why: string;
}

interface KitJson {
  slug: string;
  screens?: { route?: string; mfe?: string }[];
  model?: { types?: { id?: string; name?: string }[] };
  gears?: { gear?: string; routes?: string[]; mcp_tools?: string[] }[];
  mcp_tools?: { name?: string }[];
  inbox?: { id?: string; path?: string }[];
  permissions?: { reads?: string[]; writes?: string[] };
}

interface MfeJson {
  manifest?: { id?: string };
  entries?: { id?: string }[];
  extensions?: { id?: string; presentation?: { kit?: string; route?: string } }[];
}

const readJson = <T>(file: string): T =>
  JSON.parse(fs.readFileSync(file, "utf8")) as T;

const segments = (route: string): string[] =>
  route.replace(/^\//, "").split("/").filter(Boolean);

const camel = (id: string): string =>
  id.replace(/-([a-z0-9])/g, (_, c: string) => c.toUpperCase());

/** `constructor_studio.<ns>` of a GTS id's last part. */
const gtsNamespace = (id: string | undefined): string | null => {
  const last = (id ?? "").replace(/~$/, "").split("~").pop() ?? "";
  const m = /^constructor_studio\.([a-z0-9_]+)\./.exec(last);
  return m ? m[1] : null;
};

/** The API domains the core registers for itself (`api_contract::DOMAINS`). */
function coreDomains(): Set<string> {
  const file = path.resolve(FRONTEND, "..", "studio-backend", "src", "api_contract.rs");
  const text = fs.readFileSync(file, "utf8");
  const block = /const DOMAINS: &\[&str\] = &\[([\s\S]*?)\];/.exec(text)?.[1] ?? "";
  return new Set([...block.matchAll(/"([^"]+)"/g)].map((m) => m[1]));
}

/** Every kit's names, with why: the needles the core's literals are held to. */
function kitNames(): Map<string, Needle> {
  const out = new Map<string, Needle>();
  const add = (text: string | undefined, form: Form, why: string) => {
    if (text && text.length > 2 && !out.has(text)) out.set(text, { form, why });
  };
  /** A one-word name as a whole string; a longer one inside text too. */
  const addName = (text: string | undefined, why: string) =>
    add(text, text && /[-_.]|[a-z][A-Z]/.test(text) ? "token" : "exact", why);

  const kitTokens = new Map<string, string>();
  const shellTokens = new Set<string>();
  const kitNamespaces = new Map<string, string>();
  const shellNamespaces = new Set<string>();
  const corePackages = new Set<string>();
  for (const { name: pkg, dir, kit: folderKit } of listMfePackages(FRONTEND)) {
    const file = path.join(dir, "mfe.json");
    if (!fs.existsSync(file)) continue;
    const mfe = readJson<MfeJson>(file);
    // A fixture package (`_iframe-fixture`) copies a kit's ids: it says
    // nothing about what the shell owns.
    const fixture = pkg.startsWith("_");
    if (!folderKit) corePackages.add(pkg);
    for (const ext of mfe.extensions ?? []) {
      const { kit, route } = ext.presentation ?? {};
      if (!route || fixture) continue;
      const segs = segments(route);
      if (kit) {
        add(route, "route", `route of kit ${kit}`);
        for (const seg of [segs[0], segs[segs.length - 1]]) if (seg) kitTokens.set(seg, kit);
      } else {
        for (const seg of segs) shellTokens.add(seg);
      }
    }
    // A kit's own package (`kits/<slug>/mfe*`): its name and GTS namespaces
    // are the kit's. A core package that still draws a kit's screen keeps
    // its own.
    const ids = [mfe.manifest?.id, ...(mfe.entries ?? []).map((e) => e.id), ...(mfe.extensions ?? []).map((e) => e.id)];
    for (const id of ids) {
      const ns = gtsNamespace(id);
      if (!ns || fixture) continue;
      if (folderKit) kitNamespaces.set(ns, folderKit);
      else shellNamespaces.add(ns);
    }
    if (folderKit) addName(pkg, `screen package of kit ${folderKit}`);
  }
  for (const [token, kit] of kitTokens) {
    if (!shellTokens.has(token) && !SHELL_WORDS.has(token))
      add(token, "exact", `screen token of kit ${kit}`);
  }
  for (const [ns, kit] of kitNamespaces) {
    if (!shellNamespaces.has(ns))
      add(`constructor_studio.${ns}.`, "prefix", `GTS namespace of kit ${kit}`);
  }

  const core = coreDomains();
  for (const file of listKitManifests(FRONTEND)) {
    const kit = readJson<KitJson>(file);
    addName(kit.slug, "kit slug");
    const domains: string[] = [];
    for (const gear of kit.gears ?? []) {
      if (gear.gear) domains.push(gear.gear);
      for (const route of gear.routes ?? []) domains.push(route);
      for (const tool of gear.mcp_tools ?? []) addName(tool, `MCP tool of kit ${kit.slug}`);
    }
    for (const tool of kit.mcp_tools ?? []) addName(tool.name, `MCP tool of kit ${kit.slug}`);
    domains.push(...(kit.permissions?.reads ?? []), ...(kit.permissions?.writes ?? []));
    for (const source of kit.inbox ?? []) {
      addName(source.id, `inbox source of kit ${kit.slug}`);
      if (source.path) domains.push(source.path);
    }
    for (const entry of domains) {
      // `studio-x`, `POST /studio-x/v1/…` or `/studio-x/v1/…`: the domain.
      const p = entry.split(/\s+/).pop() ?? "";
      const domain = p.startsWith("/") ? segments(p)[0] : entry === p && !p.includes(".") ? p : "";
      if (domain && !core.has(domain)) add(domain, "token", `gear or REST domain of kit ${kit.slug}`);
    }
    for (const screen of kit.screens ?? []) {
      if (screen.route) add(screen.route, "route", `route of kit ${kit.slug}`);
      // A core package that still draws a kit's screen is the core's.
      if (screen.mfe && !corePackages.has(screen.mfe)) addName(screen.mfe, `package of kit ${kit.slug}`);
    }
    for (const type of kit.model?.types ?? []) {
      const id = type.id ?? type.name ?? "";
      // A project type derives the core's Project: `project` is the shell's word.
      if (!id || id === "project") continue;
      addName(id, `type of kit ${kit.slug}`);
      if (camel(id) !== id) addName(camel(id), `type of kit ${kit.slug}`);
    }
  }
  return out;
}

const isTest = (rel: string): boolean =>
  /\.(test|spec)\.[cm]?[jt]sx?$/.test(rel) || /(^|\/)(__tests__|__test-utils__|__mocks__)\//.test(rel);

/** The core's files, relative to studio-frontend, with `/`. */
function coreFiles(): string[] {
  const out: string[] = [];
  const walk = (dir: string) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      if (entry.name === "node_modules" || entry.name === "dist") continue;
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else {
        const rel = path.relative(FRONTEND, full).split(path.sep).join("/");
        if (
          /\.([cm]?[jt]sx?|json)$/.test(entry.name) &&
          !/\.d\.ts$/.test(entry.name) &&
          !/\.gen\.ts$/.test(entry.name) &&
          !isTest(rel)
        )
          out.push(rel);
      }
    }
  };
  for (const dir of CORE_DIRS) walk(path.join(FRONTEND, dir));
  return out.sort();
}

const blankOut = (s: string): string => s.replace(/[^\n]/g, " ");

/**
 * The file's string literals, comments aside. A template literal gives each
 * part between its `${…}` on its own, so a route after an expression starts
 * a part.
 */
function literals(text: string, json: boolean): string[] {
  let code = text;
  if (!json) {
    code = code
      .replace(/\/\*[\s\S]*?\*\//g, blankOut)
      .replace(
        /(^|[^:'"`\\])(\/\/.*)$/gm,
        (_m, before: string, comment: string) => before + blankOut(comment),
      );
  }
  const out: string[] = [];
  const re = /'((?:[^'\\\n]|\\.)*)'|"((?:[^"\\\n]|\\.)*)"|`((?:[^`\\]|\\.)*)`/g;
  for (let m = re.exec(code); m; m = re.exec(code)) {
    if (m[3] !== undefined) out.push(...m[3].split(/\$\{[^}]*\}/));
    else out.push(m[1] ?? m[2] ?? "");
  }
  return out;
}

const NAME_PART = /[A-Za-z0-9_-]/;

/** How often `needle` is in one literal, in its form. */
function countIn(literal: string, text: string, form: Form): number {
  switch (form) {
    case "exact":
      return literal === text ? 1 : 0;
    case "route": {
      if (!literal.startsWith(text)) return 0;
      const next = literal[text.length];
      return next === undefined || "/?#".includes(next) ? 1 : 0;
    }
    case "token":
    case "prefix": {
      const part = form === "token" && text.includes(".") ? /[A-Za-z0-9_.-]/ : NAME_PART;
      let n = 0;
      for (let at = literal.indexOf(text); at >= 0; at = literal.indexOf(text, at + 1)) {
        const before = literal[at - 1];
        const after = literal[at + text.length];
        if (before !== undefined && part.test(before)) continue;
        if (form === "token" && after !== undefined && part.test(after)) continue;
        n++;
      }
      return n;
    }
  }
}

/** `file\ttoken` → count. */
function scan(names: Map<string, Needle>): Map<string, number> {
  const found = new Map<string, number>();
  for (const file of coreFiles()) {
    const lits = literals(fs.readFileSync(path.join(FRONTEND, file), "utf8"), file.endsWith(".json"));
    for (const literal of lits) {
      for (const [text, { form }] of names) {
        const n = countIn(literal, text, form);
        if (n > 0) found.set(`${file}\t${text}`, (found.get(`${file}\t${text}`) ?? 0) + n);
      }
    }
  }
  return found;
}

interface Allowlist {
  header: string[];
  /** `file\ttoken` → count and reason. */
  lines: Map<string, { count: number; reason: string }>;
}

function readAllowlist(): Allowlist {
  const text = fs.existsSync(ALLOWLIST) ? fs.readFileSync(ALLOWLIST, "utf8").replace(/\r\n/g, "\n") : "";
  const header: string[] = [];
  const lines = new Map<string, { count: number; reason: string }>();
  for (const line of text.split("\n")) {
    const hash = line.indexOf("#");
    const entry = hash < 0 ? line : line.slice(0, hash);
    const reason = hash < 0 ? "" : line.slice(hash + 1).trim();
    const fields = entry.trim().split(/\s+/).filter(Boolean);
    if (fields.length === 0) {
      if (lines.size === 0) header.push(line);
      continue;
    }
    if (fields.length !== 3 || !/^\d+$/.test(fields[2]))
      throw new Error(`${ALLOWLIST}: \`${line}\` is not \`file token count  # reason\``);
    lines.set(`${fields[0]}\t${fields[1]}`, { count: Number(fields[2]), reason });
  }
  while (header.length > 0 && header[header.length - 1].trim() === "") header.pop();
  return { header, lines };
}

function rewriteAllowlist(found: Map<string, number>): void {
  const old = readAllowlist();
  const keys = [...found.keys()].sort();
  const width = Math.max(0, ...keys.map((k) => k.length));
  const body = keys.map((k) => {
    const reason =
      old.lines.get(k)?.reason ||
      (k.startsWith(KIT_CODE) ? "A: a kit's shell code in the shell's tree (wave 6)" : "");
    const pair = k.replace("\t", " ").padEnd(width);
    const n = String(found.get(k));
    return (reason ? `${pair} ${n.padStart(3)}  # ${reason}` : `${pair} ${n}`).trimEnd();
  });
  fs.writeFileSync(ALLOWLIST, `${old.header.join("\n")}\n\n${body.join("\n")}\n`);
}

describe("the core's frontend names no kit (ADR-0079)", () => {
  const names = kitNames();
  const found = scan(names);
  const updating = process.env.UPDATE_KIT_ALLOWLIST === "1";
  if (updating) rewriteAllowlist(found);
  const allowed = readAllowlist().lines;
  const show = (k: string) => k.replace("\t", " ");

  it("reads the kits and the core's files", () => {
    // Guard against an empty reading passing everything below.
    expect(names.get("space")?.why).toBe("screen token of kit ide");
    expect(names.get("project-git")?.form).toBe("token");
    expect(names.get("ide")?.form).toBe("exact");
    expect(names.get("pullRequest")?.form).toBe("token");
    expect(names.get("/space")?.form).toBe("route");
    expect(names.get("constructor_studio.releases.")?.form).toBe("prefix");
    expect(names.get("studio-llm")?.form).toBe("token");
    // The core's own domains a kit's routes name are not a kit's.
    expect(names.has("studio-tasks")).toBe(false);
    // Literals are read, a kit's token in code but not in a comment, and a
    // template's parts apart.
    expect(literals("const a = 'space'; // 'ide'", false)).toEqual(["space"]);
    expect(literals("const u = `${base}/space?x`;", false)).toEqual(["", "/space?x"]);
    expect(countIn("/studio-llm/v1/x", "studio-llm", "token")).toBe(1);
    expect(countIn("/studio-llm-proxy/v1", "studio-llm", "token")).toBe(0);
    expect(countIn("the ide", "ide", "exact")).toBe(0);
    expect(countIn("/spaces", "/space", "route")).toBe(0);
    const files = coreFiles();
    expect(files).toContain("src-app/app/routing/route.ts");
    expect(files.some((f) => f.startsWith("src-app/mfe_packages/shared/src/"))).toBe(true);
    expect(files.some((f) => f.startsWith("scripts/"))).toBe(true);
    expect(files.some((f) => f.endsWith(".gen.ts"))).toBe(false);
  });

  it("names no kit beyond shellNamesNoKit.allowlist.txt", () => {
    const fresh = [...found]
      .filter(([k, n]) => n > (allowed.get(k)?.count ?? 0))
      .map(([k, n]) => `${show(k)}: ${n}, listed ${allowed.get(k)?.count ?? 0} (${names.get(k.split("\t")[1])?.why})`);
    expect(
      fresh,
      "The core's frontend names a kit. Bind to a property, a slot or a port the kit fills instead (ADR-0079). " +
        "If your change only moved a listed reference, rewrite the list: UPDATE_KIT_ALLOWLIST=1 npx vitest run " +
        "--config src-app/vitest.config.ts app/shellNamesNoKit.test.ts",
    ).toEqual([]);
  });

  it("lists only what the core's frontend still has", () => {
    const stale = [...allowed]
      .filter(([k, { count }]) => (found.get(k) ?? 0) < count)
      .map(([k, { count }]) => `${show(k)}: ${found.get(k) ?? 0}, listed ${count}`);
    expect(
      stale,
      "Lower or remove these lines of shellNamesNoKit.allowlist.txt (UPDATE_KIT_ALLOWLIST=1 rewrites them): the list only shrinks.",
    ).toEqual([]);
  });

  it("still has every pinned leak the matcher cannot see", () => {
    const gone = UNSEEN_LEAKS.filter(
      (l) =>
        !fs
          .readFileSync(path.join(SRC_APP, l.file), "utf8")
          .includes(l.literal),
    ).map((l) => `${l.file} :: ${l.literal}`);
    expect(
      gone,
      "Remove these lines from UNSEEN_LEAKS: the shell no longer has them.",
    ).toEqual([]);
  });
});
