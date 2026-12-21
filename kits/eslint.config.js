/**
 * ESLint for the kits' MFEs (`kits/<slug>/mfe`, and a kit's further package
 * `kits/<slug>/mfe-<part>`): the portal's rules (studio-frontend/eslint.config.js),
 * its MFE rules applied to `<slug>/mfe/` and `<slug>/mfe-<part>/`,
 * and the kit/core boundary from the kit's side. ESLint reads only files under
 * its config's folder, so the portal's config cannot lint these; run from
 * studio-frontend with `npm run lint:kits` (part of `npm run lint`).
 */

import portal, { KIT_BOUNDARY } from '../studio-frontend/eslint.config.js';

const PORTAL_MFES = 'src-app/mfe_packages/';
/** A kit's MFE folders: `mfe/` and `mfe-<part>/` (scripts/lib/kits-layout.mjs). */
const KIT_MFES = '*/mfe{,-*}/';
/**
 * How many folders below its package a kit MFE's file is held to exactly
 * (`src/screens/product/assembly/` is 4); a deeper file is held as one this
 * deep, which only ever forbids more.
 */
const MAX_DEPTH = 8;

/**
 * What a kit MFE's file `depth` folders below its package may not import: a
 * relative path that climbs out of the package (more `../` than `depth`), a
 * path into studio-frontend, the portal's test utilities, another MFE by name.
 * @param {number} depth
 */
const kitBoundary = (depth) => [
  {
    regex: `(^|/)studio-frontend/|^(\\.\\./){${depth + 1},}`,
    message:
      "KIT BOUNDARY: a kit's MFE does not reach into the portal's or another kit's folder. Use @constructor-studio/mfe-shared or @constructor-studio/shell-sdk.",
  },
  {
    regex: '^@frontx-test-utils/',
    message:
      "KIT BOUNDARY: the portal's test utilities are not a kit's. Use @constructor-studio/shell-sdk/testing.",
  },
  ...KIT_BOUNDARY.filter((p) => p.regex.startsWith('^@')),
];

/** The boundary rule for the files `depth` folders below a kit's MFE package (`**` for any). */
const boundaryAt = (depth, files) => ({
  files: [files ?? `${KIT_MFES}${'*/'.repeat(depth)}*.{ts,tsx}`],
  rules: { 'no-restricted-imports': ['error', { patterns: kitBoundary(depth) }] },
});

export default [
  { ignores: ['node_modules/**', '*/backend/**', '**/dist/**'] },
  ...portal.map((config) =>
    config.files?.some((f) => f.startsWith(PORTAL_MFES))
      ? { ...config, files: config.files.map((f) => f.replace(PORTAL_MFES, KIT_MFES)) }
      : config,
  ),
  // A kit's MFE imports no other MFE and no core code: only the shell SDK's
  // packages (@constructor-studio/mfe-shared, @constructor-studio/shell-sdk),
  // by name, as it would from its own repository. A relative import stays
  // inside the package, however deep the importing file sits: each depth up
  // to MAX_DEPTH gets its own limit, and the later, narrower entry wins.
  boundaryAt(MAX_DEPTH, `${KIT_MFES}**/*.{ts,tsx}`),
  ...Array.from({ length: MAX_DEPTH + 1 }, (_, depth) => boundaryAt(depth)),
];
