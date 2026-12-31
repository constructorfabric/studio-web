export const glasshouseBoundaryPath = '/services/studio-glasshouse-boundary';

/** Appears in Theia's Settings; turns the vendor-code boundary on for this IDE. */
export const GLASSHOUSE_BOUNDARY_PREFERENCE = 'glasshouse.boundary.enabled';

/** With the boundary on, show and open only plain documents: the code stays with the agent. */
export const GLASSHOUSE_TEXT_ONLY_PREFERENCE = 'glasshouse.boundary.textFilesOnly';

/** How the model relay treats text that leaves for the model. */
export type BoundaryModelFilter = 'off' | 'log' | 'replace';
export const GLASSHOUSE_MODEL_FILTER_PREFERENCE = 'glasshouse.boundary.modelFilter';

/**
 * The environment variable the session is launched with (#1146): the
 * installation's boundary policy as JSON, or `off` for none. studio-backend
 * sets it on every launch from `studio-session.config.ide_boundary` (Helm
 * `backend.sessions.boundary`), so the IDE applies a policy and decides none.
 */
export const BOUNDARY_POLICY_ENV = 'STUDIO_IDE_BOUNDARY';

/**
 * What the boundary does in this session. Data, not code: it arrives in
 * {@link BOUNDARY_POLICY_ENV}, and a product on Go, .NET or Python lists its
 * own commands instead of rebuilding the IDE.
 */
export interface BoundaryPolicy {
    /** Whether a member who never chose starts with the boundary on (the Settings switch's default). */
    enabled: boolean;
    /** The member cannot turn it off: the switch in Settings has no effect. */
    locked: boolean;
    /**
     * Shell commands the agent keeps, as `*` globs over the whole command line. Everything else is refused. The
     * guard also reads `{arg}` (one word, not an option or an npm/pnpm subcommand), `{word}` (more of that word)
     * and `{args}` (further words, none a subcommand); OpenCode's own rules get them as `*` ({@link shellGlob}).
     */
    shellAllow: string[];
    /** Workspace paths the agent cannot change (`*` globs): the files that decide what the allowed commands run. */
    protectedPaths: string[];
    /** File extensions, without the dot, that "text files only" leaves visible. */
    textFiles: string[];
    /** Whether the terminal stays available while the boundary is on. */
    terminal: boolean;
    /**
     * What guards the protected paths around an allowed command, which runs code the guard does not see:
     * `restore` puts back what the command changed (the default); `lock` makes them read-only while it runs
     * (Landlock, Linux 6.2+), which also stops builds adding files beside a
     * protected one; `off` does neither. Without Landlock, no agent command runs unless it is `off`.
     */
    commandMode: BoundaryCommandMode;
    /**
     * The agent's tools it may call, as `*` globs over the tool's name (OpenCode's `read`, `edit`, `shell`),
     * and Studio's own MCP tools as `mcp:<glob>`, `mcp:@read` (every tool that only reads) or
     * `mcp:@read:<glob>`. The guard refuses every other one, whatever the agent's own configuration
     * enables; Studio's MCP server and the relay hold the same list. Absent: no list limits them (#1303).
     */
    tools?: string[];
    /**
     * The environments the organization's projects may be deployed to (`*` globs over the name). Enforced
     * by the server at each deploy, not here; carried so the agent can be told (#1303).
     */
    deployTargets?: string[];
}

/** See {@link BoundaryPolicy.commandMode}. */
export type BoundaryCommandMode = 'lock' | 'restore' | 'off';
const COMMAND_MODES: readonly BoundaryCommandMode[] = ['lock', 'restore', 'off'];

/** What {@link BOUNDARY_POLICY_ENV} said. */
export type BoundaryPolicyReading =
    /** A policy: the boundary exists in this IDE. */
    | { kind: 'policy'; policy: BoundaryPolicy }
    /** `off`: this installation has no boundary. */
    | { kind: 'none' }
    /** Not set at all: a backend from before #1146 launched this session. */
    | { kind: 'absent' }
    /** Set, but not a policy. Treated as the Glasshouse fallback, so a typo never opens the boundary. */
    | { kind: 'invalid'; error: string };

