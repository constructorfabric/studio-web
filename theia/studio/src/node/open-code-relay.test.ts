/** @jest-environment node */

import 'reflect-metadata';
import * as http from 'http';
import { OpenCodeConnection, OpenCodeRelay } from './open-code-relay';

it('streams completions under the current viewer token and disables disconnected credentials', async () => {
    const received: Array<{ url?: string; bearer?: string }> = [];
    const gateway = http.createServer((req, res) => {
        received.push({ url: req.url, bearer: req.headers.authorization });
        req.resume();
        res.writeHead(200, { 'Content-Type': 'text/event-stream' });
        res.end('data: hello\n\ndata: [DONE]\n\n');
    });
    await new Promise<void>(resolve => gateway.listen(0, '127.0.0.1', resolve));
    const address = gateway.address() as { port: number };
    const relay = new OpenCodeRelay({
        STUDIO_LLM_AUTH: 'bearer',
        OPENAI_BASE_URL: `http://127.0.0.1:${address.port}/studio-llm/v1/workspaces/work/providers/openai`,
        STUDIO_OPENCODE_PROVIDER: 'token-factory',
        STUDIO_OPENCODE_MODEL: 'test-model',
    });
    await relay.initialize();
    try {
        const first = new OpenCodeConnection(relay);
        const second = new OpenCodeConnection(relay);
        const connect = (connection: OpenCodeConnection) => {
            const env: NodeJS.ProcessEnv = {};
            connection.process(env);
            const config = JSON.parse(env.OPENCODE_CONFIG_CONTENT!);
            expect(config.model).toBe('studio/test-model');
            expect(config.enabled_providers).toEqual(['studio']);
            expect(config.providers.studio.settings.apiKey).toBe('{env:STUDIO_OPENCODE_RELAY_KEY}');
            return (route = '/chat/completions') => fetch(config.providers.studio.settings.baseURL + route, {
                method: 'POST',
                headers: { Authorization: `Bearer ${env.STUDIO_OPENCODE_RELAY_KEY}`, 'Content-Type': 'application/json' },
                body: '{"stream":true}',
            });
        };
        const firstRequest = connect(first);
        const secondRequest = connect(second);
        expect((await firstRequest()).status).toBe(401);
        first.setToken('member-one');
        second.setToken('member-two');
        expect((await firstRequest('/unrelated')).status).toBe(404);
        expect(await (await firstRequest()).text()).toBe('data: hello\n\ndata: [DONE]\n\n');
        first.setToken('renewed-member-one');
        await (await secondRequest()).text();
        await (await firstRequest()).text();
        second.dispose();
        expect((await secondRequest()).status).toBe(401);
        expect(received).toEqual(['member-one', 'member-two', 'renewed-member-one'].map(token => ({
            url: '/studio-llm/v1/workspaces/work/providers/token-factory/chat/completions',
            bearer: `Bearer ${token}`,
        })));
    } finally {
        relay.onStop();
        gateway.close();
    }
});

it('guards the agent by default, and not while the boundary is stored or pinned as off', async () => {
    const fresh: NodeJS.ProcessEnv = {};
    new OpenCodeConnection(new OpenCodeRelay({}), { STUDIO_DATA_DIR: require('fs').mkdtempSync(require('path').join(require('os').tmpdir(), 'fresh-')) }).process(fresh);
    expect(JSON.parse(fresh.OPENCODE_CONFIG_CONTENT!).share).toBe('disabled');
});

