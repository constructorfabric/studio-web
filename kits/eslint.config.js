/**
 * ESLint for the kits' MFEs (`kits/<slug>/mfe`): the portal's rules
 * (studio-frontend/eslint.config.js), its MFE rules applied to `<slug>/mfe/`,
 * and the kit/core boundary from the kit's side. ESLint reads only files under
 * its config's folder, so the portal's config cannot lint these; run from
 * studio-frontend with `npm run lint:kits` (part of `npm run lint`).
 */

import portal, { KIT_BOUNDARY } from '../studio-frontend/eslint.config.js';

const PORTAL_MFES = 'src-app/mfe_packages/';

export default [
  { ignores: ['node_modules/**', '*/backend/**', '**/dist/**'] },
  ...portal.map((config) =>
    config.files?.some((f) => f.startsWith(PORTAL_MFES))
      ? { ...config, files: config.files.map((f) => f.replace(PORTAL_MFES, '*/mfe/')) }
      : config,
  ),
  // A kit's MFE imports no other MFE and no core code but mfe-shared (by its
  // package name) and the portal's test utilities.
  {
    files: ['*/mfe/**/*.{ts,tsx}'],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          patterns: [
            {
              regex: '(^|/)studio-frontend/|^(\\.\\./){3,}',
              message:
                "KIT BOUNDARY: a kit's MFE does not reach into the portal's or another kit's folder. Use @constructor-studio/mfe-shared.",
            },
            ...KIT_BOUNDARY.filter((p) => p.regex.startsWith('^@')),
          ],
        },
      ],
    },
  },
];
