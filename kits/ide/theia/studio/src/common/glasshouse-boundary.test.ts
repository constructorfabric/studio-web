// The boundary policy is data the session is launched with (#1146): what the
// IDE reads from STUDIO_IDE_BOUNDARY, and what it applies for each answer.

import {
    GLASSHOUSE_FALLBACK_POLICY, boundaryOpenCodeConfig, boundaryShowsFile, describeTextFiles, effectiveBoundaryPolicy, parseBoundaryPolicy,
} from './glasshouse-boundary';

describe('the boundary policy the session is launched with', () => {

    it('reads a policy, and a field it leaves out is the strict choice', () => {
        const reading = parseBoundaryPolicy(JSON.stringify({ shellAllow: ['go test*', 'dotnet test*', 7], textFiles: ['.md', 'adoc', 'bad/kind'] }));
        expect(reading).toEqual({
            kind: 'policy',
            policy: {
                enabled: true, locked: false, shellAllow: ['go test*', 'dotnet test*'], protectedPaths: [], textFiles: ['md', 'adoc'], terminal: false,
                commandMode: 'restore',
            },
        });
        const locked = parseBoundaryPolicy('{"enabled":false,"locked":true,"terminal":true}');
        expect(locked.kind === 'policy' && [locked.policy.enabled, locked.policy.locked, locked.policy.terminal]).toEqual([false, true, true]);
    });

    it('reads what guards the protected paths around a command, and anything it does not know is restore', () => {
        const mode = (raw: string) => {
            const reading = parseBoundaryPolicy(raw);
            return reading.kind === 'policy' ? reading.policy.commandMode : undefined;
        };
        expect(mode('{"commandMode":"lock"}')).toBe('lock');
        expect(mode('{"commandMode":"restore"}')).toBe('restore');
        expect(mode('{"commandMode":"off"}')).toBe('off');
        expect(mode('{"commandMode":"LOCK"}')).toBe('restore');
        expect(mode('{"commandMode":true}')).toBe('restore');
        expect(mode('{}')).toBe('restore');
        expect(GLASSHOUSE_FALLBACK_POLICY.commandMode).toBe('restore');
    });

    it('tells no boundary, no variable at all and an unreadable one apart', () => {
        expect(parseBoundaryPolicy('off')).toEqual({ kind: 'none' });
        expect(parseBoundaryPolicy(undefined)).toEqual({ kind: 'absent' });
        expect(parseBoundaryPolicy('  ')).toEqual({ kind: 'absent' });
        expect(parseBoundaryPolicy('{not json').kind).toBe('invalid');
        expect(parseBoundaryPolicy('["git status*"]').kind).toBe('invalid');
    });

    it('applies the built-in Glasshouse lists only to an old launch in the Glasshouse layout, or an unreadable policy', () => {
        expect(effectiveBoundaryPolicy({ kind: 'absent' }, true)).toBe(GLASSHOUSE_FALLBACK_POLICY);
        expect(effectiveBoundaryPolicy({ kind: 'absent' }, false)).toBeUndefined();
        expect(effectiveBoundaryPolicy({ kind: 'none' }, true)).toBeUndefined();
        expect(effectiveBoundaryPolicy({ kind: 'invalid', error: 'x' }, false)).toBe(GLASSHOUSE_FALLBACK_POLICY);
        const given = parseBoundaryPolicy('{"shellAllow":["go test*"]}');
        expect(given.kind === 'policy' && effectiveBoundaryPolicy(given, true)).toBe(given.kind === 'policy' && given.policy);
    });

    it('gives the agent the commands and protected paths of the policy, not built-in ones', () => {
        const reading = parseBoundaryPolicy('{"shellAllow":["go test*"],"protectedPaths":["go.mod"],"commandMode":"lock"}');
        const config = boundaryOpenCodeConfig(reading.kind === 'policy' ? reading.policy : GLASSHOUSE_FALLBACK_POLICY,
            { guard: '/guard', workspace: '/w', audit: '/a' }) as {
            permissions: Array<{ action: string; resource: string; effect: string }>;
            plugins: Array<{ options: { shellAllow: string[]; protectedPaths: string[]; commandMode: string } }>;
        };
        const rules = config.permissions.map(rule => `${rule.effect} ${rule.action} ${rule.resource}`);
        expect(rules).toContain('allow shell go test*');
        expect(rules).toContain('deny edit go.mod');
        expect(rules.some(rule => rule.includes('npm'))).toBe(false);
        expect(config.plugins[0].options).toMatchObject({ shellAllow: ['go test*'], protectedPaths: ['go.mod'], commandMode: 'lock' });
    });
});

describe('the built-in protected paths', () => {

    // The guard's own matching (kits/ide/theia/studio/opencode/glasshouse-guard/index.js): "*" stands for anything, "/" included.
    const matches = (name: string) => GLASSHOUSE_FALLBACK_POLICY.protectedPaths.some(pattern =>
        new RegExp('^' + pattern.split('*').map(part => part.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*') + '$').test(name));

    it("cover the IDE's workspace settings and the agents' instruction files", () => {
        for (const name of ['.theia/settings.json', 'web/.theia/settings.json', '.vscode/settings.json', 'AGENTS.md', 'sub/CLAUDE.md', '.cf-studio/config/AGENTS.md',
            'AGENTS.override.md', 'sub/CLAUDE.local.md', '.prompts/project-info.prompttemplate', 'project.theia-workspace', 'web/app.code-workspace']) {
            expect([name, matches(name)]).toEqual([name, true]);
        }
    });

    it('leave ordinary source files to the agent', () => {
        for (const name of ['src/main.ts', 'docs/agents.md', 'README.md', 'theia/settings.ts']) {
            expect([name, matches(name)]).toEqual([name, false]);
        }
    });

    it("reach the agent as edit rules and as the guard's list", () => {
        const config = boundaryOpenCodeConfig(GLASSHOUSE_FALLBACK_POLICY, { guard: '/guard', workspace: '/w', audit: '/a' }) as {
            permissions: Array<{ action: string; resource: string; effect: string }>;
            plugins: Array<{ options: { protectedPaths: string[] } }>;
        };
        const rules = config.permissions.map(rule => `${rule.effect} ${rule.action} ${rule.resource}`);
        for (const path of ['.theia/*', '*/.vscode/*', 'AGENTS.md', '*/CLAUDE.md', '.cf-studio/*', 'AGENTS.override.md',
            '*/CLAUDE.local.md', '.prompts/*', '*.theia-workspace', '*.code-workspace']) {
            expect(rules).toContain(`deny edit ${path}`);
        }
        expect(config.plugins[0].options.protectedPaths).toEqual(GLASSHOUSE_FALLBACK_POLICY.protectedPaths);
    });
});

describe('"text files only"', () => {

    it('shows only the listed file kinds', () => {
        const shows = (name: string) => boundaryShowsFile(name);
        expect(['notes.txt', 'README.md', 'data.CSV'].every(shows)).toBe(true);
        expect(['index.ts', 'package.json', 'LICENSE', 'a.md.ts', '.env'].some(shows)).toBe(false);
        expect(boundaryShowsFile('guide.adoc', ['adoc'])).toBe(true);
        expect(boundaryShowsFile('README.md', [])).toBe(false);
    });

    it('names the kinds in messages', () => {
        expect(describeTextFiles(['txt', 'md', 'csv'])).toBe('.txt, .md and .csv');
        expect(describeTextFiles(['md'])).toBe('.md');
        expect(describeTextFiles([])).toBe('no files');
    });
});
