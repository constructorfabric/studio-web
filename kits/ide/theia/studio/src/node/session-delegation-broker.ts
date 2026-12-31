import * as crypto from 'crypto';
import * as http from 'http';
import {
    GRANT_TTL_MS,
    MAX_CALL_BODY_BYTES,
    isId,
    permits,
    type DelegatedAnswer,
    type DelegatedCall,
    type DelegationGrant,
    type SessionDelegationClient,
} from '../common/session-delegation-protocol';
import { hostedSession } from './hosted-session';

/**
 * The IDE backend's half of session delegation (see
 * `common/session-delegation-protocol.ts`): a loopback HTTP endpoint for
 * terminal commands, and the browser windows that lend their person.
 *
 * `POST /grants {environment_id, reason?}` asks every open window; the first
 * person to allow it binds the grant to their window. `POST /calls
 * {grant, method, path, body?}` relays one call through that window.
 * `DELETE /grants/<id>` ends it early. Every request carries
 * `Authorization: Bearer <secret>`, the secret from `STUDIO_SESSION_DELEGATE`.
 * The secret keeps out what is not a child of this IDE; the person's "Allow"
 * is what keeps out the rest.
 */
export interface DelegationBrokerOptions {
    /** This session's project: every grant is for it, whatever the caller says. */
    readonly projectId: string;
    readonly now?: () => number;
    readonly ttlMs?: number;
    /** How long a grant request waits for someone to answer. */
    readonly approvalTimeoutMs?: number;
    readonly randomId?: () => string;
}

interface LiveGrant {
    readonly grant: DelegationGrant;
    readonly window: SessionDelegationClient;
}

export interface BrokerAnswer {
    readonly status: number;
    readonly body: unknown;
}

const json = (status: number, body: unknown): BrokerAnswer => ({ status, body });
const refuse = (status: number, error: string): BrokerAnswer => json(status, { error });

export class SessionDelegationBroker {
    protected readonly windows = new Set<SessionDelegationClient>();
    protected readonly grants = new Map<string, LiveGrant>();
    protected readonly now: () => number;
    protected readonly ttlMs: number;
    protected readonly approvalTimeoutMs: number;
    protected readonly randomId: () => string;

    constructor(protected readonly options: DelegationBrokerOptions) {
        this.now = options.now ?? Date.now;
        this.ttlMs = options.ttlMs ?? GRANT_TTL_MS;
        this.approvalTimeoutMs = options.approvalTimeoutMs ?? 120_000;
        this.randomId = options.randomId ?? (() => crypto.randomBytes(24).toString('hex'));
    }

    addWindow(window: SessionDelegationClient): void {
        this.windows.add(window);
    }

    /** A closed window takes its grants with it. */
    removeWindow(window: SessionDelegationClient): void {
        this.windows.delete(window);
        for (const [id, live] of this.grants) {
            if (live.window === window) {
                this.grants.delete(id);
            }
        }
    }

    async requestGrant(environmentId: unknown, reason: unknown): Promise<BrokerAnswer> {
        if (!isId(environmentId)) {
            return refuse(400, 'environment_id is required');
        }
        const windows = [...this.windows];
        if (windows.length === 0) {
            return refuse(503, 'no IDE window is open: open this session from the portal, then run the command again');
        }
        const grant: DelegationGrant = {
            id: this.randomId(),
            scope: 'environments.deploy',
            projectId: this.options.projectId,
            environmentId,
            expiresAt: this.now() + this.ttlMs,
        };
        const request = { grant, reason: typeof reason === 'string' ? reason.slice(0, 200) : undefined };
        const winner = await new Promise<{ window: SessionDelegationClient; by?: string } | undefined>(resolve => {
            let pending = windows.length;
            const timer = setTimeout(() => resolve(undefined), this.approvalTimeoutMs);
            const settle = (value: { window: SessionDelegationClient; by?: string } | undefined) => {
                clearTimeout(timer);
                resolve(value);
            };
            for (const window of windows) {
                window.approve(request).then(answer => {
                    if (answer?.approved) {
                        settle({ window, by: answer.by });
                    } else if (--pending === 0) {
                        settle(undefined);
                    }
                }, () => {
                    if (--pending === 0) {
                        settle(undefined);
                    }
                });
            }
        });
        // Whoever did not answer is not asked any longer; the winner keeps the grant.
        for (const window of windows) {
            if (window !== winner?.window) {
                window.withdraw(grant.id).catch(() => undefined);
            }
        }
        if (!winner || !this.windows.has(winner.window)) {
            return refuse(403, 'nobody at the IDE allowed it');
        }
        this.grants.set(grant.id, { grant, window: winner.window });
        return json(201, {
            grant: grant.id,
            project_id: grant.projectId,
            environment_id: grant.environmentId,
            expires_at: new Date(grant.expiresAt).toISOString(),
            approved_by: winner.by,
        });
    }

