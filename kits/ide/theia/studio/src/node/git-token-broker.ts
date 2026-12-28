import { randomBytes } from 'crypto';
import * as http from 'http';
import * as https from 'https';
import { BackendApplicationContribution } from '@theia/core/lib/node/backend-application';
import { ConnectionContainerModule } from '@theia/core/lib/node/messaging/connection-container-module';
import { PluginHostEnvironmentVariable } from '@theia/plugin-ext/lib/common/plugin-protocol';
import { OpenCodeConnection } from './open-code-relay';
import { GitTokenTerminal, gitTokenTerminalPath } from '../common/git-token-terminal';

/**
 * A window's person's own token for the organization's Git space, in a shared session (#1330).
 *
 * A shared session's container serves every person it was handed to, so the
 * token it was launched with is the space's, and the installation Git would
 * name the space's account on everybody's pushes. Each window instead gets a
 * private handle in its plugin host's environment (which the Git view and
 * the agents run git from, and which the window's terminals are opened
 * with: `browser/git-token-terminal.ts`); the session's credential helper trades it here,
 * on loopback, and this broker asks Studio for that window's person's own
 * short-lived token with the person's bearer. A git run without a handle
 * keeps the token the session was launched with.
 */
export class GitTokenBroker implements BackendApplicationContribution {
    private readonly members = new Map<string, () => string>();
    private readonly server = http.createServer((request, response) => this.answer(request, response));
    private readonly target: string | undefined;

    constructor(private readonly env: NodeJS.ProcessEnv = process.env) {
        this.target = gitTokenUrl(env);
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

    /** Where the credential helper asks, once the broker listens. */
    address(): string | undefined {
        const address = this.server.address();
        return address && typeof address !== 'string' ? `http://127.0.0.1:${address.port}/git-token` : undefined;
    }

    register(key: string, bearer: () => string): string | undefined {
        const address = this.address();
        if (address) {
            this.members.set(key, bearer);
        }
        return address;
    }

    unregister(key: string): void {
        this.members.delete(key);
    }

    private answer(req: http.IncomingMessage, res: http.ServerResponse): void {
        const key = /^Bearer ([a-f0-9]{64})$/.exec(req.headers.authorization ?? '')?.[1];
        const bearer = key && this.members.get(key)?.();
        if (req.method !== 'POST' || req.url !== '/git-token' || !bearer || !this.target) {
            res.writeHead(404).end();
            return;
        }
        const url = new URL(this.target);
        const transport = url.protocol === 'https:' ? https : http;
        const session = this.env.STUDIO_SESSION_ID?.trim();
        const request = transport.request(url, {
            method: 'POST',
            headers: {
                Authorization: `Bearer ${bearer}`,
                'X-Studio-Channel': 'ide',
                ...(session ? { 'X-Studio-Session': session } : {}),
            },
        }, answer => {
            const chunks: Buffer[] = [];
            let size = 0;
            answer.on('data', (chunk: Buffer) => {
                size += chunk.length;
                if (size <= 16384) {
                    chunks.push(chunk);
                }
            });
            answer.on('end', () => {
                let token: unknown;
                try {
                    token = answer.statusCode === 200 ? JSON.parse(Buffer.concat(chunks).toString('utf8'))?.token : undefined;
                } catch {
                    token = undefined;
                }
                if (typeof token === 'string' && /^[\x21-\x7e]{1,512}$/.test(token)) {
                    res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify({ token }));
                } else {
                    res.writeHead(404).end();
                }
            });
        });
        request.on('error', () => res.headersSent || res.writeHead(502).end());
        request.setTimeout(15_000, () => request.destroy());
        request.end();
    }
}

/** Studio's route for the session's person tokens, under the gateway the session reaches. */
export function gitTokenUrl(env: NodeJS.ProcessEnv): string | undefined {
    const session = env.STUDIO_SESSION_ID?.trim();
    const gateway = env.STUDIO_GATEWAY_URL?.trim();
    if (!session || !/^[0-9a-f-]{36}$/i.test(session) || !gateway || !URL.canParse(gateway)) {
        return undefined;
    }
    const url = new URL(gateway);
    if (!['https:', 'http:'].includes(url.protocol) || url.username || url.password || url.search || url.hash) {
        return undefined;
    }
    return `${url.href.replace(/\/+$/, '')}/studio-session/v1/sessions/${session}/git-token`;
}

/** One per frontend connection: its handle goes into its plugin host's environment. */
export class GitTokenConnection implements PluginHostEnvironmentVariable {
    private readonly key = randomBytes(32).toString('hex');

    constructor(private readonly broker: GitTokenBroker, private readonly person: OpenCodeConnection) {}

    process(env: NodeJS.ProcessEnv): void {
        Object.assign(env, this.environment());
    }

    /** This window's handle, for its plugin host and its terminals; nothing while the broker is off. */
    environment(): Record<string, string> {
        const address = this.broker.register(this.key, () => this.person.bearer());
        return address ? { STUDIO_GIT_TOKEN_URL: address, STUDIO_GIT_TOKEN_KEY: this.key } : {};
    }

    dispose(): void {
        this.broker.unregister(this.key);
    }
}

/** This window's terminal environment service, served at `gitTokenTerminalPath`. */
const GitTokenTerminalService = Symbol('GitTokenTerminalService');

export const gitTokenConnectionModule = ConnectionContainerModule.create(({ bind, bindBackendService }) => {
    bind(GitTokenConnection).toDynamicValue(ctx => new GitTokenConnection(
        ctx.container.get(GitTokenBroker), ctx.container.get(OpenCodeConnection),
    )).inSingletonScope().onDeactivation(connection => connection.dispose());
    bind(PluginHostEnvironmentVariable).toService(GitTokenConnection);
    // The terminal service is its own object over this window's connection:
    // `bindBackendService`'s third argument receives the bound service typed as
    // the RPC interface, not the connection, so it cannot reach `environment()`.
    bind(GitTokenTerminalService).toDynamicValue(ctx => {
        const connection = ctx.container.get(GitTokenConnection);
        const terminal: GitTokenTerminal = { terminalEnv: async () => connection.environment() };
        return terminal;
    }).inSingletonScope();
    bindBackendService<GitTokenTerminal>(gitTokenTerminalPath, GitTokenTerminalService);
});
