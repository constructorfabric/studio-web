/// <reference types="node" />
// The kit's shell module's tests run on the shell SDK's Vitest project, as a
// kit's MFE's do: nothing here reaches into the portal's folder.
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineKitMfeProject } from '@constructor-studio/shell-sdk/vitest';

export default defineKitMfeProject(path.dirname(fileURLToPath(import.meta.url)));
