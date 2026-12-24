// A terminal command acting as the person at an IDE window, without their
// token (Glasshouse demo B, docs/glasshouse/demo-b.md).
//
// A hosted session holds no person's token: several people share it
// (ADR-0030), and a Glasshouse session keeps no secrets. The person's Studio
// token lives only in their browser window (the portal bridge,
// `StudioApi.token`). So a command such as `gear-demo-ship` does not
// get a token. It asks the IDE backend for a GRANT -- one environment of this
// session's project, a few Studio calls, thirty minutes -- the IDE asks the
// people at its windows, and whoever allows it lends their window: each
// allowed call is made BY THAT WINDOW, with its token, and only the answer
// comes back. The terminal holds a grant id, worthless outside this list of
// calls, after its expiry, or once that window closes.
//
// The window re-checks every call against the grant it allowed (`permits`),
// so the IDE backend -- which anything in the container can reach -- cannot
// stretch a grant into another call.

export const sessionDelegationServicePath = '/services/studio-session-delegation';
/** DI key for the proxy on the frontend. */
export const SessionDelegationService = Symbol('SessionDelegationService');

/**
 * `http://127.0.0.1:<port>#<secret>`: where the broker listens, in the IDE
 * backend's environment and so in every terminal and agent it starts.
 */
export const DELEGATE_ENV = 'STUDIO_SESSION_DELEGATE';

/** How long an allowed grant lasts: a build in the cluster, then its deploy. */
export const GRANT_TTL_MS = 30 * 60_000;

/** The largest call body a grant carries. Its calls name things; they carry no chart. */
export const MAX_CALL_BODY_BYTES = 64 * 1024;

/**
 * The one thing a grant can be for today: building this project in one
 * environment's cluster and deploying what that build published there.
 */
export type DelegationScope = 'environments.deploy';

export interface DelegationGrant {
    readonly id: string;
    readonly scope: DelegationScope;
    /** This session's project (its workspace id), never the caller's choice. */
    readonly projectId: string;
    readonly environmentId: string;
    /** Epoch milliseconds. */
    readonly expiresAt: number;
}

export interface DelegationRequest {
    readonly grant: DelegationGrant;
    /** What the command says it is doing, shown to the person as-is. */
    readonly reason?: string;
}

export interface DelegationApproval {
    readonly approved: boolean;
    /** Who allowed it, as the portal names them. */
    readonly by?: string;
}

export interface DelegatedCall {
    readonly method: 'GET' | 'POST';
    /** Gateway-rooted path with its query, e.g. `/studio-environments/v1/deployments?project_id=…`. */
    readonly path: string;
    readonly body?: string;
}

export interface DelegatedAnswer {
    readonly status: number;
    readonly body: string;
}

/** A browser window, as the IDE backend reaches it. */
export interface SessionDelegationClient {
    /** Ask the person at this window; resolves when they answer (or the ask is withdrawn: not approved). */
    approve(request: DelegationRequest): Promise<DelegationApproval>;
    /** Another window answered first, or the command gave up: drop the question. */
    withdraw(grantId: string): Promise<void>;
    /** Make one call of a grant this window approved, with this window's token. */
    call(grantId: string, call: DelegatedCall): Promise<DelegatedAnswer>;
    /** The grant is over: forget it. */
    revoke(grantId: string): Promise<void>;
}

export interface SessionDelegationService {
    /** Whether this IDE hands out grants at all (a hosted session does). */
    enabled(): Promise<boolean>;
}

const ID = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;

/** Whether a string can be an environment, deployment or project id in a path. */
export function isId(value: unknown): value is string {
    return typeof value === 'string' && ID.test(value);
}

/**
 * Why `call` is outside `grant`, or `undefined` when the grant covers it.
 *
 * The whole list, for `environments.deploy` on project P and environment E:
 *
 * - `POST /studio-environments/v1/builds?project_id=P` whose body names
 *   `environment_id: E` (Studio builds the pushed ref in E's cluster)
 * - `GET  /studio-environments/v1/builds/<id>?project_id=P` and `…/<id>/log`
 * - `POST /studio-environments/v1/deployments?project_id=P` whose body names
 *   `environment_id: E` and a `build`, and nothing that replaces what the
 *   build published (`chart`, `chart_ref`, `images`, `redeploy_of`) or
 *   takes a release away (`action` other than `install`)
 * - `GET  /studio-environments/v1/deployments/<id>/status?project_id=P`
 *
 * The query is exactly `project_id=P`: no `scope`, no second project.
 */
export function permits(grant: DelegationGrant, call: DelegatedCall, now: number = Date.now()): string | undefined {
    if (now >= grant.expiresAt) {
        return 'the grant has expired';
    }
    if (grant.scope !== 'environments.deploy') {
        return `unknown scope ${String(grant.scope)}`;
    }
    if (typeof call.path !== 'string' || !call.path.startsWith('/') || call.path.startsWith('//')
        || /[\\#\s]|%2e|%2f|%5c|\.\./i.test(call.path)) {
        return 'not a plain gateway path';
    }
    if (call.body !== undefined && typeof call.body !== 'string') {
        return 'the body is not text';
    }
    if ((call.body?.length ?? 0) > MAX_CALL_BODY_BYTES) {
        return 'the body is too large';
    }
    const queryAt = call.path.indexOf('?');
    const pathname = queryAt < 0 ? call.path : call.path.slice(0, queryAt);
    const query = queryAt < 0 ? '' : call.path.slice(queryAt + 1);
    if (query !== `project_id=${grant.projectId}`) {
        return 'the query must be exactly project_id of this project';
    }
    const parts = pathname.split('/').slice(1);
    if (parts.length < 3 || parts[0] !== 'studio-environments' || parts[1] !== 'v1' || parts.some(p => p === '')) {
        return 'not a studio-environments call';
    }
    const rest = parts.slice(2);
    if (call.method === 'POST') {
        if (rest.length !== 1 || (rest[0] !== 'builds' && rest[0] !== 'deployments')) {
            return 'a call the grant does not cover';
        }
        let body: Record<string, unknown>;
        try {
            body = JSON.parse(call.body ?? '') as Record<string, unknown>;
        } catch {
            return 'the body is not JSON';
        }
        if (!body || typeof body !== 'object' || Array.isArray(body)) {
            return 'the body is not a JSON object';
        }
        if (body.environment_id !== grant.environmentId) {
            return 'the body names another environment';
        }
        if (rest[0] === 'builds') {
            return undefined;
        }
        if (!isId(body.build)) {
            return 'a deployment must name the build it deploys';
        }
        for (const key of ['chart', 'chart_ref', 'chart_version', 'redeploy_of', 'preview']) {
            if (body[key] !== undefined && body[key] !== null) {
                return `a deployment of a build carries no ${key}`;
            }
        }
        if (Array.isArray(body.images) ? body.images.length > 0 : body.images !== undefined) {
            return 'a deployment of a build carries no images';
        }
        if (body.action !== undefined && body.action !== 'install') {
            return 'only an install';
        }
        return undefined;
    }
    if (call.method === 'GET') {
        if (call.body !== undefined && call.body !== '') {
            return 'a GET carries no body';
        }
        if (rest[0] === 'builds' && isId(rest[1]) && (rest.length === 2 || (rest.length === 3 && rest[2] === 'log'))) {
            return undefined;
        }
        if (rest[0] === 'deployments' && isId(rest[1]) && rest.length === 3 && rest[2] === 'status') {
            return undefined;
        }
        return 'a call the grant does not cover';
    }
    return 'a method the grant does not cover';
}
