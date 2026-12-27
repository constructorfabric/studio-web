/**
 * @jest-environment node
 */
import { execFile } from 'child_process';
import * as path from 'path';
import { SessionDelegationBroker, delegationProject } from './session-delegation-broker';
import type {
    DelegatedAnswer,
    DelegatedCall,
    DelegationApproval,
    DelegationRequest,
    SessionDelegationClient,
} from '../common/session-delegation-protocol';

const HELPER = path.join(__dirname, '..', '..', '..', '..', 'scripts', 'glasshouse', 'studio-session-api');
const ENVS = '/studio-environments/v1';

/** A browser window that answers as told and records what it was asked. */
class FakeWindow implements SessionDelegationClient {
    readonly asked: DelegationRequest[] = [];
    readonly calls: DelegatedCall[] = [];
    readonly withdrawn: string[] = [];
    readonly revoked: string[] = [];
    constructor(readonly answer: Promise<boolean> | boolean, readonly name = 'Ada') { }
    async approve(request: DelegationRequest): Promise<DelegationApproval> {
        this.asked.push(request);
        return (await this.answer) ? { approved: true, by: this.name } : { approved: false };
    }
    async withdraw(grantId: string): Promise<void> {
        this.withdrawn.push(grantId);
    }
    async revoke(grantId: string): Promise<void> {
        this.revoked.push(grantId);
    }
    async call(_grant: string, call: DelegatedCall): Promise<DelegatedAnswer> {
        this.calls.push(call);
        return { status: 200, body: JSON.stringify({ id: 'd-1', state: 'succeeded', by: this.name }) };
    }
}

function setup(now = { t: 1_000 }) {
    let n = 0;
    const broker = new SessionDelegationBroker({
        projectId: 'proj',
        now: () => now.t,
        ttlMs: 60_000,
        approvalTimeoutMs: 200,
        randomId: () => `grant-${++n}`,
    });
    return { broker, now };
}

describe('session delegation broker', () => {
    it('binds a grant to the window whose person allowed it, for this project only', async () => {
        const { broker } = setup();
        const no = new FakeWindow(false, 'Bob');
        const yes = new FakeWindow(true, 'Ada');
        broker.addWindow(no);
        broker.addWindow(yes);
        const answer = await broker.requestGrant('env-1', 'deploy x');
        expect(answer.status).toBe(201);
        expect(answer.body).toMatchObject({ grant: 'grant-1', project_id: 'proj', environment_id: 'env-1', approved_by: 'Ada' });
        expect(yes.asked[0].grant).toMatchObject({ projectId: 'proj', environmentId: 'env-1', scope: 'environments.deploy' });
        expect(no.withdrawn).toEqual(['grant-1']);

        const call = await broker.call('grant-1', { method: 'GET', path: `${ENVS}/builds/studio-1?project_id=proj` });
        expect(call.status).toBe(200);
        expect(yes.calls).toHaveLength(1);
        expect(no.calls).toHaveLength(0);
    });

    it('relays nothing outside the grant', async () => {
        const { broker } = setup();
        const w = new FakeWindow(true);
        broker.addWindow(w);
        await broker.requestGrant('env-1', undefined);
        for (const call of [
            { method: 'GET' as const, path: `${ENVS}/deployments/d?project_id=other` },
            { method: 'POST' as const, path: `${ENVS}/builds?project_id=proj`, body: '{"environment_id":"env-2"}' },
            { method: 'GET' as const, path: '/studio-llm/v1/anything?project_id=proj' },
        ]) {
            expect((await broker.call('grant-1', call)).status).toBe(403);
        }
        expect((await broker.call('nope', { method: 'GET', path: `${ENVS}/builds/studio-1/log?project_id=proj` })).status).toBe(403);
        expect(w.calls).toHaveLength(0);
    });

    it('refuses when nobody allows it, nobody answers, or no window is open', async () => {
        const { broker } = setup();
        expect((await broker.requestGrant('env-1', undefined)).status).toBe(503);
        const no = new FakeWindow(false);
        broker.addWindow(no);
        expect((await broker.requestGrant('env-1', undefined)).status).toBe(403);
        broker.removeWindow(no);
        const silent = new FakeWindow(new Promise<boolean>(() => undefined));
        broker.addWindow(silent);
        expect((await broker.requestGrant('env-1', undefined)).status).toBe(403);
        expect(silent.withdrawn).toHaveLength(1);
        expect((await broker.requestGrant('../x', undefined)).status).toBe(400);
    });

    it('ends a grant at its expiry, on revoke, and when its window closes', async () => {
        const { broker, now } = setup();
        const call = { method: 'GET' as const, path: `${ENVS}/builds/studio-1/log?project_id=proj` };
        const w = new FakeWindow(true);
        broker.addWindow(w);

        await broker.requestGrant('env-1', undefined);
        now.t += 60_000;
        expect((await broker.call('grant-1', call)).status).toBe(403);

        await broker.requestGrant('env-1', undefined);
        expect(broker.revoke('grant-2')).toBe(true);
        expect(w.revoked).toContain('grant-2');
        expect((await broker.call('grant-2', call)).status).toBe(403);

        await broker.requestGrant('env-1', undefined);
        broker.removeWindow(w);
        expect((await broker.call('grant-3', call)).status).toBe(403);
    });

    it('is on only in a hosted session, never on the desktop', () => {
        expect(delegationProject({ STUDIO_SESSION_TOKEN: 's', STUDIO_WORKSPACE_ID: 'proj' })).toBe('proj');
        expect(delegationProject({ STUDIO_WORKSPACE_ID: 'proj' })).toBeUndefined();
        expect(delegationProject({ STUDIO_SESSION_TOKEN: 's', STUDIO_WORKSPACE_ID: 'proj', STUDIO_DESKTOP_URL: 'https://x' })).toBeUndefined();
        expect(delegationProject({ STUDIO_SESSION_TOKEN: 's' })).toBeUndefined();
    });
});

