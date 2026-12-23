// The guard's own refusals, through the permission hook OpenCode calls: the
// protected paths of the policy are closed to the agent's edits, and an
// ordinary source file is not.
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';
import guard from './index.js';

const workspace = mkdtempSync(join(tmpdir(), 'glasshouse-guard-'));
after(() => rmSync(workspace, { recursive: true, force: true }));

/** Loads the guard with a policy and returns OpenCode's permission check. */
async function evaluateWith(protectedPaths) {
    const hooks = {};
    const register = area => ({ hook: async (name, fn) => { hooks[`${area}.${name}`] = fn; } });
    await guard.setup({
        options: { workspace, shellAllow: ['npm test'], protectedPaths },
        permission: register('permission'), tool: register('tool'), session: register('session'), shell: register('shell'),
    });
    return (action, path) => {
        const event = { action, resources: [path] };
        hooks['permission.evaluate'](event);
        return event.effect ?? 'allow';
    };
}

const POLICY = ['.theia/*', '*/.theia/*', '.vscode/*', '*/.vscode/*', 'AGENTS.md', '*/AGENTS.md', 'CLAUDE.md', '*/CLAUDE.md',
    '.cf-studio/*', '*/.cf-studio/*', 'AGENTS.override.md', '*/AGENTS.override.md', '.prompts/*', '*.code-workspace'];

test("the agent's edits to the IDE's settings and the agents' instruction files are refused", async () => {
    const evaluate = await evaluateWith(POLICY);
    for (const path of ['.theia/settings.json', '.vscode/settings.json', 'AGENTS.md', 'sub/CLAUDE.md', '.cf-studio/config/AGENTS.md',
        'AGENTS.override.md', '.prompts/project-info.prompttemplate', 'web/app.code-workspace', join(workspace, 'AGENTS.md')]) {
        assert.deepEqual([path, evaluate('edit', path)], [path, 'deny']);
    }
});

test('the agent can still edit and read ordinary files, and read the protected ones', async () => {
    const evaluate = await evaluateWith(POLICY);
    for (const path of ['src/main.ts', 'docs/agents.md', 'README.md']) {
        assert.deepEqual([path, evaluate('edit', path)], [path, 'allow']);
    }
    assert.equal(evaluate('read', 'AGENTS.md'), 'allow');
    assert.equal(evaluate('read', '.vscode/settings.json'), 'allow');
});

test('without the paths in the policy, the guard does not refuse them', async () => {
    const evaluate = await evaluateWith([]);
    assert.equal(evaluate('edit', 'AGENTS.md'), 'allow');
});