// ─────────────────────────────────────────────────────────────────────────────
// BACK-COMPAT FALLBACK ONLY (#1146). Today's lists, from before the policy was
// data. They apply ONLY when the session got no STUDIO_IDE_BOUNDARY at all (a
// backend from before #1146) and the IDE was opened in the Glasshouse layout
// (`?studioLayout=glasshouse`), and when the variable cannot be read. The
// installation's copy of them is the Glasshouse edition's Helm values
// (deploy/helm/editions/glasshouse.yaml, `backend.sessions.boundary`); change
// the policy there, not here. Delete this block once no such backend runs.
// ─────────────────────────────────────────────────────────────────────────────

/** Fallback only: shell commands the agent keeps, reading Git state and the project's own checks. */
export const BOUNDARY_SHELL_ALLOWLIST = [
    'git status*', 'git diff*', 'git log*', 'git blame*', 'git show*',
    // Scripts the project defines. The agent cannot change the `scripts` section, so these stay the developer's.
    'cd *', 'npm test*', 'npm run *', 'npm --prefix {arg} run {arg}{args}', 'pnpm run *', 'pnpm test*',
    // A workspace package's tests.
    'pnpm --filter {arg} test{word}{args}', 'pnpm --filter {arg} run test{word}{args}', 'yarn run *', 'yarn test*',
    // Installs from the lockfile or the store only: no `pnpm add`, `dlx`, `exec` or bare `pnpm install`.
    'pnpm install --frozen-lockfile*', 'pnpm install --offline*',
    'npx tsc*', 'npx jest*', 'npx eslint*', 'npx prettier*',
    'cargo check*', 'cargo test*', 'cargo fmt*', 'cargo clippy*',
    'make test*', 'make lint*', 'make fmt*',
];

/** Fallback only: files that decide what the agent and the allowed commands may run. */
export const BOUNDARY_PROTECTED_PATHS = [
    'opencode.json', 'opencode.jsonc', '*/opencode.json', '*/opencode.jsonc',
    '.opencode/*', '*/.opencode/*', '.claude/*', '*/.claude/*',
    '.github/workflows/*', '.gitlab-ci.yml',
    'Makefile', '*/Makefile', 'build.rs', '*/build.rs',
    'jest.config.*', '*/jest.config.*', 'vitest.config.*', '*/vitest.config.*',
    'eslint.config.*', '*/eslint.config.*', '.eslintrc*', '*/.eslintrc*', '.prettierrc*', '*/.prettierrc*',
    // What npm, pnpm and yarn read before they run a script: a shell or node options to use, a hook file, a yarn to run.
    '.npmrc', '*/.npmrc', '.yarnrc*', '*/.yarnrc*', '.pnpmfile.*', '*/.pnpmfile.*',
    '.theia/*', '*/.theia/*', '.vscode/*', '*/.vscode/*',
    'AGENTS.md', '*/AGENTS.md', 'CLAUDE.md', '*/CLAUDE.md', '.cf-studio/*', '*/.cf-studio/*',
    'AGENTS.override.md', '*/AGENTS.override.md', 'CLAUDE.local.md', '*/CLAUDE.local.md', '.prompts/*', '*/.prompts/*',
    '*.theia-workspace', '*.code-workspace',
];

/** Fallback only: the Glasshouse boundary as it was hardcoded before #1146. */
export const GLASSHOUSE_FALLBACK_POLICY: BoundaryPolicy = Object.freeze({
    enabled: true,
    locked: false,
    shellAllow: BOUNDARY_SHELL_ALLOWLIST,
    protectedPaths: BOUNDARY_PROTECTED_PATHS,
    textFiles: ['txt', 'md', 'csv'],
    terminal: false,
    commandMode: 'restore',
});

// ── end of the fallback ─────────────────────────────────────────────────────

const strings = (value: unknown): string[] =>
    Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string' && item.trim() !== '').map(item => item.trim()) : [];

/**
 * Reads {@link BOUNDARY_POLICY_ENV}. A field the policy leaves out is the
 * strict choice: no commands, no protected paths beyond the guard's own, no
 * visible file kinds, no terminal; `enabled` defaults to on, and `commandMode`
 * (also when it names no mode) to `restore`.
 */
