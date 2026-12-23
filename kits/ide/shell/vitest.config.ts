/// <reference types="node" />
// The kit's shell module's tests run on the shell SDK's Vitest project, as a
// kit's MFE's do, and so do its scripts' (`scripts/`): the IDE's theme tokens,
// which read the portal's theme as their input.
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineKitMfeProject } from '@constructor-studio/shell-sdk/vitest';

export default defineKitMfeProject(path.dirname(fileURLToPath(import.meta.url)), {
  test: { include: ['scripts/**/*.test.ts'] },
});
