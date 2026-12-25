import { randomBytes } from 'crypto';
import * as http from 'http';
import * as https from 'https';
import { ConnectionContainerModule } from '@theia/core/lib/node/messaging/connection-container-module';
import { PluginHostEnvironmentVariable } from '@theia/plugin-ext/lib/common/plugin-protocol';
import * as fs from 'fs';
import * as path from 'path';
import {
    BoundaryModelFilter, BoundaryPolicyReading, GlasshouseBoundary, boundaryOpenCodeConfig, glasshouseBoundaryPath,
} from '../common/glasshouse-boundary';
import { OpenCodeCredentials, openCodeCredentialsPath } from '../common/open-code-credentials';
import {
    agentBoundaryPolicy, agentConfigOverrides, audit, auditFile, lockAgentEnv, readBoundary, readBoundaryPolicy, readModelFilter, writeBoundary,
} from './glasshouse-boundary';
import { VendorCodeIndex, filterChatRequest } from './glasshouse-filter';

/** The guard's refusal codes the organization's audit takes (`ide_agent.refused`, #1294). */
const REFUSAL_RULES = new Set([
    'internet', 'outside_workspace', 'secret_file', 'git_folder', 'protected_path', 'shell_not_allowed', 'package_scripts',
    // #1303: a tool outside the policy's `tools`; the agent's own configuration tried to loosen the policy.
    'tool_not_allowed', 'policy_override',
]);
const REFUSAL_TARGETS = new Set(['path', 'command', 'url', 'none']);
/** Refusals a connection sends one by one in a minute; the rest are counted and sent as one event per kind. */
export const REFUSALS_PER_MINUTE = 60;
const MINUTE = 60_000;

interface RefusalWindow {
    start: number;
    sent: number;
    folded: Map<string, number>;
}

/** A loopback provider that trades a connection's private handle for its current Studio bearer. */
export class OpenCodeRelay {
    private readonly members = new Map<string, () => string>();
    private readonly refusals = new Map<string, RefusalWindow>();
    private readonly target: string | undefined;
    private readonly refusalTarget: { url: string; workspaceId: string } | undefined;
    private flusher: NodeJS.Timeout | undefined;
    private readonly model: string;
    private readonly server = http.createServer((request, response) => this.forward(request, response));

    private index: VendorCodeIndex | undefined;

    constructor(private readonly env: NodeJS.ProcessEnv = process.env) {
        this.target = studioProviderUrl(env);
        this.refusalTarget = this.target ? refusalUrl(env) : undefined;
        this.model = env.STUDIO_OPENCODE_MODEL?.trim() || 'gpt-4.1-mini';
    }

    async initialize(): Promise<void> {
        if (!this.target) {
            return;
        }
        await new Promise<void>((resolve, reject) => {
            this.server.once('error', reject);
            this.server.listen(0, '127.0.0.1', () => {
                this.server.off('error', reject);
                resolve();
            });
        });
        this.flusher = setInterval(() => this.flushRefusals(), MINUTE);
        this.flusher.unref();
    }

    /** Where the guard reports a refusal: this relay's loopback address. */
    address(): string | undefined {
        const address = this.server.address();
        return address && typeof address !== 'string' ? `http://127.0.0.1:${address.port}` : undefined;
    }

    onStop(): void {
        this.flushRefusals(true);
        if (this.flusher) {
            clearInterval(this.flusher);
        }
        this.members.clear();
        this.server.close();
        this.server.closeAllConnections();
    }

    register(key: string, token: () => string): string | undefined {
        const address = this.server.address();
        if (!address || typeof address === 'string') {
            return undefined;
        }
        this.members.set(key, token);
        const model = `studio/${this.model}`;
        return JSON.stringify({
            model,
            small_model: model,
            // Only the relay: OpenCode's built-in providers (opencode.ai's free models among
            // them) would send the agent's requests past Studio's model filter and log.
            enabled_providers: ['studio'],
            providers: {
                studio: {
                    name: 'Constructor Studio',
                    package: '@opencode/ai/providers/openai-compatible',
                    settings: {
                        baseURL: `http://127.0.0.1:${address.port}`,
                        apiKey: '{env:STUDIO_OPENCODE_RELAY_KEY}',
                    },
                    models: { [this.model]: { name: this.model, toolCall: true } },
                },
            },
        });
    }

    unregister(key: string): void {
        this.flushRefusal(key, true);
        this.members.delete(key);
    }