export function parseBoundaryPolicy(raw: string | undefined): BoundaryPolicyReading {
    const text = raw?.trim();
    if (text === undefined || text === '') {
        return { kind: 'absent' };
    }
    if (/^(off|none|false)$/i.test(text)) {
        return { kind: 'none' };
    }
    let value: unknown;
    try {
        value = JSON.parse(text);
    } catch (error) {
        return { kind: 'invalid', error: `${BOUNDARY_POLICY_ENV} is not JSON: ${error}` };
    }
    if (!value || typeof value !== 'object' || Array.isArray(value)) {
        return { kind: 'invalid', error: `${BOUNDARY_POLICY_ENV} is not a JSON object` };
    }
    const given = value as Record<string, unknown>;
    return {
        kind: 'policy',
        policy: {
            enabled: given.enabled !== false,
            locked: given.locked === true,
            shellAllow: strings(given.shellAllow),
            protectedPaths: strings(given.protectedPaths),
            textFiles: strings(given.textFiles).map(kind => kind.replace(/^\./, '')).filter(kind => /^[A-Za-z0-9_+-]+$/.test(kind)),
            terminal: given.terminal === true,
            commandMode: COMMAND_MODES.find(mode => mode === given.commandMode) ?? 'restore',
            ...(Array.isArray(given.tools) ? { tools: strings(given.tools) } : {}),
            ...(Array.isArray(given.deployTargets) ? { deployTargets: strings(given.deployTargets) } : {}),
        },
    };
}

/**
 * The policy this IDE window applies, or `undefined` for no boundary.
 * `glasshouseLaunch`: the window was opened with `?studioLayout=glasshouse`.
 */
export function effectiveBoundaryPolicy(reading: BoundaryPolicyReading, glasshouseLaunch: boolean): BoundaryPolicy | undefined {
    switch (reading.kind) {
        case 'policy': return reading.policy;
        case 'none': return undefined;
        case 'invalid': return GLASSHOUSE_FALLBACK_POLICY;
        case 'absent': return glasshouseLaunch ? GLASSHOUSE_FALLBACK_POLICY : undefined;
    }
}

/** Whether "text files only" leaves a file visible under `textFiles`. Folders are always visible. */
export function boundaryShowsFile(path: string, textFiles: readonly string[] = GLASSHOUSE_FALLBACK_POLICY.textFiles): boolean {
    const dot = path.lastIndexOf('.');
    const kind = dot >= 0 ? path.slice(dot + 1).toLowerCase() : undefined;
    return kind !== undefined && textFiles.some(listed => listed.toLowerCase() === kind);
}

/** `.txt, .md and .csv`, for messages. */
export function describeTextFiles(textFiles: readonly string[]): string {
    const kinds = textFiles.map(kind => `.${kind}`);
    return kinds.length === 0 ? 'no files' : kinds.length === 1 ? kinds[0] : `${kinds.slice(0, -1).join(', ')} and ${kinds[kinds.length - 1]}`;
}

export interface GlasshouseBoundary {
    /**
     * Stores the choice for the next agent start. `applied` is the state the
     * agent of this connection was started with, which differs from `enabled`
     * until the window reloads.
     */
    setEnabled(enabled: boolean, modelFilter?: BoundaryModelFilter): Promise<{ applied: boolean }>;
    /** What the session was launched with ({@link BOUNDARY_POLICY_ENV}); the window adds its layout. */
    policy(): Promise<BoundaryPolicyReading>;
}

interface Rule { action: string; resource: string; effect: 'allow' | 'deny' }

export interface BoundaryAgentOptions {
    /** The guard plugin's directory. */
    guard: string;
    workspace: string;
    audit: string;
    /** The relay's loopback address: where the guard reports a refusal for the organization's audit (#1294). */
    relay?: string;
}

/**
 * The OpenCode configuration the boundary adds under `policy`.
 *
 * Three layers, each checked by OpenCode's code and none by the model:
 * permission rules (the inline document is applied after a repository's own,
 * and a later rule wins), policies (never prompt, and survive "Allow always"),
 * and the guard plugin, whose hooks see each call's real arguments. The
 * backend also sets OPENCODE_DISABLE_PROJECT_CONFIG, without which a
 * repository's own file can lift an inline policy or switch the plugin off.
 */
/**
 * A shellAllow entry as OpenCode's own `*` glob, which knows no `{arg}`, `{word}` or `{args}`: never narrower than
 * the guard's check (glasshouse-guard/lists.js `shellPattern`), which is the one that refuses.
 */
export const shellGlob = (pattern: string): string => pattern.replace(/\{(?:arg|word|args)\}/g, '*');