    async call(grantId: unknown, call: Partial<DelegatedCall>): Promise<BrokerAnswer> {
        const live = typeof grantId === 'string' ? this.grants.get(grantId) : undefined;
        if (!live) {
            return refuse(403, 'no such grant (expired, revoked, or its window closed)');
        }
        if (this.now() >= live.grant.expiresAt) {
            this.revoke(live.grant.id);
            return refuse(403, 'the grant has expired');
        }
        const method = call.method === 'GET' || call.method === 'POST' ? call.method : undefined;
        if (!method || typeof call.path !== 'string') {
            return refuse(400, 'method (GET|POST) and path are required');
        }
        const relayed: DelegatedCall = { method, path: call.path, ...(typeof call.body === 'string' ? { body: call.body } : {}) };
        const refusal = permits(live.grant, relayed, this.now());
        if (refusal) {
            return refuse(403, `the grant does not cover this call: ${refusal}`);
        }
        let answer: DelegatedAnswer;
        try {
            answer = await live.window.call(live.grant.id, relayed);
        } catch (error) {
            return refuse(502, `the IDE window could not make the call: ${error instanceof Error ? error.message : String(error)}`);
        }
        return { status: answer.status, body: answer.body };
    }

    revoke(grantId: string): boolean {
        const live = this.grants.get(grantId);
        if (!live) {
            return false;
        }
        this.grants.delete(grantId);
        live.window.revoke(grantId).catch(() => undefined);
        return true;
    }

    /** The HTTP face, for whoever holds `secret`. */
    handler(secret: string): http.RequestListener {
        const expected = Buffer.from(`Bearer ${secret}`);
        return (req, res) => {
            const presented = Buffer.from(req.headers.authorization ?? '');
            if (presented.length !== expected.length || !crypto.timingSafeEqual(presented, expected)) {
                res.writeHead(401).end();
                return;
            }
            this.route(req).then(answer => send(res, answer), error => send(res, refuse(500, String(error))));
        };
    }

    protected async route(req: http.IncomingMessage): Promise<BrokerAnswer> {
        const url = req.url ?? '';
        if (req.method === 'DELETE' && url.startsWith('/grants/')) {
            return this.revoke(url.slice('/grants/'.length)) ? json(204, undefined) : refuse(404, 'no such grant');
        }
        if (req.method !== 'POST' || (url !== '/grants' && url !== '/calls')) {
            return refuse(404, 'not found');
        }
        let body: Record<string, unknown>;
        try {
            body = JSON.parse(await readBody(req)) as Record<string, unknown>;
        } catch (error) {
            return refuse(400, error instanceof Error ? error.message : 'the request is not JSON');
        }
        if (!body || typeof body !== 'object') {
            return refuse(400, 'the request is not a JSON object');
        }
        if (url === '/grants') {
            return this.requestGrant(body.environment_id, body.reason);
        }
        return this.call(body.grant, body as Partial<DelegatedCall>);
    }

    /** Listen on loopback; the address goes into `STUDIO_SESSION_DELEGATE`. */
    async listen(): Promise<{ address: string; close(): Promise<void> }> {
        const secret = crypto.randomBytes(32).toString('hex');
        const server = http.createServer(this.handler(secret));
        await new Promise<void>((resolve, reject) => {
            server.once('error', reject);
            server.listen(0, '127.0.0.1', () => resolve());
        });
        const port = (server.address() as { port: number }).port;
        return {
            address: `http://127.0.0.1:${port}#${secret}`,
            close: () => new Promise<void>(resolve => server.close(() => resolve())),
        };
    }
}

function send(res: http.ServerResponse, answer: BrokerAnswer): void {
    if (answer.body === undefined) {
        res.writeHead(answer.status, { 'Cache-Control': 'no-store' }).end();
        return;
    }
    // A relayed Studio answer is already text; the broker's own answers are objects.
    const text = typeof answer.body === 'string' ? answer.body : JSON.stringify(answer.body);
    res.writeHead(answer.status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }).end(text);
}

function readBody(req: http.IncomingMessage): Promise<string> {
    return new Promise((resolve, reject) => {
        const chunks: Buffer[] = [];
        let size = 0;
        req.on('data', (chunk: Buffer) => {
            size += chunk.length;
            if (size > MAX_CALL_BODY_BYTES + 64 * 1024) {
                reject(new Error('the request is too large'));
                req.destroy();
                return;
            }
            chunks.push(chunk);
        });
        req.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
        req.on('error', reject);
    });
}

/**
 * Whether this IDE is a hosted session that should hand out grants: it runs
 * in a hosted session (hosted-session.ts) with a project set, and it is not the desktop (which
 * has the person's own token broker, `desktop-token-broker.ts`).
 */
export function delegationProject(env: NodeJS.ProcessEnv = process.env): string | undefined {
    if (!hostedSession(env) || env.STUDIO_DESKTOP_URL) {
        return undefined;
    }
    const project = (env.STUDIO_WORKSPACE_ID ?? '').trim();
    return isId(project) ? project : undefined;
}
