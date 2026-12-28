import { permits, type DelegatedCall, type DelegationGrant } from './session-delegation-protocol';

const NOW = 1_000_000;
const GRANT: DelegationGrant = {
    id: 'g1',
    scope: 'environments.deploy',
    projectId: 'p-1',
    environmentId: 'env-1',
    expiresAt: NOW + 60_000,
};
const ENVS = '/studio-environments/v1';
const deploy = (body: Record<string, unknown>): DelegatedCall =>
    ({ method: 'POST', path: `${ENVS}/deployments?project_id=p-1`, body: JSON.stringify({ environment_id: 'env-1', profile: 'prod', product: '', build: 'studio-abc', ...body }) });

const check = (call: DelegatedCall, grant: DelegationGrant = GRANT) => permits(grant, call, NOW);

describe('what a build-and-deploy grant covers', () => {
    it('covers starting a build, reading it and its log, deploying it and reading the deployment status', () => {
        expect(check({ method: 'POST', path: `${ENVS}/builds?project_id=p-1`, body: '{"environment_id":"env-1","ref":"feature/x"}' })).toBeUndefined();
        expect(check({ method: 'GET', path: `${ENVS}/builds/studio-abc?project_id=p-1` })).toBeUndefined();
        expect(check({ method: 'GET', path: `${ENVS}/builds/studio-abc/log?project_id=p-1` })).toBeUndefined();
        expect(check(deploy({}))).toBeUndefined();
        expect(check(deploy({ action: 'install', images: [] }))).toBeUndefined();
        expect(check({ method: 'GET', path: `${ENVS}/deployments/d-9/status?project_id=p-1` })).toBeUndefined();
    });

    it('refuses another environment, named in the body', () => {
        expect(check({ method: 'POST', path: `${ENVS}/builds?project_id=p-1`, body: '{"environment_id":"env-2"}' })).toMatch(/another environment/);
        expect(check(deploy({ environment_id: 'env-2' }))).toMatch(/another environment/);
        expect(check({ method: 'POST', path: `${ENVS}/builds?project_id=p-1`, body: 'not json' })).toMatch(/not JSON/);
        expect(check({ method: 'POST', path: `${ENVS}/builds?project_id=p-1`, body: '[]' })).toBeDefined();
    });

    it('lets a deployment install only what a build published', () => {
        expect(check(deploy({ build: undefined }))).toMatch(/name the build/);
        expect(check(deploy({ chart: 'H4sI' }))).toMatch(/chart/);
        expect(check(deploy({ chart_ref: 'oci://x/y' }))).toMatch(/chart_ref/);
        expect(check(deploy({ images: [{ app: 'a', image: 'evil/x:1' }] }))).toMatch(/images/);
        expect(check(deploy({ redeploy_of: '00000000-0000-0000-0000-000000000000' }))).toMatch(/redeploy_of/);
        expect(check(deploy({ preview: {} }))).toMatch(/preview/);
        expect(check(deploy({ action: 'uninstall' }))).toMatch(/only an install/);
    });

    it('refuses another project, a second project or any other query', () => {
        expect(check({ method: 'GET', path: `${ENVS}/builds/b?project_id=p-2` })).toMatch(/project_id/);
        expect(check({ method: 'GET', path: `${ENVS}/builds/b?project_id=p-1&project_id=p-2` })).toMatch(/project_id/);
        expect(check({ method: 'GET', path: `${ENVS}/builds/b?project_id=p-1&scope=t` })).toMatch(/project_id/);
        expect(check({ method: 'GET', path: `${ENVS}/builds/b` })).toMatch(/project_id/);
    });

    it('refuses every other call', () => {
        expect(check({ method: 'POST', path: `${ENVS}/environments/env-1/push-tokens?project_id=p-1`, body: '{"environment_id":"env-1"}' })).toBeDefined();
        expect(check({ method: 'GET', path: `${ENVS}/builds?project_id=p-1` })).toBeDefined();
        expect(check({ method: 'GET', path: `${ENVS}/deployments/d?project_id=p-1` })).toBeDefined();
        expect(check({ method: 'GET', path: `${ENVS}/deployments/d/logs?project_id=p-1` })).toBeDefined();
        expect(check({ method: 'POST', path: `${ENVS}/deployments/d/decisions?project_id=p-1`, body: '{"environment_id":"env-1"}' })).toBeDefined();
        expect(check({ method: 'POST', path: `${ENVS}/builds/b/deploy?project_id=p-1`, body: '{"environment_id":"env-1"}' })).toBeDefined();
        expect(check({ method: 'GET', path: '/studio-llm/v1/builds/b?project_id=p-1' })).toBeDefined();
        expect(check({ method: 'DELETE' as 'GET', path: `${ENVS}/builds/b?project_id=p-1` })).toBeDefined();
        expect(check({ method: 'GET', path: `${ENVS}/builds/b?project_id=p-1`, body: 'x' })).toMatch(/no body/);
    });

    it('refuses paths that could mean something else past a proxy', () => {
        for (const path of [
            `${ENVS}/builds/../environments?project_id=p-1`,
            `${ENVS}/builds/%2e%2e/x?project_id=p-1`,
            `${ENVS}/builds/a%2Fb?project_id=p-1`,
            `${ENVS}/builds/a\\b?project_id=p-1`,
            `//evil${ENVS}/builds/b?project_id=p-1`,
            `${ENVS}//builds/b?project_id=p-1`,
            `http://evil${ENVS}/builds/b?project_id=p-1`,
            `${ENVS}/builds/b?project_id=p-1#x`,
        ]) {
            expect(check({ method: 'GET', path })).toBeDefined();
        }
    });

    it('ends at its expiry', () => {
        const call: DelegatedCall = { method: 'GET', path: `${ENVS}/builds/b?project_id=p-1` };
        expect(permits(GRANT, call, GRANT.expiresAt - 1)).toBeUndefined();
        expect(permits(GRANT, call, GRANT.expiresAt)).toMatch(/expired/);
    });
});