export function boundaryOpenCodeConfig(policy: BoundaryPolicy, options?: BoundaryAgentOptions): Record<string, unknown> {
    const deny = (action: string, resource = '*'): Rule => ({ action, resource, effect: 'deny' });
    const rule = (action: string, resource: string, effect: 'allow' | 'deny' = 'deny'): Rule => ({ action, resource, effect });
    const studioMcp = !!options?.relay && hasStudioMcp(policy.tools);
    return {
        share: 'disabled',
        update: 'disable',
        ...(studioMcp ? {
            mcp: {
                servers: {
                    [STUDIO_MCP_SERVER]: {
                        type: 'remote',
                        url: `${options!.relay}/mcp`,
                        headers: { Authorization: 'Bearer {env:STUDIO_OPENCODE_RELAY_KEY}' },
                        oauth: false,
                        codemode: false,
                    },
                },
            },
        } : {}),
        ...(options ? {
            plugins: [{
                package: options.guard,
                options: {
                    workspace: options.workspace,
                    audit: options.audit,
                    ...(options.relay ? { relay: options.relay } : {}),
                    shellAllow: policy.shellAllow,
                    protectedPaths: policy.protectedPaths,
                    commandMode: policy.commandMode,
                    ...(policy.tools ? { tools: policy.tools } : {}),
                    ...(policy.deployTargets ? { deployTargets: policy.deployTargets } : {}),
                },
            }],
        } : {}),
        policies: [
            rule('tool.use', 'shell:*'),
            ...policy.shellAllow.map(resource => rule('tool.use', `shell:${shellGlob(resource)}`, 'allow')),
            rule('tool.use', 'webfetch:*'),
            rule('tool.use', 'websearch:*'),
            rule('tool.use', 'browser:*'),
            rule('tool.use', 'external_directory:*'),
            rule('websearch.use', '*'),
            rule('mcp.use', '*'),
            // Studio's own MCP server, through the relay, where the policy lists any of its tools (#1303).
            ...(studioMcp ? [rule('mcp.use', STUDIO_MCP_SERVER, 'allow')] : []),
            rule('plugin.use', '*'),
            rule('plugin.use', 'opencode.*', 'allow'),
            ...(options ? [rule('plugin.use', options.guard, 'allow'), rule('plugin.use', 'glasshouse-guard', 'allow')] : []),
        ],
        permissions: [
            deny('shell'),
            ...policy.shellAllow.map(resource => ({ action: 'shell', resource: shellGlob(resource), effect: 'allow' as const })),
            deny('webfetch'),
            deny('websearch'),
            deny('browser'),
            deny('external_directory'),
            deny('read', '*.env'),
            deny('read', '*.env.*'),
            ...policy.protectedPaths.map(resource => deny('edit', resource)),
        ],
    };
}

/** A {@link BoundaryPolicy.tools} entry's prefix for Studio's own MCP tools: `mcp:<glob>` (#1303). */
export const STUDIO_MCP_PREFIX = 'mcp:';
/** The entry for every Studio MCP tool that only reads; `mcp:@read:<glob>` for those of them a glob matches. */
export const STUDIO_MCP_READ = 'mcp:@read';
/** The name Studio's MCP server has in the agent's configuration: its tools reach the agent as `studio_<tool>`. */
export const STUDIO_MCP_SERVER = 'studio';

const globMatches = (pattern: string, text: string): boolean =>
    new RegExp('^' + pattern.split('*').map(part => part.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*') + '$').test(text);

/** Whether the policy gives the agent any of Studio's MCP tools. */
export function hasStudioMcp(tools: readonly string[] | undefined): boolean {
    return !!tools?.some(entry => entry.startsWith(STUDIO_MCP_PREFIX));
}

/**
 * Whether Studio's MCP tool `tool`, which only reads when `reads`, is on `tools` (as
 * `studio_kit_ports::ide_boundary::mcp_tool_allowed` decides it on the server). No list: no limit.
 */
export function studioMcpToolAllowed(tools: readonly string[] | undefined, tool: string, reads: boolean): boolean {
    if (!tools) {
        return true;
    }
    return tools.some(entry => {
        if (entry === STUDIO_MCP_READ) {
            return reads;
        }
        if (entry.startsWith(`${STUDIO_MCP_READ}:`)) {
            return reads && globMatches(entry.slice(STUDIO_MCP_READ.length + 1), tool);
        }
        return entry.startsWith(STUDIO_MCP_PREFIX) && !entry.startsWith('mcp:@') && globMatches(entry.slice(STUDIO_MCP_PREFIX.length), tool);
    });
}
