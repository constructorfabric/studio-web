/** @jest-environment node */

import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { createHash } from 'crypto';
import { SESSION_GATE_DIGEST_ENV, sessionSecretDigests, sessionSecrets, withoutSessionSecrets } from './session-secrets';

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

    it("does not take the gate token's digest for a secret", () => {
        expect(sessionSecrets({ [SESSION_GATE_DIGEST_ENV]: 'ab'.repeat(32) }, home)).toEqual([]);
    });
});

// A made-up gate token, in the backend's form: 64 lowercase hex characters.
const TOKEN = '0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0';
const DIGEST = createHash('sha256').update(TOKEN).digest('hex');

describe('sessionSecretDigests', () => {
    it("is the gate token's digest the entrypoint set, and nothing for a missing or malformed one", () => {
        expect(sessionSecretDigests({ [SESSION_GATE_DIGEST_ENV]: DIGEST })).toEqual([DIGEST]);
        expect(sessionSecretDigests({ [SESSION_GATE_DIGEST_ENV]: DIGEST.toUpperCase() })).toEqual([DIGEST]);
        expect(sessionSecretDigests({})).toEqual([]);
        expect(sessionSecretDigests({ [SESSION_GATE_DIGEST_ENV]: 'not-a-digest' })).toEqual([]);
    });
});

describe('withoutSessionSecrets', () => {
    it('replaces every occurrence, the longer value first', () => {
        const secrets = ['npm_MirrorReadOnly0123456789-and-more', 'npm_MirrorReadOnly0123456789'];
        expect(withoutSessionSecrets('a npm_MirrorReadOnly0123456789-and-more b npm_MirrorReadOnly0123456789', secrets, '[x]'))
            .toEqual({ text: 'a [x] b [x]', count: 2 });
    });

    it('takes out the gate token by its digest, alone or inside a longer hex run, and leaves other hex text alone', () => {
        const other = createHash('sha256').update('a file').digest('hex');
        expect(withoutSessionSecrets(`token=${TOKEN}; cookie ${TOKEN}`, [], '[x]', [DIGEST])).toEqual({ text: 'token=[x]; cookie [x]', count: 2 });
        expect(withoutSessionSecrets(`ff${TOKEN}00`, [], '[x]', [DIGEST])).toEqual({ text: 'ff[x]00', count: 1 });
        expect(withoutSessionSecrets(`sha256 ${other} and ${other}${other}`, [], '[x]', [DIGEST]))
            .toEqual({ text: `sha256 ${other} and ${other}${other}`, count: 0 });
        expect(withoutSessionSecrets(TOKEN.toUpperCase(), [], '[x]', [DIGEST]).count).toBe(0);
    });
});
