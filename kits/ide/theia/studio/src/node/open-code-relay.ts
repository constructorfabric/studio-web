import { randomBytes } from 'crypto';
import * as http from 'http';
import * as https from 'https';
import { ConnectionContainerModule } from '@theia/core/lib/node/messaging/connection-container-module';
import { PluginHostEnvironmentVariable } from '@theia/plugin-ext/lib/common/plugin-protocol';
import * as fs from 'fs';
import * as path from 'path';
import {
    BoundaryModelFilter, BoundaryPolicyReading, GlasshouseBoundary, STUDIO_MCP_SERVER, boundaryOpenCodeConfig, glasshouseBoundaryPath,
    hasStudioMcp, studioMcpToolAllowed,
} from '../common/glasshouse-boundary';
import { OpenCodeCredentials, openCodeCredentialsPath } from '../common/open-code-credentials';
import {
    agentBoundaryPolicy, agentConfigOverrides, audit, auditFile, lockAgentEnv, readBoundary, readBoundaryPolicy, readModelFilter, sealedConfigHome,
    writeBoundary,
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
/** How a tool call ended, as the guard reports it. */
const TOOL_STATUSES = new Set(['completed', 'error', 'unknown']);
/** Kinds of tool call (tool and status) a connection folds in a minute at most; the rest are dropped. */
const TOOL_KINDS_PER_MINUTE = 64;
/** Calls one folded kind stands for at most, as the IDE kit takes them. */
const MAX_TOOL_COUNT = 10_000;
/** Distinct file paths one folded kind lists at most; beyond them it says `paths_truncated`. */
export const PATHS_PER_KIND = 20;
/** The longest path kept, as the IDE kit takes it. */
const MAX_PATH = 1024;

interface FoldedCalls {
    count: number;
    paths: Set<string>;
    truncated: boolean;
}

interface ToolWindow {
    start: number;
    calls: Map<string, FoldedCalls>;
}

interface RefusalWindow {
    start: number;
    sent: number;
    folded: Map<string, number>;
}

/** A loopback provider that trades a connection's private handle for its current Studio bearer. */
export class OpenCodeRelay {
    private readonly members = new Map<string, () => string>();
    private readonly refusals = new Map<string, RefusalWindow>();
    private readonly tools = new Map<string, ToolWindow>();
    private readonly target: string | undefined;
    private readonly refusalTarget: { url: string; workspaceId: string } | undefined;
    private readonly toolTarget: { url: string; workspaceId: string } | undefined;
    /** Which of Studio's MCP tools only read, as its tool list last said (`readOnlyHint`). */
    private readonly mcpReads = new Map<string, boolean>();
    private flusher: NodeJS.Timeout | undefined;
    private readonly model: string;
    private readonly server = http.createServer((request, response) => this.forward(request, response));

    private index: VendorCodeIndex | undefined;

    constructor(private readonly env: NodeJS.ProcessEnv = process.env) {
        this.target = studioProviderUrl(env);
        this.refusalTarget = this.target ? refusalUrl(env) : undefined;
        this.toolTarget = this.target ? toolCallsUrl(env) : undefined;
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
        this.flusher = setInterval(() => {
            this.flushRefusals();
            this.flushToolCalls();
        }, MINUTE);
        this.flusher.unref();
    }

    /** Where the guard reports a refusal: this relay's loopback address. */
    address(): string | undefined {
        const address = this.server.address();
        return address && typeof address !== 'string' ? `http://127.0.0.1:${address.port}` : undefined;
    }

    onStop(): void {
        this.flushRefusals(true);
        this.flushToolCalls(true);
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
        this.flushToolCall(key, true);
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

    /** The guard says a tool call ran: count it in the connection's minute (ADR-0092 D11, #1308). */
    private toolCall(key: string, req: http.IncomingMessage, res: http.ServerResponse): void {
        readSmallJson(req, (event: { tool?: unknown; status?: unknown; path?: unknown } | undefined) => {
            const tool = event?.tool;
            const status = event?.status;
            const path = event?.path;
            if (typeof tool !== 'string' || !/^[a-z0-9_.]{1,32}$/.test(tool) || typeof status !== 'string' || !TOOL_STATUSES.has(status)
                || (path !== undefined && (typeof path !== 'string' || path.length === 0 || path.length > MAX_PATH || /[\x00-\x1f\x7f]/.test(path)))) {
                res.writeHead(400).end();
                return;
            }
            res.writeHead(202).end();
            const now = Date.now();
            let window = this.tools.get(key);
            if (window && now - window.start >= MINUTE) {
                this.flushToolCall(key);
                window = undefined;
            }
            if (!window) {
                window = { start: now, calls: new Map() };
                this.tools.set(key, window);
            }
            const kind = `${tool} ${status}`;
            let folded = window.calls.get(kind);
            if (!folded) {
                if (window.calls.size >= TOOL_KINDS_PER_MINUTE) {
                    return;
                }
                folded = { count: 0, paths: new Set(), truncated: false };
                window.calls.set(kind, folded);
            }
            folded.count = Math.min(folded.count + 1, MAX_TOOL_COUNT);
            if (typeof path === 'string' && !folded.paths.has(path)) {
                if (folded.paths.size < PATHS_PER_KIND) {
                    folded.paths.add(path);
                } else {
                    folded.truncated = true;
                }
            }
        });
    }

    private flushToolCalls(all = false): void {
        for (const key of [...this.tools.keys()]) {
            this.flushToolCall(key, all);
        }
    }

    /** Send a connection's folded tool calls once its minute is over (or now, when it goes): one report per minute. */
    private flushToolCall(key: string, now = false): void {
        const window = this.tools.get(key);
        if (!window || (!now && Date.now() - window.start < MINUTE)) {
            return;
        }
        this.tools.delete(key);
        if (window.calls.size === 0 || !this.toolTarget) {
            return;
        }
        const calls = [...window.calls].map(([kind, folded]) => {
            const [tool, status] = kind.split(' ');
            return {
                tool, status, count: folded.count,
                ...(folded.paths.size > 0 ? { paths: [...folded.paths] } : {}),
                ...(folded.truncated ? { paths_truncated: true } : {}),
            };
        });
        this.post(key, this.toolTarget.url, { workspace_id: this.toolTarget.workspaceId, calls });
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
        tool = tool.toLowerCase().replace(/[^a-z0-9_.]/g, '_').slice(0, 32) || 'tool';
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
        if (this.refusalTarget) {
            this.post(key, this.refusalTarget.url, { workspace_id: this.refusalTarget.workspaceId, ...event });
        }
    }

    /** POST `body` to the IDE kit as the connection's person; the agent never waits for it. */
    private post(key: string, target: string, body: object): void {
        const bearer = this.members.get(key)?.();
        if (!bearer) {
            return;
        }
        const url = new URL(target);
        const transport = url.protocol === 'https:' ? https : http;
        const request = transport.request(url, {
            method: 'POST',
            headers: { Authorization: `Bearer ${bearer}`, 'Content-Type': 'application/json', ...this.studioHeaders() },
        }, answer => answer.resume());
        // The audit is told when it can be; the agent never waits for it.
        request.on('error', () => undefined);
        request.setTimeout(10_000, () => request.destroy());
        request.end(JSON.stringify(body));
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
        if (req.method === 'POST' && route === '/audit/tool') {
            this.toolCall(key!, req, res);
            return;
        }
        if (route === '/mcp') {
            this.mcp(key!, bearer, req, res);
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

    /**
     * Studio's MCP server for the session's agent (#1303), where the boundary is on and its policy lists any
     * of Studio's tools: the person's bearer is added here, never given to the agent. Only the policy's tools
     * are listed to the agent and only they are called; a refused call is answered here and reported. Studio's
     * server holds the same list for a call that says it comes from a session's agent, which every call from
     * here says (`X-Studio-Channel: agent`, `X-Studio-Workspace`).
     */
    private mcp(key: string, bearer: string, req: http.IncomingMessage, res: http.ServerResponse): void {
        const tools = agentBoundaryPolicy(this.env).tools;
        if (!this.refusalTarget || !readBoundary(this.env) || !hasStudioMcp(tools)) {
            res.writeHead(404).end();
            return;
        }
        if (req.method !== 'POST') {
            // Studio's server never streams nor keeps a session: nothing to open or close.
            res.writeHead(405, { Allow: 'POST' }).end();
            return;
        }
        const chunks: Buffer[] = [];
        let size = 0;
        req.on('data', (chunk: Buffer) => {
            size += chunk.length;
            if (size > 16 * 1024 * 1024) {
                req.destroy();
            } else {
                chunks.push(chunk);
            }
        });
        req.on('end', () => {
            const body = Buffer.concat(chunks).toString('utf8');
            let message: unknown;
            try {
                message = JSON.parse(body);
            } catch {
                res.writeHead(400).end();
                return;
            }
            const messages = Array.isArray(message) ? message : [message];
            const refused = messages
                .map(item => item as { method?: unknown; id?: unknown; params?: { name?: unknown } })
                .find(item => item?.method === 'tools/call'
                    && !studioMcpToolAllowed(tools, String(item.params?.name ?? ''), this.mcpReads.get(String(item.params?.name ?? '')) === true));
            if (refused) {
                const name = String(refused.params?.name ?? '');
                audit({ kind: 'denied', action: 'mcp', tool: name.slice(0, 64), reason: 'not on the policy\'s tools' }, this.env);
                this.reportRefusal(key, 'tool_not_allowed', `${STUDIO_MCP_SERVER}_${name}`.slice(0, 32), 'none');
                if (Array.isArray(message)) {
                    res.writeHead(400).end();
                    return;
                }
                res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify({
                    jsonrpc: '2.0', id: refused.id ?? null, result: {
                        isError: true,
                        content: [{ type: 'text', text: `TOOL_NOT_ALLOWED: \`${name}\` is not one of the Studio tools this workspace's `
                            + 'boundary policy lets its agent call.' }],
                    },
                }));
                return;
            }
            const url = new URL(this.refusalTarget!.url.replace(/\/studio-theia\/v1\/agent-refusals$/, '/studio-mcp/v1/messages'));
            const transport = url.protocol === 'https:' ? https : http;
            const upstream = transport.request(url, {
                method: 'POST',
                headers: {
                    Authorization: `Bearer ${bearer}`,
                    'Content-Type': 'application/json',
                    Accept: 'application/json, text/event-stream',
                    ...this.studioHeaders(),
                    'X-Studio-Workspace': this.refusalTarget!.workspaceId,
                },
            }, answer => {
                const parts: Buffer[] = [];
                answer.on('data', (chunk: Buffer) => parts.push(chunk));
                answer.on('error', () => res.destroy());
                answer.on('end', () => {
                    let text = Buffer.concat(parts).toString('utf8');
                    try {
                        text = JSON.stringify(this.listedTools(JSON.parse(text), tools));
                    } catch {
                        // Not JSON (a 202, an error page): passed on as it is.
                    }
                    res.writeHead(answer.statusCode ?? 502, { 'Content-Type': answer.headers['content-type'] ?? 'application/json' }).end(text);
                });
            });
            upstream.on('error', () => {
                if (!res.headersSent) {
                    res.writeHead(502).end();
                }
            });
            upstream.setTimeout(120_000, () => upstream.destroy());
            upstream.end(body);
        });
    }

    /** A tool list as the agent sees it: only the policy's tools, each one's `readOnlyHint` kept for the calls. */
    private listedTools(answer: unknown, tools: readonly string[] | undefined): unknown {
        if (Array.isArray(answer)) {
            return answer.map(item => this.listedTools(item, tools));
        }
        const listed = (answer as { result?: { tools?: unknown } } | null)?.result?.tools;
        if (!Array.isArray(listed)) {
            return answer;
        }
        const kept = listed.filter(tool => {
            const name = String(tool?.name ?? '');
            const reads = tool?.annotations?.readOnlyHint === true;
            this.mcpReads.set(name, reads);
            return studioMcpToolAllowed(tools, name, reads);
        });
        return { ...(answer as object), result: { ...(answer as { result: object }).result, tools: kept } };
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

/** Where the agent's tool calls are recorded: the IDE kit's route beside the refusals'. */
function toolCallsUrl(env: NodeJS.ProcessEnv): { url: string; workspaceId: string } | undefined {
    const refusals = refusalUrl(env);
    return refusals && { url: refusals.url.replace(/\/agent-refusals$/, '/agent-tool-calls'), workspaceId: refusals.workspaceId };
}

/** A small JSON body (4 KiB at most), or `undefined` when it is not one. */
function readSmallJson<T>(req: http.IncomingMessage, then: (value: T | undefined) => void): void {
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
        try {
            then(JSON.parse(Buffer.concat(chunks).toString('utf8')) as T);
        } catch {
            then(undefined);
        }
    });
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

    /** This window's person's current Studio bearer, for the Git token broker (#1330). */
    bearer(): string {
        return this.token;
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
        // Read by the image's OpenCode wrapper only (docker/glasshouse-opencode.sh): OpenCode's own
        // XDG_CONFIG_HOME, never the plugin host's.
        const home = sealedConfigHome(this.hostEnv);
        env.STUDIO_OPENCODE_CONFIG_HOME = home;
        // Where the image seals it, the person's own file is not read at all; elsewhere it is found and noted.
        const sealed = home === this.hostEnv.STUDIO_OPENCODE_SEALED_CONFIG?.trim();
        const files = agentConfigOverrides(this.hostEnv.STUDIO_WORKSPACE_ROOT || this.hostEnv.STUDIO_REPOSITORY_ROOT,
            sealed ? { ...this.hostEnv, XDG_CONFIG_HOME: home } : this.hostEnv);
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