it('adds the boundary rules to the agent only while the boundary is stored as on', async () => {
    const dir = require('fs').mkdtempSync(require('path').join(require('os').tmpdir(), 'boundary-'));
    const hostEnv = { STUDIO_DATA_DIR: dir };
    const relay = new OpenCodeRelay({});
    // A deployment can pin the boundary whatever the member chose.
    const pinned: NodeJS.ProcessEnv = {};
    new OpenCodeConnection(relay, { ...hostEnv, STUDIO_GLASSHOUSE_BOUNDARY: 'off' }).process(pinned);
    expect(pinned.OPENCODE_CONFIG_CONTENT).toBeUndefined();
    await new OpenCodeConnection(relay, hostEnv).setEnabled(false);
    const before = new OpenCodeConnection(relay, hostEnv);
    const plain: NodeJS.ProcessEnv = {};
    before.process(plain);
    expect(plain.OPENCODE_CONFIG_CONTENT).toBeUndefined();

    // The running agent keeps what it started with; the next one gets the new choice.
    expect(await before.setEnabled(true)).toEqual({ applied: false });
    const after = new OpenCodeConnection(relay, hostEnv);
    const guarded: NodeJS.ProcessEnv = {};
    after.process(guarded);
    const config = JSON.parse(guarded.OPENCODE_CONFIG_CONTENT!);
    expect(config.share).toBe('disabled');
    expect(config.permissions).toContainEqual({ action: 'shell', resource: '*', effect: 'deny' });
    expect(config.permissions).toContainEqual({ action: 'webfetch', resource: '*', effect: 'deny' });
    const rules = config.permissions.map((rule: { action: string; resource: string }) => `${rule.action} ${rule.resource}`);
    expect(rules.indexOf('shell git diff*')).toBeGreaterThan(rules.indexOf('shell *'));
    expect(await after.setEnabled(false)).toEqual({ applied: true });
    expect(require('fs').readFileSync(require('path').join(dir, 'glasshouse-audit.jsonl'), 'utf8').trim().split('\n')).toHaveLength(3);
});

it('applies the boundary policy the session was launched with (STUDIO_IDE_BOUNDARY)', async () => {
    const fs = require('fs'), os = require('os'), path = require('path');
    const relay = new OpenCodeRelay({});
    const fresh = () => ({ STUDIO_DATA_DIR: fs.mkdtempSync(path.join(os.tmpdir(), 'policy-')) });
    const start = (hostEnv: NodeJS.ProcessEnv) => {
        const agent: NodeJS.ProcessEnv = {};
        new OpenCodeConnection(relay, hostEnv).process(agent);
        return agent;
    };

    // An installation without a boundary: nothing, whatever was stored or pinned.
    const none = { ...fresh(), STUDIO_IDE_BOUNDARY: 'off', STUDIO_GLASSHOUSE_BOUNDARY: 'on' };
    await new OpenCodeConnection(relay, none).setEnabled(true);
    expect(start(none).OPENCODE_CONFIG_CONTENT).toBeUndefined();
    expect(await new OpenCodeConnection(relay, none).policy()).toEqual({ kind: 'none' });

    // A Go product's own commands, and nothing of the built-in npm/cargo list.
    const go = { ...fresh(), STUDIO_IDE_BOUNDARY: JSON.stringify({ shellAllow: ['go test*', 'git status*'], protectedPaths: ['go.mod'] }) };
    const config = JSON.parse(start(go).OPENCODE_CONFIG_CONTENT!);
    const rules = config.permissions.map((rule: { effect: string; action: string; resource: string }) => `${rule.effect} ${rule.action} ${rule.resource}`);
    expect(rules).toEqual(expect.arrayContaining(['deny shell *', 'allow shell go test*', 'deny edit go.mod']));
    expect(rules.some((rule: string) => rule.includes('npm') || rule.includes('cargo'))).toBe(false);

    // Off by default: the member turns it on. Locked: the member cannot turn it off.
    const optional = { ...fresh(), STUDIO_IDE_BOUNDARY: '{"enabled":false}' };
    expect(start(optional).OPENCODE_CONFIG_CONTENT).toBeUndefined();
    await new OpenCodeConnection(relay, optional).setEnabled(true);
    expect(start(optional).OPENCODE_CONFIG_CONTENT).toBeDefined();
    const locked = { ...fresh(), STUDIO_IDE_BOUNDARY: '{"locked":true}' };
    await new OpenCodeConnection(relay, locked).setEnabled(false);
    expect(start(locked).OPENCODE_DISABLE_PROJECT_CONFIG).toBe('1');

    // An unreadable policy never opens the boundary: the built-in lists apply.
    const broken = { ...fresh(), STUDIO_IDE_BOUNDARY: '{oops' };
    const fallback = JSON.parse(start(broken).OPENCODE_CONFIG_CONTENT!);
    expect(fallback.permissions).toContainEqual({ action: 'shell', resource: 'npm test*', effect: 'allow' });
});

