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
import { agentBoundaryPolicy, audit, auditFile, readBoundary, readBoundaryPolicy, readModelFilter, writeBoundary } from './glasshouse-boundary';
import { VendorCodeIndex, filterChatRequest } from './glasshouse-filter';

/** A loopback provider that trades a connection's private handle for its current Studio bearer. */
export class OpenCodeRelay {
    private readonly members = new Map<string, () => string>();
    private readonly target: string | undefined;
    private readonly model: string;
    private readonly server = http.createServer((request, response) => this.forward(request, response));

    private index: VendorCodeIndex | undefined;

    constructor(private readonly env: NodeJS.ProcessEnv = process.env) {
        this.target = studioProviderUrl(env);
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
    }

    onStop(): void {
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
        this.members.delete(key);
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
function guardDirectory(env: NodeJS.ProcessEnv): string {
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
                }) : {}),
            });
        }
        if (this.boundary) {
            // Otherwise a repository's own file could lift a policy or switch the guard off.
            env.OPENCODE_DISABLE_PROJECT_CONFIG = '1';
        }
    }

    dispose(): void {
        this.token = '';
        this.relay.unregister(this.key);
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
