// `kit.json`'s `studio`: the Studio versions a kit was built for (#1155,
// #1200). The backend holds it against its own version
// (`kit_registry/manifest.rs`, `studio_range_admits`, the Rust `semver`
// crate) and refuses a kit outside it (`KIT_STUDIO_INCOMPATIBLE`). This is
// the same reading for the tools on the kit's side (`scripts/kit-pack.mjs`
// refuses a range that does not read before Studio would), in Cargo's
// syntax: comparators joined by commas, each `=`, `>`, `>=`, `<`, `<=`, `~`,
// `^` or none (caret) before a version that may be partial (`0.1`) or end in
// a wildcard (`0.1.*`), or `*` alone.

import { compareVersions, parseVersion } from './contract.js';

const COMPARATOR = /^(>=|<=|>|<|=|~|\^)?\s*(\*|\d+)(?:\.(\*|\d+))?(?:\.(\*|\d+))?(?:-([0-9A-Za-z.-]+))?$/;

/**
 * @typedef {{ op: string, major: number | null, minor: number | null, patch: number | null, pre: (string | number)[] }} StudioComparator
 */

/**
 * A `studio` range as its comparators; null when it does not read.
 * @param {string} range
 * @returns {StudioComparator[] | null}
 */
export function parseStudioRange(range) {
  if (typeof range !== 'string' || range.trim() === '') return null;
  const out = [];
  for (const raw of range.split(',')) {
    const found = COMPARATOR.exec(raw.trim());
    if (!found) return null;
    const [, op = '^', major, minor, patch, pre] = found;
    const num = (part) => (part === undefined || part === '*' ? null : Number(part));
    // A wildcard is the end of the version: `1.*.3` does not read.
    if ((major === '*' && (minor ?? patch) !== undefined) || (minor === '*' && patch !== undefined)) return null;
    const wildcard = [major, minor, patch].includes('*');
    if (wildcard && found[1] !== undefined && found[1] !== '=') return null;
    if (pre && (minor === undefined || patch === undefined || wildcard)) return null;
    out.push({
      op: wildcard ? '=' : op,
      major: num(major),
      minor: num(minor),
      patch: num(patch),
      pre: pre ? pre.split('.').map((id) => (/^\d+$/.test(id) ? Number(id) : id)) : [],
    });
  }
  return out;
}

const v = (major, minor, patch, pre = []) => ({ major, minor, patch, pre });

/** Whether `version` matches one comparator, as Cargo's `semver` matches it. */
function matches(c, version) {
  const cmp = (major, minor, patch, pre) => compareVersions(version, v(major, minor, patch, pre));
  const { major, minor, patch, pre } = c;
  if (major === null) return true;
  switch (c.op) {
    case '=':
      if (minor === null) return version.major === major;
      if (patch === null) return version.major === major && version.minor === minor;
      return cmp(major, minor, patch, pre) === 0;
    case '>':
      if (minor === null) return version.major > major;
      if (patch === null) return version.major > major || (version.major === major && version.minor > minor);
      return cmp(major, minor, patch, pre) > 0;
    case '>=':
      return cmp(major, minor ?? 0, patch ?? 0, pre) >= 0;
    case '<':
      return cmp(major, minor ?? 0, patch ?? 0, pre) < 0;
    case '<=':
      if (minor === null) return version.major <= major;
      if (patch === null) return version.major < major || (version.major === major && version.minor <= minor);
      return cmp(major, minor, patch, pre) <= 0;
    case '~':
      if (minor === null) return version.major === major;
      return (
        version.major === major && version.minor === minor && cmp(major, minor, patch ?? 0, pre) >= 0
      );
    default: {
      // Caret: the left-most non-zero part may not change.
      if (version.major !== major) return false;
      if (minor === null) return true;
      if (patch === null) return major > 0 ? version.minor >= minor : version.minor === minor;
      if (cmp(major, minor, patch, pre) < 0) return false;
      if (major > 0) return true;
      if (minor > 0) return version.minor === minor;
      return version.minor === minor && version.patch === patch;
    }
  }
}

/**
 * Whether a `studio` range admits Studio `version`: a kit that names none
 * runs in every Studio; a range or version that does not read admits nothing.
 * A pre-release Studio is admitted only by a comparator that names a
 * pre-release of the same `major.minor.patch`, as in Cargo.
 * @param {string | null | undefined} range
 * @param {string} version
 */
export function studioRangeAdmits(range, version) {
  if (range === null || range === undefined) return true;
  const comparators = parseStudioRange(range);
  const parsed = parseVersion(version);
  if (!comparators || !parsed) return false;
  if (!comparators.every((c) => matches(c, parsed))) return false;
  if (parsed.pre.length === 0) return true;
  return comparators.some(
    (c) =>
      c.pre.length > 0 && c.major === parsed.major && c.minor === parsed.minor && c.patch === parsed.patch,
  );
}

/**
 * The range a kit built against Studio `version` names by default: its
 * line, `^<major>.<minor>`.
 * @param {string} version
 */
export function defaultStudioRange(version) {
  const parsed = parseVersion(version);
  if (!parsed) throw new Error(`${version} is not a version`);
  return `^${parsed.major}.${parsed.minor}`;
}