/** Run the terminal helper against the broker, as a terminal of the session would. */
function helper(env: NodeJS.ProcessEnv, ...args: string[]): Promise<{ code: number; stdout: string; stderr: string }> {
    return new Promise(resolve => {
        execFile(process.execPath, [HELPER, ...args], { env: { PATH: process.env.PATH, ...env } }, (error, stdout, stderr) =>
            resolve({ code: error ? (typeof error.code === 'number' ? error.code : 1) : 0, stdout, stderr }));
    });
}

describe('studio-session-api over the broker', () => {
    let close: () => Promise<void>;
    let env: NodeJS.ProcessEnv;
    let window: FakeWindow;

    beforeEach(async () => {
        const { broker } = setup({ t: Date.now() });
        window = new FakeWindow(true, 'Ada');
        broker.addWindow(window);
        const listening = await broker.listen();
        close = listening.close;
        env = { STUDIO_SESSION_DELEGATE: listening.address };
    });
    afterEach(() => close());

    it('gets a grant, makes covered calls through the window, and revokes', async () => {
        const grant = await helper(env, 'grant', 'env-1', 'gear-demo-ship', 'main');
        expect(grant.code).toBe(0);
        expect(grant.stdout.trim()).toBe('grant-1');
        expect(grant.stderr).toMatch(/allowed by Ada/);
        expect(window.asked[0].reason).toBe('gear-demo-ship main');

        const ok = await helper(env, 'call', 'grant-1', 'GET', `${ENVS}/builds/studio-1?project_id=proj`);
        expect(ok.code).toBe(0);
        expect(JSON.parse(ok.stdout)).toMatchObject({ id: 'd-1', by: 'Ada' });

        const refused = await helper(env, 'call', 'grant-1', 'GET', `${ENVS}/builds?project_id=proj`);
        expect(refused.code).toBe(1);
        expect(refused.stderr).toMatch(/does not cover/);

        expect((await helper(env, 'revoke', 'grant-1')).code).toBe(0);
        expect(window.revoked).toEqual(['grant-1']);
        expect((await helper(env, 'call', 'grant-1', 'GET', `${ENVS}/builds/studio-1?project_id=proj`)).code).toBe(1);
    });

    it('is refused without the secret, and says so outside a session', async () => {
        const [base] = String(env.STUDIO_SESSION_DELEGATE).split('#');
        expect((await helper({ STUDIO_SESSION_DELEGATE: `${base}#wrong` }, 'grant', 'env-1')).code).toBe(1);
        expect(window.asked).toHaveLength(0);
        const outside = await helper({}, 'grant', 'env-1');
        expect(outside.code).toBe(2);
        expect(outside.stderr).toMatch(/STUDIO_SESSION_DELEGATE is not set/);
        expect((await helper({ STUDIO_SESSION_DELEGATE: 'http://example.com:1#s' }, 'grant', 'env-1')).stderr).toMatch(/loopback/);
    });
});
