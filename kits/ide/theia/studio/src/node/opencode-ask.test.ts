/**
 * @jest-environment node
 */
import { EventEmitter } from 'events';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { PassThrough } from 'stream';
import { GLASSHOUSE_FALLBACK_POLICY } from '../common/glasshouse-boundary';
import { OpenCodeAsk, OpenCodeProcess, OpenCodeRelayLink, OpenCodeSpawn, openCodeStep, readOnlyTurnConfig } from './opencode-ask';

const RELAY = JSON.stringify({ model: 'studio/m', enabled_providers: ['studio'] });

/** A relay that records the keys it holds and the token each one gives. */
function relay(): OpenCodeRelayLink & { held: Map<string, () => string> } {
    const held = new Map<string, () => string>();
    return {
        held,
        register: (key, token) => { held.set(key, token); return RELAY; },
        unregister: key => { held.delete(key); },
        address: () => 'http://127.0.0.1:4000',
    };
}

/** A process that prints `lines` and exits with `code`, recording how it was started. */
function fakeSpawn(lines: object[], code = 0, seen: { args?: readonly string[]; env?: NodeJS.ProcessEnv; cwd?: string } = {}): OpenCodeSpawn {
    return (_command, args, options) => {
        seen.args = args;
        seen.env = options.env;
        seen.cwd = options.cwd;
        const events = new EventEmitter();
        const stdout = new PassThrough();
        const stderr = new PassThrough();
        setImmediate(() => {
            stdout.write(lines.map(l => JSON.stringify(l)).join('\n').slice(0, 25));
            stdout.write(lines.map(l => JSON.stringify(l)).join('\n').slice(25) + '\n');
            stderr.write('a line of the code it read');
            stdout.end();
            setImmediate(() => events.emit('close', code));
        });
        return Object.assign(events, { stdout, stderr, kill: () => true }) as unknown as OpenCodeProcess;
    };
}

describe('readOnlyTurnConfig', () => {
    it('keeps the relay as the only provider and the boundary, and denies every tool that writes or runs', () => {
        const policy = { ...GLASSHOUSE_FALLBACK_POLICY, shellAllow: ['npm test'] };
        const config = readOnlyTurnConfig(RELAY, policy, { guard: '/guard', workspace: '/ws', audit: '/a.jsonl' });
        expect(config.enabled_providers).toEqual(['studio']);
        const permissions = config.permissions as Array<{ action: string; resource: string; effect: string }>;
        expect(permissions).toEqual(expect.arrayContaining([
            { action: 'edit', resource: '*', effect: 'deny' },
            { action: 'write', resource: '*', effect: 'deny' },
            { action: 'shell', resource: '*', effect: 'deny' },
        ]));
        // The IDE's chat may run `npm test`; an outside client's turn runs nothing.
        expect(permissions.some(p => p.effect === 'allow')).toBe(false);
        const policies = config.policies as Array<{ resource: string; effect: string }>;
        expect(policies.some(p => p.resource === 'shell:npm test')).toBe(false);
        expect(policies).toEqual(expect.arrayContaining([{ action: 'tool.use', resource: 'bash:*', effect: 'deny' }]));
        expect(config.tools).toMatchObject({ edit: false, write: false, patch: false, bash: false });
        expect(config.plugins).toEqual([expect.objectContaining({ package: '/guard' })]);
    });
});

describe('openCodeStep', () => {
    it("names the tool and its kind, never its input", () => {
        expect(openCodeStep('read')).toEqual({ kind: 'search', summary: 'read' });
        expect(openCodeStep('bash')).toEqual({ kind: 'command', summary: 'bash' });
        expect(openCodeStep('edit')).toEqual({ kind: 'file_change', summary: 'edit' });
        expect(openCodeStep('mcp server/../x;rm')).toEqual({ kind: 'tool', summary: 'mcpserver..xrm' });
    });
});

