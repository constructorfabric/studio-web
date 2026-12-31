// The IDE answers only what comes through the session's gate.
//
// The gate (kits/ide/theia/docker/entrypoint.sh) owns the session's port and
// forwards to the IDE on 127.0.0.1:3004. When the entrypoint gives both a key
// (STUDIO_IDE_GATE_KEY), the gate adds it to every request and upgrade it
// forwards, and the IDE refuses any HTTP request or socket that does not carry
// it: before its own middleware runs, so nothing else on the loopback is
// handed the IDE's connection cookie or its services. The key is read once,
// when this module loads, and taken out of the environment, so the processes
// the IDE starts (terminals, the plugin host, the agent's server and its
// commands) never inherit it. Without a key (desktop Studio, an older
// entrypoint) nothing changes.

import * as http from 'http';
import { timingSafeEqual } from 'crypto';
import { inject, injectable, optional } from '@theia/core/shared/inversify';
import { BackendApplicationContribution, EarlyExpressMiddleware } from '@theia/core/lib/node/backend-application';
import { WsRequestValidatorContribution } from '@theia/core/lib/node/ws-request-validators';

export const IDE_GATE_HEADER = 'x-studio-ide-gate';
export const IDE_GATE_KEY_ENV = 'STUDIO_IDE_GATE_KEY';

/** The gate's key, taken out of the environment it was read from. */
export function takeGateKey(env: NodeJS.ProcessEnv = process.env): string {
    const key = (env[IDE_GATE_KEY_ENV] ?? '').trim();
    delete env[IDE_GATE_KEY_ENV];
    return key;
}

/** Whether a request carries the gate's key; always true without a key. */
export function fromGate(headers: http.IncomingHttpHeaders, key: string): boolean {
    if (!key) {
        return true;
    }
    const value = headers[IDE_GATE_HEADER];
    if (typeof value !== 'string') {
        return false;
    }
    const given = Buffer.from(value, 'utf8');
    const expected = Buffer.from(key, 'utf8');
    return given.byteLength === expected.byteLength && timingSafeEqual(given, expected);
}

const GATE_KEY = takeGateKey();

@injectable()
export class IdeGateCheck implements BackendApplicationContribution, WsRequestValidatorContribution {
    protected readonly key: string = GATE_KEY;

    @inject(EarlyExpressMiddleware) @optional()
    protected readonly earlyMiddleware: EarlyExpressMiddleware | undefined;

    initialize(): void {
        const key = this.key;
        if (!key) {
            return;
        }
        // First of all early middleware: Theia's own sets its connection cookie
        // on the way through, and a refused request must not get it.
        this.earlyMiddleware?.handlers.unshift((req, res, next) => {
            if (fromGate(req.headers, key)) {
                next();
            } else {
                res.sendStatus(403);
            }
        });
    }

    allowWsUpgrade(request: http.IncomingMessage): boolean {
        return fromGate(request.headers, this.key);
    }
}
