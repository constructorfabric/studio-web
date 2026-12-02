import { randomBytes } from 'crypto';
import * as http from 'http';
import * as https from 'https';
import { ConnectionContainerModule } from '@theia/core/lib/node/messaging/connection-container-module';
import { PluginHostEnvironmentVariable } from '@theia/plugin-ext/lib/common/plugin-protocol';
import { OpenCodeCredentials, openCodeCredentialsPath } from '../common/open-code-credentials';

/** A loopback provider that trades a connection's private handle for its current Studio bearer. */
export class OpenCodeRelay {
    private readonly members = new Map<string, () => string>();
    private readonly target: string | undefined;
    private readonly model: string;
    private readonly server = http.createServer((request, response) => this.forward(request, response));

    constructor(env: NodeJS.ProcessEnv = process.env) {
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
        req.pipe(upstream);
    }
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
export class OpenCodeConnection implements PluginHostEnvironmentVariable, OpenCodeCredentials {
    private readonly key = randomBytes(32).toString('hex');
    private token = '';

    constructor(private readonly relay: OpenCodeRelay) {}

    async setToken(token: string): Promise<void> {
        this.token = typeof token === 'string' && /^[\x21-\x7e]{1,16384}$/.test(token) ? token : '';
    }

    process(env: NodeJS.ProcessEnv): void {
        const config = this.relay.register(this.key, () => this.token);
        if (config) {
            env.OPENCODE_CONFIG_CONTENT = config;
            env.STUDIO_OPENCODE_RELAY_KEY = this.key;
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
});
