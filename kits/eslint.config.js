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

export default [
  { ignores: ['node_modules/**', '*/backend/**', '**/dist/**'] },
  ...portal.map((config) =>
    config.files?.some((f) => f.startsWith(PORTAL_MFES))
      ? { ...config, files: config.files.map((f) => f.replace(PORTAL_MFES, KIT_MFES)) }
      : config,
  ),
  // A kit's MFE imports no other MFE and no core code: only the shell SDK's
  // packages (@constructor-studio/mfe-shared, @constructor-studio/shell-sdk),
  // by name, as it would from its own repository.
  {
    files: [`${KIT_MFES}**/*.{ts,tsx}`],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          patterns: [
            {
              regex: '(^|/)studio-frontend/|^(\\.\\./){3,}',
              message:
                "KIT BOUNDARY: a kit's MFE does not reach into the portal's or another kit's folder. Use @constructor-studio/mfe-shared or @constructor-studio/shell-sdk.",
            },
            {
              regex: '^@frontx-test-utils/',
              message:
                "KIT BOUNDARY: the portal's test utilities are not a kit's. Use @constructor-studio/shell-sdk/testing.",
            },
            ...KIT_BOUNDARY.filter((p) => p.regex.startsWith('^@')),
          ],
        },
      ],
    },
  },
];
