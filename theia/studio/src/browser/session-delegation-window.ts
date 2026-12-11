import {
    permits,
    type DelegatedAnswer,
    type DelegatedCall,
    type DelegationApproval,
    type DelegationGrant,
    type DelegationRequest,
    type SessionDelegationClient,
} from '../common/session-delegation-protocol';

/**
 * A window's half of session delegation (`common/session-delegation-protocol.ts`):
 * it asks its person, remembers what they allowed, and makes each allowed
 * call itself with its own token. The token never leaves the window.
 *
 * Kept free of Theia so the rules can be tested alone; the binding is in
 * `session-delegation-contribution.ts`.
 */
export interface DelegationWindowDeps {
    /** The window's person: their token (empty when the portal gave none) and name. */
    person(): { token: string; name?: string };
    /** Ask the person; true when they allow it. */
    ask(request: DelegationRequest): Promise<boolean>;
    /** One gear call with the window's token, through the session's `/studio-api` bridge. */
    fetch(path: string, init: { method: string; body?: string }): Promise<{ status: number; text(): Promise<string> }>;
    now?(): number;
}

export class SessionDelegationWindow implements SessionDelegationClient {
    protected readonly allowed = new Map<string, DelegationGrant>();
    protected readonly withdrawn = new Set<string>();

    constructor(protected readonly deps: DelegationWindowDeps) { }

    protected now(): number {
        return this.deps.now ? this.deps.now() : Date.now();
    }

    async approve(request: DelegationRequest): Promise<DelegationApproval> {
        const person = this.deps.person();
        // A window the portal has not signed in cannot lend anybody.
        if (!person.token || request.grant.scope !== 'environments.deploy') {
            return { approved: false };
        }
        const yes = await this.deps.ask(request);
        // Answered elsewhere, or given up on, while the question was open.
        if (!yes || this.withdrawn.delete(request.grant.id) || this.now() >= request.grant.expiresAt) {
            return { approved: false };
        }
        this.allowed.set(request.grant.id, request.grant);
        return { approved: true, by: person.name };
    }

    async withdraw(grantId: string): Promise<void> {
        if (!this.allowed.has(grantId)) {
            this.withdrawn.add(grantId);
        }
    }

    async revoke(grantId: string): Promise<void> {
        this.allowed.delete(grantId);
    }

    async call(grantId: string, call: DelegatedCall): Promise<DelegatedAnswer> {
        const grant = this.allowed.get(grantId);
        if (!grant) {
            throw new Error('this window did not allow that grant');
        }
        // The window's own check: the IDE backend is reachable by anything in
        // the container, the person's token is not.
        const refusal = permits(grant, call, this.now());
        if (refusal) {
            if (this.now() >= grant.expiresAt) {
                this.allowed.delete(grantId);
            }
            throw new Error(`refused: ${refusal}`);
        }
        const token = this.deps.person().token;
        if (!token) {
            throw new Error('this window is no longer signed in');
        }
        const res = await this.deps.fetch(call.path, { method: call.method, ...(call.body !== undefined ? { body: call.body } : {}) });
        return { status: res.status, body: await res.text() };
    }
}

/** What the person is asked, in words. */
export function describeRequest(request: DelegationRequest, name?: string): string {
    const minutes = Math.max(1, Math.round((request.grant.expiresAt - Date.now()) / 60_000));
    const reason = request.reason ? ` ("${request.reason}")` : '';
    return `A command in this session's terminal${reason} asks to build this project in environment `
        + `${request.grant.environmentId} and deploy that build there, as ${name ? name : 'you'}, for ${minutes} min. `
        + 'Nothing else: no other environment, project or call. Studio records the build and the deployment as yours.';
}