    /** Who and where, for the organization's audit: the channel, the client and the session (ADR-0094 D8, #1308). */
    private studioHeaders(): Record<string, string> {
        const session = this.env.STUDIO_SESSION_ID?.trim();
        return {
            'X-Studio-Channel': 'agent',
            'X-Studio-Client': 'opencode',
            ...(session && /^[A-Za-z0-9-]{1,64}$/.test(session) ? { 'X-Studio-Session': session } : {}),
        };
    }

    /** The guard refused a call: forward its codes, as the connection's person, to the organization's audit. */
    private refusal(key: string, req: http.IncomingMessage, res: http.ServerResponse): void {
        const chunks: Buffer[] = [];
        let size = 0;
        req.on('data', (chunk: Buffer) => {
            size += chunk.length;
            if (size > 4096) {
                req.destroy();
            } else {
                chunks.push(chunk);
            }
        });
        req.on('end', () => {
            let event: { rule?: unknown; tool?: unknown; target?: unknown } = {};
            try {
                event = JSON.parse(Buffer.concat(chunks).toString('utf8'));
            } catch {
                // answered below
            }
            const { rule, tool, target } = event;
            if (typeof rule !== 'string' || !REFUSAL_RULES.has(rule) || typeof target !== 'string' || !REFUSAL_TARGETS.has(target)
                || typeof tool !== 'string' || !/^[a-z0-9_.]{1,32}$/.test(tool)) {
                res.writeHead(400).end();
                return;
            }
            res.writeHead(202).end();
            const now = Date.now();
            let window = this.refusals.get(key);
            if (window && now - window.start >= MINUTE) {
                this.flushRefusal(key);
                window = undefined;
            }
            if (!window) {
                window = { start: now, sent: 0, folded: new Map() };
                this.refusals.set(key, window);
            }
            if (window.sent < REFUSALS_PER_MINUTE) {
                window.sent++;
                this.sendRefusal(key, { rule, tool, target, count: 1 });
            } else {
                const kind = `${rule} ${tool} ${target}`;
                window.folded.set(kind, (window.folded.get(kind) ?? 0) + 1);
            }
        });
    }

    /**
     * Reports a refusal the IDE backend itself made for a connection (the agent's own configuration
     * ignored, #1303). The connection's bearer may not be there yet when its plugin host starts:
     * it is waited for a little, then the report is dropped, as the guard's are when the audit is away.
     */
    reportRefusal(key: string, rule: string, tool: string, target: string, attempts = 12): void {
        if (!REFUSAL_RULES.has(rule) || !REFUSAL_TARGETS.has(target) || !this.members.has(key)) {
            return;
        }
        if (this.members.get(key)?.()) {
            this.sendRefusal(key, { rule, tool, target, count: 1 });
        } else if (attempts > 1) {
            setTimeout(() => this.reportRefusal(key, rule, tool, target, attempts - 1), 5_000).unref();
        }
    }

    private flushRefusals(all = false): void {
        for (const key of [...this.refusals.keys()]) {
            this.flushRefusal(key, all);
        }
    }

    /** Send what a connection's window folded, once its minute is over (or now, when it goes). */
    private flushRefusal(key: string, now = false): void {
        const window = this.refusals.get(key);
        if (!window || (!now && Date.now() - window.start < MINUTE)) {
            return;
        }
        this.refusals.delete(key);
        for (const [kind, count] of window.folded) {
            const [rule, tool, target] = kind.split(' ');
            this.sendRefusal(key, { rule, tool, target, count });
        }
    }

    private sendRefusal(key: string, event: { rule: string; tool: string; target: string; count: number }): void {
        const bearer = this.members.get(key)?.();
        if (!bearer || !this.refusalTarget) {
            return;
        }
        const url = new URL(this.refusalTarget.url);
        const transport = url.protocol === 'https:' ? https : http;
        const request = transport.request(url, {
            method: 'POST',
            headers: { Authorization: `Bearer ${bearer}`, 'Content-Type': 'application/json', ...this.studioHeaders() },
        }, answer => answer.resume());
        // The audit is told when it can be; the guard's refusal never waits for it.
        request.on('error', () => undefined);
        request.setTimeout(10_000, () => request.destroy());
        request.end(JSON.stringify({ workspace_id: this.refusalTarget.workspaceId, ...event }));
    }