it('replaces workspace code in a request before it reaches the model, and records it', async () => {
    const fs = require('fs'), os = require('os'), path = require('path'), { execFileSync } = require('child_process');
    const repo = fs.mkdtempSync(path.join(os.tmpdir(), 'vendor-'));
    const code = ['export function total(items: number[]): number {', '    let sum = 0;', '    for (const item of items) {',
        '        sum += item * 1.2;', '    }', '    return Math.round(sum);', '}'].join('\n');
    fs.writeFileSync(path.join(repo, 'total.ts'), code);
    execFileSync('git', ['init', '-q'], { cwd: repo });
    execFileSync('git', ['add', '.'], { cwd: repo });
    const state = fs.mkdtempSync(path.join(os.tmpdir(), 'state-'));
    let seen = '';
    const gateway = http.createServer((req, res) => {
        req.on('data', chunk => { seen += chunk; });
        req.on('end', () => res.writeHead(200, { 'Content-Type': 'application/json' }).end('{}'));
    });
    await new Promise<void>(resolve => gateway.listen(0, '127.0.0.1', resolve));
    const env = {
        STUDIO_LLM_AUTH: 'bearer',
        OPENAI_BASE_URL: `http://127.0.0.1:${(gateway.address() as { port: number }).port}/v1/workspaces/w/providers/openai`,
        STUDIO_WORKSPACE_ROOT: repo,
        THEIA_CONFIG_DIR: state,
    };
    const relay = new OpenCodeRelay(env);
    await relay.initialize();
    try {
        const connection = new OpenCodeConnection(relay, env);
        await connection.setEnabled(true, 'replace');
        await connection.setToken('member-token');
        const agent: NodeJS.ProcessEnv = {};
        connection.process(agent);
        expect(agent.OPENCODE_DISABLE_PROJECT_CONFIG).toBe('1');
        const config = JSON.parse(agent.OPENCODE_CONFIG_CONTENT!);
        expect(config.plugins[0].options.workspace).toBe(repo);
        const send = () => fetch(`${config.providers.studio.settings.baseURL}/chat/completions`, {
            method: 'POST',
            headers: { Authorization: `Bearer ${agent.STUDIO_OPENCODE_RELAY_KEY}`, 'Content-Type': 'application/json' },
            body: JSON.stringify({ messages: [{ role: 'tool', content: code }] }),
        }).then(answer => answer.text());
        await send();
        expect(JSON.parse(seen).messages[0].content).toBe('[vendor code: total.ts#L1-7]');

        seen = '';
        await connection.setEnabled(true, 'log');
        await send();
        expect(JSON.parse(seen).messages[0].content).toBe(code);
        await new Promise(resolve => setTimeout(resolve, 50));
        const requests = fs.readFileSync(path.join(state, 'glasshouse-audit.jsonl'), 'utf8').trim().split('\n')
            .map((line: string) => JSON.parse(line)).filter((line: { kind: string }) => line.kind === 'model-request');
        expect(requests.map((line: { filter: string; vendorSpans: string[] }) => [line.filter, line.vendorSpans]))
            .toEqual([['replace', ['total.ts#L1-7']], ['log', ['total.ts#L1-7']]]);
    } finally {
        relay.onStop();
        await new Promise(resolve => gateway.close(resolve));
    }
});
