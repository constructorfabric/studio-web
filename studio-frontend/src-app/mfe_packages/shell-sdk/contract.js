// The shared-dependency contract between the Studio shell and a kit's
// micro-frontend (#1155): the modules the shell provides at run time, one
// instance of each (Module Federation singletons), and the versions of each a
// kit's bundle may be built against.
//
// A kit leaves every module listed here external (`rollupOptions.external`,
// `@constructor-studio/shell-sdk/vite`) and never bundles it: the shell's
// handler rewrites the bare specifier to the shell's own instance. A bundle
// built against a version outside the range calls an API the shell's
// instance may not have, so the shell refuses it with a message
// (`src-app/app/mfe/kitShared.ts`) instead of a blank screen.
//
// This file is the one list. The shell's build, the portal's MFE builds, the
// kits', `scripts/kit-pack.mjs`, `scripts/kit-sdk-pack.mjs` and the build
// check `scripts/shared-contract.test.mjs` read it. Plain JavaScript, so a
// Node script, a Vite config and the shell's bundle import it alike.
//
// Each range covers one line of compatible versions: a major, or for 0.x a
// minor. The build check holds that, and that the version the shell is built
// with is inside it. Changing a line is a breaking change of the SDK: a new
// major of `@constructorfabric/studio-shell-sdk`, or a new minor while it is
// 0.x (README.md, "Versions").

/** Raised when the shape of this contract changes (a field, not a range). */
export const CONTRACT_VERSION = 1;

/**
 * Each singleton the shell shares, and the versions a kit's bundle may be
 * built against: comparators joined by spaces (all must hold), alternatives by
 * `||`. A pre-release counts by its precedence (`0.2.0-alpha.3` is inside
 * `>=0.2.0-0 <0.3.0`), except that `<0.3.0` leaves out 0.3.0's own
 * pre-releases: they belong to the next line.
 *
 * @type {Readonly<Record<string, string>>}
 */
export const SHARED_SINGLETONS = Object.freeze({
  react: '>=19.0.0 <20.0.0',
  'react-dom': '>=19.0.0 <20.0.0',
  '@gears-frontx/react': '>=0.2.0-0 <0.3.0',
  '@gears-frontx/framework': '>=0.2.0-0 <0.3.0',
  '@gears-frontx/state': '>=0.2.0-0 <0.3.0',
  '@gears-frontx/mfes': '>=0.4.0 <0.5.0',
  '@gears-frontx/routing': '>=0.4.0 <0.5.0',
  '@gears-frontx/gts-plugin': '>=0.4.0 <0.5.0',
  '@gears-frontx/api': '>=0.3.0 <0.4.0',
  '@gears-frontx/i18n': '>=0.2.0-0 <0.3.0',
  '@tanstack/react-query': '>=5.0.0 <6.0.0',
  '@reduxjs/toolkit': '>=2.0.0 <3.0.0',
  'react-redux': '>=9.0.0 <10.0.0',
});

/** The singletons' names, in the contract's order. */
export const SHARED_MODULES = Object.freeze(Object.keys(SHARED_SINGLETONS));

const VERSION = /^\s*[=v]*(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?\s*$/;

/**
 * A version as SemVer reads it, or null.
 * @param {string} text
 * @returns {{ major: number, minor: number, patch: number, pre: (string | number)[] } | null}
 */
export function parseVersion(text) {
  const found = VERSION.exec(text);
  if (!found) return null;
  const pre = found[4] ? found[4].split('.').map((id) => (/^\d+$/.test(id) ? Number(id) : id)) : [];
  return { major: Number(found[1]), minor: Number(found[2]), patch: Number(found[3]), pre };
}

/**
 * SemVer precedence: negative when `a` comes before `b`.
 * @param {NonNullable<ReturnType<typeof parseVersion>>} a
 * @param {NonNullable<ReturnType<typeof parseVersion>>} b
 */
export function compareVersions(a, b) {
  for (const key of /** @type {const} */ (['major', 'minor', 'patch'])) {
    if (a[key] !== b[key]) return a[key] - b[key];
  }
  if (a.pre.length === 0 || b.pre.length === 0) return b.pre.length - a.pre.length;
  for (let i = 0; i < Math.max(a.pre.length, b.pre.length); i += 1) {
    if (i >= a.pre.length) return -1;
    if (i >= b.pre.length) return 1;
    const x = a.pre[i];
    const y = b.pre[i];
    if (x === y) continue;
    if (typeof x === 'number' && typeof y === 'number') return x - y;
    if (typeof x === 'number') return -1;
    if (typeof y === 'number') return 1;
    return x < y ? -1 : 1;
  }
  return 0;
}

/** @param {{ major: number, minor: number, patch: number }} a @param {{ major: number, minor: number, patch: number }} b */
const sameRelease = (a, b) => a.major === b.major && a.minor === b.minor && a.patch === b.patch;

const COMPARATOR = /^(>=|<=|>|<|=)?(.+)$/;

/**
 * A range of this contract as alternatives of comparator sets; null when it
 * does not read.
 * @param {string} range
 */
export function parseRange(range) {
  const alternatives = [];
  for (const alternative of range.split('||')) {
    const set = [];
    const parts = alternative.trim().split(/\s+/).filter(Boolean);
    if (parts.length === 0) return null;
    for (const part of parts) {
      const found = COMPARATOR.exec(part);
      const version = found ? parseVersion(found[2]) : null;
      if (!found || !version) return null;
      set.push({ op: found[1] ?? '=', version });
    }
    alternatives.push(set);
  }
  return alternatives;
}

/**
 * Whether `version` is inside `range` (this contract's syntax). False when
 * either does not read.
 * @param {string} version
 * @param {string} range
 */
export function satisfies(version, range) {
  const v = parseVersion(version);
  const alternatives = parseRange(range);
  if (!v || !alternatives) return false;
  return alternatives.some((set) =>
    set.every(({ op, version: bound }) => {
      const c = compareVersions(v, bound);
      switch (op) {
        case '>=':
          return c >= 0;
        case '>':
          return c > 0;
        case '<=':
          return c <= 0;
        case '<':
          // `<0.3.0` closes the line before 0.3.0's pre-releases too.
          return c < 0 && !(bound.pre.length === 0 && v.pre.length > 0 && sameRelease(v, bound));
        default:
          return c === 0;
      }
    }),
  );
}

/**
 * The line of compatible versions `version` is on: its major, or for 0.x
 * `0.<minor>`. Null when it does not read.
 * @param {string} version
 */
export function compatibleLine(version) {
  const found = /^\s*[=v^~]*(\d+)\.(\d+)/.exec(version);
  if (!found) return null;
  const major = Number(found[1]);
  return major === 0 ? `0.${Number(found[2])}` : String(major);
}

/**
 * Each shared module the kit was built against outside the contract, with
 * the range it should be in. A module the contract does not list is not the
 * shell's to judge (it travels inside the bundle), nor is a version that does
 * not read.
 * @param {Readonly<Record<string, string>>} builtAgainst `{module: version}`, a bundle's `kit_shared`
 * @param {Readonly<Record<string, string>>} [contract]
 * @returns {{ module: string, version: string, range: string }[]}
 */
export function sharedMismatches(builtAgainst, contract = SHARED_SINGLETONS) {
  const out = [];
  for (const [module, version] of Object.entries(builtAgainst)) {
    const range = contract[module];
    if (range === undefined || parseVersion(version) === null) continue;
    if (!satisfies(version, range)) out.push({ module, version, range });
  }
  return out;
}
