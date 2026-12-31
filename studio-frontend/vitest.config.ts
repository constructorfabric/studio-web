import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vitest/config';
import { BUILD_OUTPUT_PROJECT, BUILD_OUTPUT_TESTS, listVitestProjects } from './scripts/lib/frontend-scope.mjs';
import shell from './src-app/vitest.config';

// One Vitest run over every frontend project (scripts/lib/frontend-scope.mjs):
// `root` (vitest.root.config.ts), `shell` (src-app/vitest.config.ts) and every
// workspace package with a vitest.config.ts of its own, by its package name.
// Each project keeps its own config; one run schedules every file of every
// project in one pool instead of some forty runs one after another.
//
//   npx vitest --run                                  # everything (after a build)
//   npx vitest --run --project shell                  # one project
//   npx vitest --run --project @constructor-studio/releases-mfe
//   npx vitest --run --project '!shell-build-output'  # all that needs no build
//
// A package's own `npm run test:unit` still runs its config alone.
const here = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  test: {
    projects: [
      ...listVitestProjects(here).map(({ name, config }) => ({
        extends: config,
        // A project extending a file still runs from this config's folder
        // unless told otherwise; each config's own root is its folder.
        root: path.dirname(config),
        // Arrays merge: `shell` keeps its own excludes and drops these.
        test: name === 'shell' ? { name, exclude: [...BUILD_OUTPUT_TESTS] } : { name },
      })),
      // The shell's suites that read the full build's output, alone: the
      // shell's config with only them included (an `extends` would add to
      // its includes, not replace them).
      { ...shell, test: { ...shell.test, name: BUILD_OUTPUT_PROJECT, include: [...BUILD_OUTPUT_TESTS] } },
    ],
  },
});
