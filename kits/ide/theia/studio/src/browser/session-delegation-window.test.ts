import { SessionDelegationWindow, type DelegationWindowDeps } from './session-delegation-window';
import type { DelegationRequest } from '../common/session-delegation-protocol';

const NOW = 5_000;
const request = (id = 'g1', environmentId = 'env-1'): DelegationRequest => ({
    grant: { id, scope: 'environments.deploy', projectId: 'proj', environmentId, expiresAt: NOW + 60_000 },
    reason: 'deploy',
});
const STATUS = '/studio-environments/v1/deployments/d/status?project_id=proj';

function setup(over: Partial<DelegationWindowDeps> = {}) {
    const fetched: { path: string; init: { method: string; body?: string } }[] = [];
    const state = { token: 'member-jwt', now: NOW };
    const window = new SessionDelegationWindow({
        person: () => ({ token: state.token, name: 'Ada' }),
        ask: async () => true,
        fetch: async (path, init) => {
            fetched.push({ path, init });
            return { status: 200, text: async () => '{"state":"running"}' };
        },
        now: () => state.now,
        ...over,
    });
    return { window, fetched, state };
}

describe('a window lending its person', () => {
    it('asks its person, then makes the allowed calls itself; the token never leaves', async () => {
        const { window, fetched } = setup();
        expect(await window.approve(request())).toEqual({ approved: true, by: 'Ada' });
        const answer = await window.call('g1', { method: 'GET', path: STATUS });
        expect(answer).toEqual({ status: 200, body: '{"state":"running"}' });
        expect(fetched).toEqual([{ path: STATUS, init: { method: 'GET' } }]);
        expect(JSON.stringify(answer)).not.toContain('member-jwt');
    });

    it('does not lend a person it does not have, or one who said no', async () => {
        const signedOut = setup();
        signedOut.state.token = '';
        expect((await signedOut.window.approve(request())).approved).toBe(false);
        const no = setup({ ask: async () => false });
        expect((await no.window.approve(request())).approved).toBe(false);
        await expect(no.window.call('g1', { method: 'GET', path: STATUS })).rejects.toThrow(/did not allow/);
    });

    it('re-checks every call against what it allowed, whatever the IDE backend asks', async () => {
        const { window, fetched } = setup();
        await window.approve(request());
        await expect(window.call('g1', { method: 'GET', path: '/studio-environments/v1/deployments/d/logs?project_id=proj' })).rejects.toThrow(/refused/);
        await expect(window.call('g1', { method: 'POST', path: '/studio-environments/v1/builds?project_id=proj', body: '{"environment_id":"env-2"}' })).rejects.toThrow(/refused/);
        await expect(window.call('g2', { method: 'GET', path: STATUS })).rejects.toThrow(/did not allow/);
        expect(fetched).toHaveLength(0);
    });

    it('drops a question answered elsewhere, a revoked grant and an expired one', async () => {
        let release!: (v: boolean) => void;
        const slow = setup({ ask: () => new Promise<boolean>(r => { release = r; }) });
        const pending = slow.window.approve(request());
        await slow.window.withdraw('g1');
        release(true);
        expect((await pending).approved).toBe(false);

        const { window, state } = setup();
        await window.approve(request('g1'));
        await window.revoke('g1');
        await expect(window.call('g1', { method: 'GET', path: STATUS })).rejects.toThrow(/did not allow/);
        await window.approve(request('g2'));
        state.now = NOW + 60_000;
        await expect(window.call('g2', { method: 'GET', path: STATUS })).rejects.toThrow(/expired/);
    });
});