    private forward(req: http.IncomingMessage, res: http.ServerResponse): void {
        const key = /^Bearer ([a-f0-9]{64})$/.exec(req.headers.authorization ?? '')?.[1];
        const bearer = key && this.members.get(key)?.();
        if (!bearer) {
            res.writeHead(401, { 'Content-Type': 'application/json' }).end(JSON.stringify({
                error: { message: 'Open this IDE from Studio to use its model connection.' },
            }));
            return;
        }
        const route = req.url;
        if (req.method === 'POST' && route === '/audit/refusal') {
            this.refusal(key!, req, res);
            return;
        }
        if ((req.method !== 'POST' || route !== '/chat/completions') && (req.method !== 'GET' || route !== '/models')) {
            res.writeHead(404).end();
            return;
        }
        const url = new URL(this.target! + route);
        const transport = url.protocol === 'https:' ? https : http;
        const upstream = transport.request(url, {
            method: req.method,
            headers: {
                Authorization: `Bearer ${bearer}`,
                'Content-Type': req.headers['content-type'] ?? 'application/json',
                Accept: req.headers.accept ?? '*/*',
                ...this.studioHeaders(),
            },
        }, answer => {
            res.writeHead(answer.statusCode ?? 502, {
                'Content-Type': answer.headers['content-type'] ?? 'application/json',
            });
            answer.on('error', () => res.destroy());
            answer.pipe(res);
        });
        upstream.on('error', () => {
            if (res.headersSent) {
                res.destroy();
            } else {
                res.writeHead(502, { 'Content-Type': 'application/json' }).end(JSON.stringify({
                    error: { message: 'Studio’s model gateway could not be reached.' },
                }));
            }
        });
        req.on('aborted', () => upstream.destroy());
        res.on('close', () => upstream.destroy());
        // The whole request is needed to look at the text in it before it leaves.
        const chunks: Buffer[] = [];
        let size = 0;
        req.on('data', (chunk: Buffer) => {
            size += chunk.length;
            if (size > 32 * 1024 * 1024) {
                req.destroy();
                upstream.destroy();
            } else {
                chunks.push(chunk);
            }
        });
        req.on('end', () => {
            let body = Buffer.concat(chunks).toString('utf8');
            const event: Record<string, unknown> = { kind: 'model-request', method: req.method, route, requestBytes: size };
            const mode = readBoundary(this.env) ? readModelFilter(this.env) : 'off';
            if (route === '/chat/completions' && mode !== 'off') {
                const filtered = filterChatRequest(body, this.vendorCode());
                Object.assign(event, { filter: mode, vendorSpans: filtered.spans.slice(0, 50), secrets: filtered.secrets });
                if (mode === 'replace') {
                    body = filtered.body;
                }
            }
            res.on('close', () => audit({ ...event, status: res.statusCode }, this.env));
            upstream.end(body);
        });
    }

    private vendorCode(): VendorCodeIndex {
        const root = this.env.STUDIO_WORKSPACE_ROOT || this.env.STUDIO_REPOSITORY_ROOT;
        this.index ??= root ? VendorCodeIndex.fromWorkspace(root) : new VendorCodeIndex();
        return this.index;
    }
}

/** The guard ships beside this package; the bundled backend sits one level further from it. */
export function guardDirectory(env: NodeJS.ProcessEnv = process.env): string {
    const candidates = [
        env.STUDIO_GLASSHOUSE_GUARD,
        path.resolve(__dirname, '../../opencode/glasshouse-guard'),
        path.resolve(__dirname, '../../../studio/opencode/glasshouse-guard'),
    ].filter((candidate): candidate is string => !!candidate);
    const found = candidates.find(candidate => fs.existsSync(path.join(candidate, 'index.js')));
    if (!found) {
        console.error('[studio] The Glasshouse guard plugin was not found; only rules and policies apply.', candidates);
    }
    return found ?? candidates[candidates.length - 1];
}

/** Where a refusal is recorded, and for which workspace: the IDE kit's route under the same gateway as the model proxy. */
function refusalUrl(env: NodeJS.ProcessEnv): { url: string; workspaceId: string } | undefined {
    const match = /^(.*)\/studio-llm\/v1\/workspaces\/([A-Za-z0-9-]+)\/providers\/[a-z][a-z0-9-]*\/?$/.exec(env.OPENAI_BASE_URL ?? '');
    return match ? { url: `${match[1]}/studio-theia/v1/agent-refusals`, workspaceId: match[2] } : undefined;
}

function studioProviderUrl(env: NodeJS.ProcessEnv): string | undefined {
    if (env.STUDIO_LLM_AUTH !== 'bearer' || !env.OPENAI_BASE_URL) {
        return undefined;
    }
    const url = URL.canParse(env.OPENAI_BASE_URL) ? new URL(env.OPENAI_BASE_URL) : undefined;
    if (!url || !['https:', 'http:'].includes(url.protocol) || url.username || url.password || url.search || url.hash) {
        return undefined;
    }
    const base = url.href.replace(/\/+$/, '');
    const provider = env.STUDIO_OPENCODE_PROVIDER?.trim() || 'openai';
    return /^[a-z][a-z0-9-]*$/.test(provider) && base.endsWith('/providers/openai')
        ? base.slice(0, -'openai'.length) + provider
        : undefined;
}

