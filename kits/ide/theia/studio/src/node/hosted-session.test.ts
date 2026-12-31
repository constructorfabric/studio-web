/**
 * @jest-environment node
 */
import { hostedSession } from './hosted-session';
import { delegationProject } from './session-delegation-broker';
import { orcaHost } from './orca-cli';
import { pairsByHand } from './orca-terminal-bridge';

describe('hostedSession', () => {
    it('is hosted when the entrypoint says so, without the session token', () => {
        expect(hostedSession({ STUDIO_HOSTED_SESSION: '1' })).toBe(true);
    });

    it('is hosted when an older entrypoint passes the token itself', () => {
        expect(hostedSession({ STUDIO_SESSION_TOKEN: 'gate' })).toBe(true);
    });

    it('is not hosted on a person\'s own machine, or with an empty or other value', () => {
        expect(hostedSession({})).toBe(false);
        expect(hostedSession({ STUDIO_HOSTED_SESSION: '0' })).toBe(false);
        expect(hostedSession({ STUDIO_HOSTED_SESSION: ' ', STUDIO_SESSION_TOKEN: ' ' })).toBe(false);
    });

    it('is what the hosted-session checks follow, with no token in the environment', () => {
        const env = { STUDIO_HOSTED_SESSION: '1', STUDIO_WORKSPACE_ID: 'proj' };
        expect(delegationProject(env)).toBe('proj');
        expect(orcaHost(env)).toBe('session');
        expect(pairsByHand(env)).toBe(false);
        expect(delegationProject({ STUDIO_WORKSPACE_ID: 'proj' })).toBeUndefined();
        expect(orcaHost({})).toBe('local');
        expect(pairsByHand({})).toBe(true);
    });
});
