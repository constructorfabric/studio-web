// The session's own secrets, by value, so the Glasshouse filters can take them
// out of what leaves the session: the text sent to the model and the answers
// an outside client reads.
//
// The agent's commands can read what the session user can (Landlock limits
// their writes, not their reads): a test it writes can print the npm token
// session-entrypoint puts in ~/.npmrc for `pnpm install`, or a variable the
// guard took out of its environment but that it can still read (another
// process's /proc/<pid>/environ, a file that names it). The
// patterns of a known token format do not catch a mirror's token; its value
// does.

import { createHash } from 'crypto';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';

/** Variables whose value is a secret, as the guard names them (glasshouse-guard/index.js, SECRET_ENV). */
const SECRET_NAME = /(KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL)/i;
/** npm's credentials in an .npmrc: `//host/path/:_authToken=…`, `_auth`, `_password`, scoped or not. */
const NPMRC_CREDENTIAL = /^\s*(?:\S*:)?(?:_authToken|_auth|_password)\s*=\s*(\S+)\s*$/;
/** Shorter values say too little to look for: they would match ordinary text. */
const MIN_LENGTH = 16;

const plausible = (value: string): boolean =>
    value.length >= MIN_LENGTH && !/\s/.test(value) && !value.includes('${') && !value.includes('://') && !value.startsWith('/');

/**
 * The values to take out: npm's credentials in `~/.npmrc` and the values of
 * the variables named like secrets, longest first so a value holding another
 * goes whole. A file that cannot be read adds nothing.
 */
export function sessionSecrets(env: NodeJS.ProcessEnv = process.env, home: string = os.homedir()): string[] {
    const found = new Set<string>();
    for (const [name, value] of Object.entries(env)) {
        if (SECRET_NAME.test(name) && typeof value === 'string' && plausible(value)) {
            found.add(value);
        }
    }
    let npmrc = '';
    try {
        npmrc = fs.readFileSync(path.join(home, '.npmrc'), 'utf8');
    } catch {
        // No ~/.npmrc: nothing of it to take out.
    }
    for (const line of npmrc.split('\n')) {
        const value = NPMRC_CREDENTIAL.exec(line)?.[1].replace(/^(["'])(.*)\1$/, '$2');
        if (value && plausible(value)) {
            found.add(value);
        }
    }
    return [...found].sort((a, b) => b.length - a.length);
}

/**
 * The variable with the SHA-256 of the session's gate token (64 lowercase hex characters, set by the entrypoint).
 * The token itself stays with the gate; the filters get only its digest, and find the token by it. The name holds
 * none of SECRET_NAME's words: the digest is not a secret, and is not taken out as one.
 */
export const SESSION_GATE_DIGEST_ENV = 'STUDIO_SESSION_GATE_SHA256';
/** The gate token's form: two random UUIDs, hex, without dashes (studio_session/service.rs). */
const TOKEN_LENGTH = 64;
const HEX_RUN = /[0-9a-f]{64,}/g;

/** The digests of the secrets the session holds by digest only: the gate token's, when the entrypoint set it. */
export function sessionSecretDigests(env: NodeJS.ProcessEnv = process.env): string[] {
    const digest = env[SESSION_GATE_DIGEST_ENV]?.trim().toLowerCase();
    return digest && /^[0-9a-f]{64}$/.test(digest) ? [digest] : [];
}

/**
 * `text` with every one of `secrets` replaced by `marker`, and how many were. With `digests`, also every run of
 * 64 hex characters whose SHA-256 is one of them (inside a longer hex run too); other hex text stays as it is.
 */
export function withoutSessionSecrets(text: string, secrets: readonly string[], marker: string, digests: readonly string[] = []): { text: string; count: number } {
    let count = 0;
    let out = text;
    for (const secret of secrets) {
        const parts = out.split(secret);
        count += parts.length - 1;
        out = parts.join(marker);
    }
    if (digests.length) {
        const wanted = new Set(digests);
        out = out.replace(HEX_RUN, run => {
            let kept = '';
            let at = 0;
            for (let start = 0; start + TOKEN_LENGTH <= run.length; start++) {
                const window = run.slice(start, start + TOKEN_LENGTH);
                if (wanted.has(createHash('sha256').update(window).digest('hex'))) {
                    kept += run.slice(at, start) + marker;
                    count++;
                    at = start + TOKEN_LENGTH;
                    start = at - 1;
                }
            }
            return kept + run.slice(at);
        });
    }
    return { text: out, count };
}
