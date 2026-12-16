import type { ViteUserConfig } from 'vitest/config';

/** The Vitest config of a kit's MFE in `rootDir` (vitest.js). */
export declare function defineKitMfeProject(rootDir: string, overrides?: ViteUserConfig): ViteUserConfig;

/** The worker flags of the project: `--no-experimental-webstorage` on Node 25+, else none. */
export declare function workerExecArgv(): string[];

/** The folders Vite may read for the MFE in `rootDir`: its own, the SDK's, and the owner of each `node_modules` it resolves through. */
export declare function readableRoots(rootDir: string): string[];
