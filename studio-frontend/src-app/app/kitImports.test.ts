// @vitest-environment node
/**
 * Who may import a kit's package (ADR-0068, ADR-0079,
 * `docs/design/core-names-no-kit.md`).
 *
 * A kit's packages are its MFEs (`kits/<slug>/mfe`, `mfe-<part>`), its part in
 * the shell (`kits/<slug>/shell`) and the code it shares
 * (`kits/<slug>/shared`), each a workspace named in its package.json.
 *
 * - The core never imports one: the shell (`src-app/app`), the core MFEs and
 *   the SDK packages (`src-app/mfe_packages`), their test utilities and the
 *   build scripts, tests included, since the core's tests pass with any kit
 *   off. Nor does it import a kit's folder by path (`kits/ide/...`); the
 *   shell's pattern over every kit (`kits/*\/shell`) names none.
 * - A kit imports another kit's package only where its `kit.json` requires
 *   that kit: a kit that is on brings the ones it requires.
 *
 * Every other import is a line of `kitImports.allowlist.txt`,
 * `<file> <package>  # <class>: <reason>`, the file relative to the
 * repository's root. A line no import needs any more fails too, so the list
 * only shrinks.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { moduleSpecifiers } from "@frontx-test-utils/sourceText";
import { listKitLibraries, listMfePackages } from "../../scripts/lib/kits-layout.mjs";

const SRC_APP = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const FRONTEND = path.resolve(SRC_APP, "..");
const REPO = path.resolve(FRONTEND, "..");
const KITS = path.join(REPO, "kits");
const ALLOWLIST = path.join(SRC_APP, "app", "kitImports.allowlist.txt");

/** The core's frontend, under studio-frontend. */
const CORE_DIRS = ["src-app/app", "src-app/mfe_packages", "src-app/__test-utils__", "scripts", "__tests__"];
const SKIP = new Set(["node_modules", "dist", ".__mf__temp", "coverage"]);
const SOURCE = /\.(ts|tsx|mts|js|mjs|cjs)$/;

const rel = (file: string): string => path.relative(REPO, file).split(path.sep).join("/");

function walk(dir: string, out: string[] = []): string[] {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (SKIP.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, out);
    else if (SOURCE.test(entry.name)) out.push(full);
  }
  return out;
}

/** What a file imports, by specifier, read by a parser: a comment's example is no import. */
const specifiersOf = (file: string): string[] => moduleSpecifiers(file, fs.readFileSync(file, "utf8"));

/** Every kit's slug and the kits its kit.json requires. */
function kitRequires(): Map<string, Set<string>> {
  const out = new Map<string, Set<string>>();
  for (const slug of fs.readdirSync(KITS)) {
    const manifest = path.join(KITS, slug, "kit.json");
    if (!fs.existsSync(manifest)) continue;
    const kit = JSON.parse(fs.readFileSync(manifest, "utf8")) as { requires?: string[] };
    out.set(slug, new Set(kit.requires ?? []));
  }
  return out;
}

interface KitPackage {
  name: string;
  dir: string;
  kit: string;
}

/** Every kit's package by its full name. */
function kitPackages(): KitPackage[] {
  return [...listMfePackages(FRONTEND), ...listKitLibraries(FRONTEND)]
    .filter((p): p is typeof p & { kit: string } => p.kit !== null)
    .map(({ dir, kit }) => ({
      name: (JSON.parse(fs.readFileSync(path.join(dir, "package.json"), "utf8")) as { name: string }).name,
      dir,
      kit,
    }));
}

/** The kit package a specifier names, by its name or a subpath of it. */
function packageOf(specifier: string, packages: KitPackage[]): KitPackage | undefined {
  return packages.find((p) => specifier === p.name || specifier.startsWith(`${p.name}/`));
}

