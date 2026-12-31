// The boundary policy is data the session is launched with (#1146): what the
// IDE reads from STUDIO_IDE_BOUNDARY, and what it applies for each answer.

import * as fs from 'fs';
import * as path from 'path';
import {
    GLASSHOUSE_FALLBACK_POLICY, boundaryOpenCodeConfig, boundaryShowsFile, describeTextFiles, effectiveBoundaryPolicy, parseBoundaryPolicy,
    shellGlob,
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
            'AGENTS.override.md', 'sub/CLAUDE.local.md', '.prompts/project-info.prompttemplate', 'project.theia-workspace', 'web/app.code-workspace',
            '.npmrc', 'web/.npmrc', '.yarnrc.yml', 'web/.yarnrc', '.pnpmfile.cjs', 'web/.pnpmfile.mjs']) {
            expect([name, matches(name)]).toEqual([name, true]);
        }
    });

    it('leave ordinary source files to the agent', () => {
        for (const name of ['src/main.ts', 'docs/agents.md', 'README.md', 'theia/settings.ts', 'docs/npmrc.md', 'src/yarn.ts']) {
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

describe('the shell commands the Glasshouse edition allows', () => {

    const repository = path.resolve(__dirname, '../../../../../..');
    const read = (name: string) => fs.readFileSync(path.join(repository, name), 'utf8');
    // The guard's own matching for commands (glasshouse-guard/lists.js `shellPattern`, an ES module this test
    // cannot load): "*" stands for anything but a line break, `{arg}` for one word that is no option and no
    // npm/pnpm subcommand, `{word}` for more of that word, `{args}` for further words, none a subcommand.
    const escape = (text: string) => text.replace(/[.+?^${}()|[\]\\]/g, '\\$&');
    const subcommand = '(?:exec|dlx|x|add|install|i|ci|remove|rm|uninstall|un|update|up|upgrade|link|ln|unlink|publish|run|'
        + 'run-script|create|init|patch|patch-commit|rebuild|env|config|set-script|pkg)(?![^\\s])';
    const pieces: Record<string, string> = {
        '{arg}': `(?!-)(?!${subcommand})[^\\s"'\`]+`,
        '{word}': '[^\\s]*',
        '{args}': `(?:\\s+(?!${subcommand})[^\\s]+)*`,
    };
    const allows = (list: readonly string[], command: string) => list.some(pattern => new RegExp('^' + pattern
        .split(/(\{arg\}|\{word\}|\{args\}|\*+)/)
        .map(part => pieces[part] ?? (part.startsWith('*') ? '.*' : escape(part)))
        .join('') + '$').test(command));

    /** `shellAllow` of the edition's Helm values: the `- ` entries under it, up to the next key. */
    function helmList(): string[] {
        const lines = read('deploy/helm/editions/glasshouse.yaml').split('\n');
        const start = lines.findIndex(line => line.trim() === 'shellAllow:');
        const list: string[] = [];
        for (const line of lines.slice(start + 1)) {
            const trimmed = line.trim();
            if (trimmed.startsWith('#') || trimmed === '') continue;
            if (!trimmed.startsWith('- ')) break;
            list.push(trimmed.slice(2).replace(/^"(.*)"$/, '$1'));
        }
        return list;
    }

    /** `shellAllow` of a compose file's STUDIO_IDE_BOUNDARY. */
    const composeList = (name: string): string[] => JSON.parse(/"shellAllow": (\[[^\]]*\])/.exec(read(name))![1]);

    it('are the same in the Helm values, both compose files and the fallback', () => {
        const helm = helmList();
        expect(helm.length).toBeGreaterThan(10);
        expect(composeList('docker-compose.glasshouse.yml')).toEqual(helm);
        expect(composeList('docker-compose.glasshouse-local.yml')).toEqual(helm);
        expect([...GLASSHOUSE_FALLBACK_POLICY.shellAllow]).toEqual(helm);
    });

    it('install from the lockfile or the store, and add, fetch or run nothing else', () => {
        const helm = helmList();
        for (const command of ['pnpm install --frozen-lockfile', 'pnpm install --frozen-lockfile --offline', 'pnpm install --offline',
            'pnpm install --offline --frozen-lockfile', 'pnpm test', 'pnpm run test:unit',
            'pnpm --filter @app/web test', 'pnpm --filter @app/web test -- --run', 'pnpm --filter ./packages/ui run test:unit']) {
            expect([command, allows(helm, command)]).toEqual([command, true]);
        }
        for (const command of ['pnpm install', 'pnpm i', 'pnpm install left-pad', 'pnpm add left-pad', 'pnpm dlx cowsay', 'pnpm exec node x.js',
            'npm install', 'npx left-pad', 'pnpm --filter @app/web install left-pad', 'pnpm --filter @app/web add left-pad',
            'pnpm --filter @app/web build']) {
            expect([command, allows(helm, command)]).toEqual([command, false]);
        }
    });

    it("take one package in --filter and --prefix, and no subcommand that runs something else", () => {
        const helm = helmList();
        for (const command of ['pnpm --filter @scope/app test:unit', 'pnpm --filter app run test', 'pnpm --filter app test -- -t parser',
            'npm --prefix web run build', 'npm --prefix web run test -- --watch=false']) {
            expect([command, allows(helm, command)]).toEqual([command, true]);
        }
        for (const command of ['pnpm --filter x exec sh test', 'pnpm --filter x dlx evil test', 'pnpm --filter "a b" test',
            'pnpm --filter x test exec sh', 'pnpm --filter -r test', 'npm --prefix x exec y', 'npm --prefix x run exec',
            'npm --prefix x install y run z']) {
            expect([command, allows(helm, command)]).toEqual([command, false]);
        }
    });

    it("reach OpenCode's own rules as plain globs", () => {
        expect(shellGlob('pnpm --filter {arg} run test{word}{args}')).toBe('pnpm --filter * run test**');
        const config = boundaryOpenCodeConfig(GLASSHOUSE_FALLBACK_POLICY) as { permissions: Array<{ resource: string }> };
        expect(config.permissions.some(rule => /\{(arg|word|args)\}/.test(rule.resource))).toBe(false);
    });
});