/** Theia creates one plugin host and one instance of these credentials per frontend connection. */
export class OpenCodeConnection implements PluginHostEnvironmentVariable, OpenCodeCredentials, GlasshouseBoundary {
    private readonly key = randomBytes(32).toString('hex');
    private token = '';
    private boundary: boolean | undefined;

    constructor(private readonly relay: OpenCodeRelay, private readonly hostEnv: NodeJS.ProcessEnv = process.env) {}

    async setEnabled(enabled: boolean, modelFilter: BoundaryModelFilter = 'log'): Promise<{ applied: boolean }> {
        const filter = modelFilter === 'off' || modelFilter === 'replace' ? modelFilter : 'log';
        if (readBoundary(this.hostEnv) !== (enabled === true) || readModelFilter(this.hostEnv) !== filter) {
            writeBoundary(enabled === true, filter, this.hostEnv);
        }
        // Before the plugin host starts, the stored choice is what it will get.
        return { applied: this.boundary ?? readBoundary(this.hostEnv) };
    }

    async policy(): Promise<BoundaryPolicyReading> {
        return readBoundaryPolicy(this.hostEnv);
    }

    async setToken(token: string): Promise<void> {
        this.token = typeof token === 'string' && /^[\x21-\x7e]{1,16384}$/.test(token) ? token : '';
    }

    process(env: NodeJS.ProcessEnv): void {
        const config = this.relay.register(this.key, () => this.token);
        this.boundary = readBoundary(this.hostEnv);
        if (config) {
            env.STUDIO_OPENCODE_RELAY_KEY = this.key;
        }
        if (config || this.boundary) {
            env.OPENCODE_CONFIG_CONTENT = JSON.stringify({
                ...(config ? JSON.parse(config) : {}),
                ...(this.boundary ? boundaryOpenCodeConfig(agentBoundaryPolicy(this.hostEnv), {
                    guard: guardDirectory(this.hostEnv),
                    workspace: this.hostEnv.STUDIO_WORKSPACE_ROOT || this.hostEnv.STUDIO_REPOSITORY_ROOT || process.cwd(),
                    audit: auditFile(this.hostEnv),
                    relay: config ? this.relay.address() : undefined,
                }) : {}),
            });
        }
        if (this.boundary) {
            // Otherwise a repository's own file could lift a policy or switch the guard off.
            env.OPENCODE_DISABLE_PROJECT_CONFIG = '1';
            this.refuseOverrides(env, config !== undefined);
        }
    }

    /**
     * The agent's own configuration cannot loosen the policy (#1303): the variables that would point
     * OpenCode at another configuration are taken out, the workspace's files are not read, and the
     * person's own file is overridden by the backend's configuration and the guard. Each one found is
     * written to the session's audit and reported once to the organization's.
     */
    private refuseOverrides(env: NodeJS.ProcessEnv, relayed: boolean): void {
        const taken = lockAgentEnv(env);
        const files = agentConfigOverrides(this.hostEnv.STUDIO_WORKSPACE_ROOT || this.hostEnv.STUDIO_REPOSITORY_ROOT, this.hostEnv);
        if (taken.length === 0 && files.length === 0) {
            return;
        }
        audit({ kind: 'denied', action: 'agent-configuration', variables: taken, files,
            reason: "the agent's own configuration does not apply under the boundary" }, this.hostEnv);
        if (relayed) {
            this.relay.reportRefusal(this.key, 'policy_override', 'opencode', files.length > 0 ? 'path' : 'none');
        }
    }

    dispose(): void {
        // The relay sends what it folded as this person before the bearer is forgotten.
        this.relay.unregister(this.key);
        this.token = '';
    }
}

export const openCodeConnectionModule = ConnectionContainerModule.create(({ bind, bindBackendService }) => {
    bind(OpenCodeConnection).toDynamicValue(ctx => new OpenCodeConnection(ctx.container.get(OpenCodeRelay)))
        .inSingletonScope().onDeactivation(connection => connection.dispose());
    bind(PluginHostEnvironmentVariable).toService(OpenCodeConnection);
    bindBackendService<OpenCodeCredentials>(openCodeCredentialsPath, OpenCodeConnection, connection => ({
        setToken: token => connection.setToken(token),
    }));
    bindBackendService<GlasshouseBoundary>(glasshouseBoundaryPath, OpenCodeConnection, connection => ({
        setEnabled: (enabled, modelFilter) => connection.setEnabled(enabled, modelFilter),
        policy: () => connection.policy(),
    }));
});