/** `kits/<slug>/` in a path specifier, for a real kit; a pattern's `*` is none. */
function kitFolderOf(specifier: string, kits: Map<string, Set<string>>): string | null {
  const m = /(?:^|\/)kits\/([a-z0-9][a-z0-9-]*)\//.exec(specifier);
  return m && kits.has(m[1]) ? `kits/${m[1]}` : null;
}

interface Allowed {
  reason: string;
}

function readAllowlist(): Map<string, Allowed> {
  const out = new Map<string, Allowed>();
  for (const raw of fs.readFileSync(ALLOWLIST, "utf8").split("\n")) {
    const line = raw.trim();
    if (!line || line.startsWith("#")) continue;
    const [head, ...rest] = line.split("#");
    const [file, pkg] = head.trim().split(/\s+/);
    out.set(`${file} ${pkg}`, { reason: rest.join("#").trim() });
  }
  return out;
}

/** Every import the rule does not allow, as `<file> <package>`. */
function outOfRule(): string[] {
  const kits = kitRequires();
  const packages = kitPackages();
  const found = new Set<string>();

  for (const dir of CORE_DIRS) {
    for (const file of walk(path.join(FRONTEND, dir))) {
      for (const specifier of specifiersOf(file)) {
        const target = packageOf(specifier, packages)?.name ?? kitFolderOf(specifier, kits);
        if (target) found.add(`${rel(file)} ${target}`);
      }
    }
  }

  for (const own of packages) {
    const requires = kits.get(own.kit) ?? new Set<string>();
    for (const file of walk(own.dir)) {
      for (const specifier of specifiersOf(file)) {
        const target = packageOf(specifier, packages);
        if (!target || target.kit === own.kit || requires.has(target.kit)) continue;
        found.add(`${rel(file)} ${target.name}`);
      }
    }
  }
  return [...found].sort();
}

describe("who imports a kit's package", () => {
  const found = outOfRule();
  const allowed = readAllowlist();

  it("finds the kits' packages it holds the imports to", () => {
    expect(kitPackages().length).toBeGreaterThan(0);
  });

  it("reads every import in code, past a `/*` in a string, and none in a comment", () => {
    // A glob's `/*` is no comment: a pattern that took it for one dropped
    // the code after it, up to the next `*/` (main.tsx's kit pattern).
    expect(moduleSpecifiers("probe.ts", "glob('a/*'); import('x'); /** d */")).toEqual(["x"]);
    expect(
      moduleSpecifiers(
        "probe.tsx",
        [
          "contributeKits(import.meta.glob('../../../kits/*/shell/src/index.ts', { eager: true }));",
          "const re = /['\"]\\/\\*/;",
          "const el = <p>it's /* not a comment</p>;",
          "import a from '@constructor-studio/a-mfe';",
          "export * from './b';",
          "type C = typeof import('./c');",
          "vi.mock('./d', async () => ({ ...(await vi.importActual<object>('./e')) }));",
          "const f = require('./f');",
          "/** import g from './g'; */ // import('./h')",
        ].join("\n"),
      ),
    ).toEqual(["../../../kits/*/shell/src/index.ts", "@constructor-studio/a-mfe", "./b", "./c", "./d", "./e", "./f"]);
  });

  it("imports one only from its own kit, a kit that requires it, or a listed line", () => {
    expect(
      found.filter((key) => !allowed.has(key)),
      "an import the rule does not allow: move the code, or list the line in kitImports.allowlist.txt with a class and a reason",
    ).toEqual([]);
  });

  it("lists no import that is gone, so the list only shrinks", () => {
    const seen = new Set(found);
    expect(
      [...allowed.keys()].filter((key) => !seen.has(key)),
      "drop these lines from kitImports.allowlist.txt",
    ).toEqual([]);
  });

  it("gives every listed line a class and a reason", () => {
    expect(
      [...allowed].filter(([, { reason }]) => !/^[ABC]: \S/.test(reason)).map(([key]) => key),
    ).toEqual([]);
  });
});
