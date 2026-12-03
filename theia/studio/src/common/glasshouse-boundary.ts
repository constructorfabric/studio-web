export const glasshouseBoundaryPath = '/services/studio-glasshouse-boundary';

/** Appears in Theia's Settings; turns the vendor-code boundary on for this IDE. */
export const GLASSHOUSE_BOUNDARY_PREFERENCE = 'glasshouse.boundary.enabled';

/** With the boundary on, show and open only plain documents: the code stays with the agent. */
export const GLASSHOUSE_TEXT_ONLY_PREFERENCE = 'glasshouse.boundary.textFilesOnly';
const TEXT_FILE = /\.(txt|md|csv)$/i;

/** Whether "text files only" leaves a file visible. Folders are always visible. */
export function boundaryShowsFile(path: string): boolean {
    return TEXT_FILE.test(path);
}

export interface GlasshouseBoundary {
    /**
     * Stores the choice for the next agent start. `applied` is the state the
     * agent of this connection was started with, which differs from `enabled`
     * until the window reloads.
     */
    setEnabled(enabled: boolean, modelFilter?: BoundaryModelFilter): Promise<{ applied: boolean }>;
}

/** Shell commands the agent keeps: reading Git state, and the project's own checks. */
export const BOUNDARY_SHELL_ALLOWLIST = [
    'git status*', 'git diff*', 'git log*', 'git blame*', 'git show*',
    // Scripts the project defines. The agent cannot change the `scripts` section, so these stay the developer's.
    'cd *', 'npm test*', 'npm run *', 'npm --prefix * run *', 'pnpm run *', 'pnpm test*', 'yarn run *', 'yarn test*',
    'npx tsc*', 'npx jest*', 'npx eslint*', 'npx prettier*',
    'cargo check*', 'cargo test*', 'cargo fmt*', 'cargo clippy*',
    'make test*', 'make lint*', 'make fmt*',
];

/** Files that decide what the agent and the allowed commands may run. */
export const BOUNDARY_PROTECTED_PATHS = [
    'opencode.json', 'opencode.jsonc', '*/opencode.json', '*/opencode.jsonc',
    '.opencode/*', '*/.opencode/*', '.claude/*', '*/.claude/*',
    '.github/workflows/*', '.gitlab-ci.yml',
    'Makefile', '*/Makefile', 'build.rs', '*/build.rs',
    'jest.config.*', '*/jest.config.*', 'vitest.config.*', '*/vitest.config.*',
    'eslint.config.*', '*/eslint.config.*', '.eslintrc*', '*/.eslintrc*', '.prettierrc*', '*/.prettierrc*',
];

/** How the model relay treats text that leaves for the model. */
export type BoundaryModelFilter = 'off' | 'log' | 'replace';
export const GLASSHOUSE_MODEL_FILTER_PREFERENCE = 'glasshouse.boundary.modelFilter';

interface Rule { action: string; resource: string; effect: 'allow' | 'deny' }

export interface BoundaryAgentOptions {
    /** The guard plugin's directory. */
    guard: string;
    workspace: string;
    audit: string;
}

/**
 * The OpenCode configuration the boundary adds.
 *
 * Three layers, each checked by OpenCode's code and none by the model:
 * permission rules (the inline document is applied after a repository's own,
 * and a later rule wins), policies (never prompt, and survive "Allow always"),
 * and the guard plugin, whose hooks see each call's real arguments. The
 * backend also sets OPENCODE_DISABLE_PROJECT_CONFIG, without which a
 * repository's own file can lift an inline policy or switch the plugin off.
 */
export function boundaryOpenCodeConfig(options?: BoundaryAgentOptions): Record<string, unknown> {
    const deny = (action: string, resource = '*'): Rule => ({ action, resource, effect: 'deny' });
    const policy = (action: string, resource: string, effect: 'allow' | 'deny' = 'deny'): Rule => ({ action, resource, effect });
    return {
        share: 'disabled',
        update: 'disable',
        ...(options ? {
            plugins: [{
                package: options.guard,
                options: {
                    workspace: options.workspace,
                    audit: options.audit,
                    shellAllow: BOUNDARY_SHELL_ALLOWLIST,
                    protectedPaths: BOUNDARY_PROTECTED_PATHS,
                },
            }],
        } : {}),
        policies: [
            policy('tool.use', 'shell:*'),
            ...BOUNDARY_SHELL_ALLOWLIST.map(resource => policy('tool.use', `shell:${resource}`, 'allow')),
            policy('tool.use', 'webfetch:*'),
            policy('tool.use', 'websearch:*'),
            policy('tool.use', 'browser:*'),
            policy('tool.use', 'external_directory:*'),
            policy('websearch.use', '*'),
            policy('mcp.use', '*'),
            policy('plugin.use', '*'),
            policy('plugin.use', 'opencode.*', 'allow'),
            ...(options ? [policy('plugin.use', options.guard, 'allow'), policy('plugin.use', 'glasshouse-guard', 'allow')] : []),
        ],
        permissions: [
            deny('shell'),
            ...BOUNDARY_SHELL_ALLOWLIST.map(resource => ({ action: 'shell', resource, effect: 'allow' as const })),
            deny('webfetch'),
            deny('websearch'),
            deny('browser'),
            deny('external_directory'),
            deny('read', '*.env'),
            deny('read', '*.env.*'),
            ...BOUNDARY_PROTECTED_PATHS.map(resource => deny('edit', resource)),
        ],
    };
}