describe('OpenCodeAsk', () => {
    const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'oc-ask-'));
    const program = path.join(workspace, 'opencode');
    fs.writeFileSync(program, '');
    const env = { OPENCHAMBER_OPENCODE_PATH: program, STUDIO_WORKSPACE_ROOT: workspace, THEIA_CONFIG_DIR: workspace, OPENAI_API_KEY: 'sk-shared' };
    afterAll(() => fs.rmSync(workspace, { recursive: true, force: true }));

    it("runs `opencode run` read-only with the caller's token held by the relay, and reads its answer", async () => {
        const link = relay();
        const seen: Parameters<typeof fakeSpawn>[2] = {};
        let token: string | undefined;
        const spawn: OpenCodeSpawn = (command, args, options) => {
            token = link.held.get(options.env.STUDIO_OPENCODE_RELAY_KEY ?? '')?.();
            return fakeSpawn([
                { type: 'step_start', sessionID: 'ses_9' },
                { type: 'tool_use', part: { tool: 'grep', state: { input: { pattern: 'priceWithTax' } } } },
                { type: 'text', part: { text: 'It adds the rate.' } },
                { type: 'step_finish' },
            ], 0, seen)(command, args, options);
        };
        const steps: unknown[] = [];
        const threads: string[] = [];
        const ask = new OpenCodeAsk(link, () => '/guard', env, spawn);
        expect(ask.available()).toBe(true);
        const result = await ask.turn({ prompt: '--how?', token: 'jwt-1', deadline: Date.now() + 60_000 }, s => steps.push(s), t => threads.push(t));
        expect(result).toEqual({ answer: 'It adds the rate.', threadId: 'ses_9' });
        expect(token).toBe('jwt-1');
        expect(steps).toEqual([{ kind: 'search', summary: 'grep' }]);
        expect(threads).toEqual(['ses_9']);
        expect(seen.args).toEqual(['run', '--format', 'json', '--', '--how?']);
        expect(seen.cwd).toBe(workspace);
        expect(JSON.stringify(seen.args)).not.toContain('jwt-1');
        expect(JSON.stringify(seen.env)).not.toContain('jwt-1');
        expect(seen.env?.OPENAI_API_KEY).toBeUndefined();
        expect(seen.env?.OPENCODE_DISABLE_PROJECT_CONFIG).toBe('1');
        expect(JSON.parse(seen.env?.OPENCODE_CONFIG_CONTENT ?? '{}').tools).toMatchObject({ bash: false, edit: false });
        // The key is the turn's only: the relay forgets it when the turn ends.
        expect(link.held.size).toBe(0);
    });

    it('continues a session by its id', async () => {
        const seen: Parameters<typeof fakeSpawn>[2] = {};
        const ask = new OpenCodeAsk(relay(), () => '/guard', env, fakeSpawn([{ type: 'text', part: { text: 'ok' } }], 0, seen));
        await ask.turn({ prompt: 'and then?', token: 't', threadId: 'ses_9', deadline: Date.now() + 60_000 }, () => undefined, () => undefined);
        expect(seen.args).toEqual(['run', '--format', 'json', '--session', 'ses_9', '--', 'and then?']);
    });

    it("fails with the agent's error or the exit code, never with what the program printed", async () => {
        const failing = new OpenCodeAsk(relay(), () => '/guard', env, fakeSpawn([{ type: 'error', error: { name: 'ProviderAuthError', data: { message: 'the key was refused' } } }]));
        await expect(failing.turn({ prompt: 'q', token: 't', deadline: Date.now() + 60_000 }, () => undefined, () => undefined))
            .rejects.toThrow('the key was refused');
        const crashed = new OpenCodeAsk(relay(), () => '/guard', env, fakeSpawn([], 3));
        const error = await crashed.turn({ prompt: 'q', token: 't', deadline: Date.now() + 60_000 }, () => undefined, () => undefined).catch(e => e as Error);
        expect((error as Error).message).toBe('OpenCode stopped with exit code 3');
    });

    it('is not available without the program, the relay or a workspace', () => {
        expect(new OpenCodeAsk(relay(), () => '/guard', { ...env, OPENCHAMBER_OPENCODE_PATH: path.join(workspace, 'missing') }).available()).toBe(false);
        expect(new OpenCodeAsk({ ...relay(), address: () => undefined }, () => '/guard', env).available()).toBe(false);
        expect(new OpenCodeAsk(relay(), () => '/guard', { OPENCHAMBER_OPENCODE_PATH: program }).available()).toBe(false);
    });
});
