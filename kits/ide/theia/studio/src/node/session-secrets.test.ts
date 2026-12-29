/** @jest-environment node */

import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { sessionSecrets, withoutSessionSecrets } from './session-secrets';

describe('sessionSecrets', () => {
    let home: string;
    beforeEach(() => {
        home = fs.mkdtempSync(path.join(os.tmpdir(), 'session-secrets-'));
    });
    afterEach(() => fs.rmSync(home, { recursive: true, force: true }));

    it("reads npm's credentials from ~/.npmrc, whatever the registry, and leaves references and its other keys alone", () => {
        fs.writeFileSync(path.join(home, '.npmrc'), [
            '# >>> glasshouse session (session-entrypoint) >>>',
            '//npm-mirror.example.com/repository/npm/:_authToken=npm_MirrorReadOnly0123456789',
            '# <<< glasshouse session <<<',
            '//other.example.com/:_authToken=${OTHER_TOKEN}',
            '_auth="dXNlcjpwYXNzd29yZC1sb25nLWVub3VnaA=="',
            'registry=https://registry.example.com/',
            '',
        ].join('\r\n'));
        expect(sessionSecrets({}, home).sort()).toEqual(['dXNlcjpwYXNzd29yZC1sb25nLWVub3VnaA==', 'npm_MirrorReadOnly0123456789']);
    });

    it('takes the values of the variables named like secrets, but not short ones, paths or addresses', () => {
        const env = {
            GLASSHOUSE_NPM_TOKEN: 'npm_MirrorReadOnly0123456789',
            STUDIO_OPENCODE_RELAY_KEY: 'a-relay-key-of-some-length',
            SHORT_TOKEN: 'abc',
            GOOGLE_APPLICATION_CREDENTIALS: '/var/run/secrets/key.json',
            KEYCLOAK_URL: 'https://keycloak.example.com/realms/studio',
            PATH: '/usr/bin:/bin:and-a-long-enough-value',
        };
        expect(sessionSecrets(env, home)).toEqual(['npm_MirrorReadOnly0123456789', 'a-relay-key-of-some-length']);
    });

    it('reads nothing without ~/.npmrc', () => {
        expect(sessionSecrets({}, home)).toEqual([]);
    });
});

describe('withoutSessionSecrets', () => {
    it('replaces every occurrence, the longer value first', () => {
        const secrets = ['npm_MirrorReadOnly0123456789-and-more', 'npm_MirrorReadOnly0123456789'];
        expect(withoutSessionSecrets('a npm_MirrorReadOnly0123456789-and-more b npm_MirrorReadOnly0123456789', secrets, '[x]'))
            .toEqual({ text: 'a [x] b [x]', count: 2 });
    });
});
