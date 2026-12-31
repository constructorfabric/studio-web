/**
 * @jest-environment node
 */
import 'reflect-metadata';
import type * as http from 'http';

type IdeGate = typeof import('./ide-gate');
type Handler = (req: { headers: http.IncomingHttpHeaders }, res: { sendStatus(code: number): void }, next: () => void) => void;

/** Loads the module afresh with `key` (or none) in the environment it reads. */
function loadWith(key: string | undefined): IdeGate {
    if (key === undefined) {
        delete process.env.STUDIO_IDE_GATE_KEY;
    } else {
        process.env.STUDIO_IDE_GATE_KEY = key;
    }
    let mod: IdeGate | undefined;
    jest.isolateModules(() => {
        mod = require('./ide-gate');
    });
    return mod!;
}

/** A check with an early-middleware list that already holds Theia's own handler. */
function checkWith(mod: IdeGate): { check: InstanceType<IdeGate['IdeGateCheck']>; handlers: Handler[]; theiaOwn: Handler } {
    const theiaOwn: Handler = (_req, _res, next) => next();
    const handlers: Handler[] = [theiaOwn];
    const check = new mod.IdeGateCheck();
    (check as unknown as { earlyMiddleware: { handlers: Handler[] } }).earlyMiddleware = { handlers };
    check.initialize();
    return { check, handlers, theiaOwn };
}

function answer(handler: Handler, headers: http.IncomingHttpHeaders): { status?: number; passed: boolean } {
    const seen: { status?: number; passed: boolean } = { passed: false };
    handler({ headers }, { sendStatus: code => { seen.status = code; } }, () => { seen.passed = true; });
    return seen;
}

afterEach(() => {
    delete process.env.STUDIO_IDE_GATE_KEY;
});

describe('takeGateKey', () => {
    it('returns the key and takes it out of the environment', () => {
        const { takeGateKey } = loadWith(undefined);
        const env: NodeJS.ProcessEnv = { STUDIO_IDE_GATE_KEY: ' a-key ', PATH: '/bin' };
        expect(takeGateKey(env)).toBe('a-key');
        expect(env).toEqual({ PATH: '/bin' });
    });

    it('returns an empty key when there is none', () => {
        const { takeGateKey } = loadWith(undefined);
        expect(takeGateKey({})).toBe('');
    });
});

describe('fromGate', () => {
    it('accepts only the exact key', () => {
        const { fromGate } = loadWith(undefined);
        expect(fromGate({ 'x-studio-ide-gate': 'the-key' }, 'the-key')).toBe(true);
        expect(fromGate({ 'x-studio-ide-gate': 'the-kez' }, 'the-key')).toBe(false);
        expect(fromGate({ 'x-studio-ide-gate': 'the-key-longer' }, 'the-key')).toBe(false);
        expect(fromGate({ 'x-studio-ide-gate': '' }, 'the-key')).toBe(false);
        expect(fromGate({ 'x-studio-ide-gate': ['the-key', 'the-key'] as unknown as string }, 'the-key')).toBe(false);
        expect(fromGate({}, 'the-key')).toBe(false);
    });

    it('accepts everything when there is no key', () => {
        const { fromGate } = loadWith(undefined);
        expect(fromGate({}, '')).toBe(true);
    });
});

describe('IdeGateCheck with a key', () => {
    it('reads the key once and leaves none in the environment for the processes the IDE starts', () => {
        loadWith('session-key');
        expect(process.env.STUDIO_IDE_GATE_KEY).toBeUndefined();
    });

    it('puts its check before Theia\'s own early middleware', () => {
        const { handlers, theiaOwn } = checkWith(loadWith('session-key'));
        expect(handlers).toHaveLength(2);
        expect(handlers[1]).toBe(theiaOwn);
    });

    it('refuses an HTTP request without the key and passes one with it', () => {
        const { handlers } = checkWith(loadWith('session-key'));
        expect(answer(handlers[0], {})).toEqual({ status: 403, passed: false });
        expect(answer(handlers[0], { 'x-studio-ide-gate': 'a-guess' })).toEqual({ status: 403, passed: false });
        expect(answer(handlers[0], { 'x-studio-ide-gate': 'session-key' })).toEqual({ passed: true });
    });

    it('refuses a socket without the key and allows one with it', () => {
        const { check } = checkWith(loadWith('session-key'));
        expect(check.allowWsUpgrade({ headers: {} } as http.IncomingMessage)).toBe(false);
        expect(check.allowWsUpgrade({ headers: { 'x-studio-ide-gate': 'a-guess' } } as unknown as http.IncomingMessage)).toBe(false);
        expect(check.allowWsUpgrade({ headers: { 'x-studio-ide-gate': 'session-key' } } as unknown as http.IncomingMessage)).toBe(true);
    });
});

describe('IdeGateCheck without a key', () => {
    it('adds no middleware and allows every socket', () => {
        const { check, handlers } = checkWith(loadWith(undefined));
        expect(handlers).toHaveLength(1);
        expect(check.allowWsUpgrade({ headers: {} } as http.IncomingMessage)).toBe(true);
    });
});
