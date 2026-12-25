/// <reference types="node" />
// @cpt-dod:cpt-frontx-dod-unit-test-generation-and-agent-verification-standard-test-convention:p1
// The kit's tests run on the shell SDK's Vitest project, as they would in the
// kit's own repository: nothing here reaches into the portal's folder.
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineKitMfeProject } from '@constructor-studio/shell-sdk/vitest';

export default defineKitMfeProject(path.dirname(fileURLToPath(import.meta.url)));
