/**
 * @jest-environment node
 */
import { execFileSync } from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { AGENT_NOT_ALLOWED_IN_GLASSHOUSE, AgentNotAllowedError, AgentRuns, AgentStep, CodexClient, CodexClientOptions, CodexThreadOptions, stepOf } from './agent-runs';
import { VendorAnswerIndex, WITHHELD } from './glasshouse-answers';
import type { OpenCodeAsk, OpenCodeTurnRequest } from './opencode-ask';

/** A Codex that plays back `events` and records how it was made and asked. */
function fakeCodex(events: object[], seen: { options?: CodexClientOptions; thread?: CodexThreadOptions; resumed?: string; prompt?: string }) {
    return async (options: CodexClientOptions): Promise<CodexClient> => {
        seen.options = options;
        const thread = (id: string | null) => ({
            id,
            runStreamed: async (input: string) => {
                seen.prompt = input;
                return { events: (async function* () { for (const e of events) { yield e as never; } })() };
            }
        });
        return {
            startThread: o => { seen.thread = o; return thread('t-new'); },
            resumeThread: (id, o) => { seen.thread = o; seen.resumed = id; return thread(id); }
        };
    };
}

async function settle(runs: AgentRuns, runId: string, owner = 'alice') {
    for (let i = 0; i < 50; i++) {
        const snapshot = runs.get({ runId, owner });
        if (snapshot.status !== 'running') {
            return snapshot;
        }
        await new Promise(r => setTimeout(r, 5));
    }
    throw new Error('the run did not settle');
}

describe('AgentRuns (ADR-0082)', () => {
    it("runs the IDE's Codex with the caller's token and Studio's endpoint, read-only by default", async () => {
        const seen: Parameters<typeof fakeCodex>[1] = {};
        const runs = new AgentRuns(fakeCodex([
            { type: 'thread.started', thread_id: 't-1' },
            { type: 'item.completed', item: { type: 'command_execution', command: 'grep -rn Copyable docs', exit_code: 0 } },
            { type: 'item.completed', item: { type: 'agent_message', text: 'It is in template-mfe-demo/PRD.md, section 4.2.' } },
            { type: 'turn.completed', usage: {} }
        ], seen), { THEIA_CODEX_PATH: '/usr/local/bin/codex-studio', OPENAI_BASE_URL: 'http://gw/providers/openai' });

        const started = runs.ask({ prompt: ' find the copyable section ', token: 'jwt-1', owner: 'alice' });
        expect(started.status).toBe('running');
        const done = await settle(runs, started.runId);

        expect(done.status).toBe('done');
        expect(done.answer).toBe('It is in template-mfe-demo/PRD.md, section 4.2.');
        expect(done.threadId).toBe('t-1');
        expect(done.steps).toEqual([{ kind: 'command', summary: 'grep -rn Copyable docs' }]);
        expect(seen.prompt).toBe('find the copyable section');
        expect(seen.options).toEqual({
            codexPathOverride: '/usr/local/bin/codex-studio', apiKey: 'jwt-1', baseUrl: 'http://gw/providers/openai'
        });
        expect(seen.thread).toEqual({ sandboxMode: 'read-only', skipGitRepoCheck: true });
        expect(JSON.stringify(done)).not.toContain('jwt-1');
    });

    it('continues a conversation by its thread id, writing only when asked to', async () => {
        const seen: Parameters<typeof fakeCodex>[1] = {};
        const runs = new AgentRuns(fakeCodex([
            { type: 'item.completed', item: { type: 'file_change', changes: [{ path: 'PRD.md', kind: 'update' }] } },
            { type: 'item.completed', item: { type: 'agent_message', text: 'Removed.' } },
            { type: 'turn.completed', usage: {} }
        ], seen), {});
        const started = runs.ask({ prompt: 'remove it', token: 'jwt', owner: 'alice', threadId: 't-1', sandbox: 'workspace-write' });
        const done = await settle(runs, started.runId);
        expect(seen.resumed).toBe('t-1');
        expect(seen.thread).toEqual({ sandboxMode: 'workspace-write', skipGitRepoCheck: true });
        expect(done.steps).toEqual([{ kind: 'file_change', summary: 'update PRD.md' }]);
        expect(done.threadId).toBe('t-1');
    });

    it('says why a turn failed', async () => {
        const runs = new AgentRuns(fakeCodex([{ type: 'turn.failed', error: { message: '403 MODEL_NOT_ALLOWED' } }], {}), {});
        const started = runs.ask({ prompt: 'q', token: 'jwt', owner: 'alice' });
        const failed = await settle(runs, started.runId);
        expect(failed.status).toBe('failed');
        expect(failed.error).toBe('403 MODEL_NOT_ALLOWED');
    });

    it('refuses a question without a token, a caller or words', () => {
        const runs = new AgentRuns(fakeCodex([], {}), {});
        expect(() => runs.ask({ prompt: 'q', token: ' ', owner: 'alice' })).toThrow(/caller's own credential/);
        expect(() => runs.ask({ prompt: 'q', token: 'jwt', owner: '' })).toThrow(/belongs to the person/);
        expect(() => runs.ask({ prompt: '  ', token: 'jwt', owner: 'alice' })).toThrow(/empty/);
    });

    it("does not show one person's run to another", async () => {
        const runs = new AgentRuns(fakeCodex([{ type: 'turn.completed', usage: {} }], {}), {});
        const started = runs.ask({ prompt: 'q', token: 'jwt', owner: 'alice' });
        expect(() => runs.get({ runId: started.runId, owner: 'bob' })).toThrow(/no agent run/);
        expect(() => runs.get({ runId: 'nope', owner: 'alice' })).toThrow(/no agent run/);
    });

    it('keeps the agent to two turns at once in a session', () => {
        const never = async (): Promise<CodexClient> => new Promise(() => undefined);
        const runs = new AgentRuns(never, {});
        runs.ask({ prompt: 'a', token: 'jwt', owner: 'alice' });
        runs.ask({ prompt: 'b', token: 'jwt', owner: 'bob' });
        expect(() => runs.ask({ prompt: 'c', token: 'jwt', owner: 'alice' })).toThrow(/already answering 2/);
    });
});

describe('stepOf', () => {
    it("leaves the agent's own words and reasoning out of the steps", () => {
        expect(stepOf({ type: 'agent_message', text: 'hi' })).toBeUndefined();
        expect(stepOf({ type: 'reasoning', text: 'thinking' })).toBeUndefined();
        expect(stepOf({ type: 'command_execution', command: 'false', exit_code: 1 })).toEqual({ kind: 'command', summary: 'false (exit 1)' });
    });

    describe('only OpenCode in Glasshouse (ADR-0094 amendment, 2026-12-23)', () => {
        const ask = { prompt: 'where is the copyable section?', token: 'jwt-1', owner: 'alice' };
        const neverCodex = async (): Promise<CodexClient> => { throw new Error('Codex must not start'); };

        it('refuses the run in the Glasshouse image where OpenCode cannot run, with the stable code and no Codex started', () => {
            const runs = new AgentRuns(neverCodex, { STUDIO_SESSION_AGENTS: 'opencode' });
            expect(() => runs.ask(ask)).toThrow(AgentNotAllowedError);
            try {
                runs.ask(ask);
            } catch (error) {
                expect((error as AgentNotAllowedError).code).toBe(AGENT_NOT_ALLOWED_IN_GLASSHOUSE);
                expect((error as Error).message).toContain(AGENT_NOT_ALLOWED_IN_GLASSHOUSE);
            }
        });

        it('refuses it, not read-only, where the launch locked the boundary on', () => {
            const policy = JSON.stringify({ enabled: true, locked: true });
            const runs = new AgentRuns(neverCodex, { STUDIO_IDE_BOUNDARY: policy });
            expect(() => runs.ask({ ...ask, sandbox: 'read-only' })).toThrow(AgentNotAllowedError);
        });

        it('keeps the run where the launch says there is no boundary', async () => {
            const seen: Parameters<typeof fakeCodex>[1] = {};
            const runs = new AgentRuns(fakeCodex([
                { type: 'item.completed', item: { type: 'agent_message', text: 'In PRD.md.' } },
                { type: 'turn.completed', usage: {} }
            ], seen), { STUDIO_IDE_BOUNDARY: 'off' });
            const done = await settle(runs, runs.ask(ask).runId);
            expect(done.status).toBe('done');
        });
    });

    describe('through OpenCode in Glasshouse (#1319)', () => {
        const ask = { prompt: 'how is the tax computed?', token: 'jwt-1', owner: 'alice' };
        const neverCodex = async (): Promise<CodexClient> => { throw new Error('Codex must not start'); };
        const vendorLine = 'export function priceWithTax(amount: number, rate: number): number {';
        const companyLine = 'export function loyaltyDiscount(total: number, years: number): number {';

        /** An OpenCode that answers `answer` after a read and records the turn it was asked. */
        function fakeOpenCode(answer: string, seen: { request?: OpenCodeTurnRequest } = {}, root = '/workspace'): OpenCodeAsk {
            return {
                available: () => true,
                workspace: () => root,
                turn: async (request: OpenCodeTurnRequest, onStep: (step: AgentStep) => void, onThread: (id: string) => void) => {
                    seen.request = request;
                    onThread('ses_1');
                    onStep({ kind: 'search', summary: 'read' });
                    return { answer, threadId: 'ses_1' };
                }
            } as unknown as OpenCodeAsk;
        }
        const vendorIndex = () => {
            const index = new VendorAnswerIndex();
            index.add('src/tax.ts', `${vendorLine}\n    return amount * (1 + rate);\n}`);
            return index;
        };

        it("runs the turn on OpenCode with the caller's token, and no vendor line reaches the caller", async () => {
            const seen: { request?: OpenCodeTurnRequest } = {};
            const runs = new AgentRuns(neverCodex, { STUDIO_SESSION_AGENTS: 'opencode', THEIA_CONFIG_DIR: fs.mkdtempSync(path.join(os.tmpdir(), 'gh-state-')) }, undefined,
                fakeOpenCode(`It multiplies by one plus the rate:\n\n${vendorLine}\n\nSee also \`${vendorLine}\`.`, seen), vendorIndex);
            const started = runs.ask(ask);
            expect(started.agent).toBe('opencode');
            const done = await settle(runs, started.runId);
            expect(done.status).toBe('done');
            expect(seen.request?.token).toBe('jwt-1');
            expect(done.answer).toContain('It multiplies by one plus the rate');
            expect(done.answer).not.toContain('priceWithTax');
            expect(done.answer).toContain(WITHHELD);
            expect(done.filtered).toEqual({ withheld: 2, secrets: 0, files: 1 });
            expect(done.threadId).toBe('ses_1');
            expect(done.steps).toEqual([{ kind: 'search', summary: 'read' }]);
        });

        it("passes the company's code written after the vendor's import, and withholds it all without the revision", async () => {
            const root = fs.mkdtempSync(path.join(os.tmpdir(), 'gh-ask-'));
            const git = (...args: string[]) => execFileSync('git', args, { cwd: root }).toString().trim();
            try {
                git('init', '-q');
                git('config', 'user.email', 'test@example.invalid');
                git('config', 'user.name', 'test');
                git('config', 'core.autocrlf', 'false');
                fs.writeFileSync(path.join(root, 'tax.ts'), `${vendorLine}\n    return amount * (1 + rate);\n}\n`);
                git('add', '.');
                git('commit', '-qm', 'vendor import');
                const imported = git('rev-parse', 'HEAD');
                fs.writeFileSync(path.join(root, 'loyalty.ts'), `${companyLine}\n    return total * years / 100;\n}\n`);
                git('add', '.');
                git('commit', '-qm', 'company code');
                const answer = `Vendor:\n${vendorLine}\nCompany:\n${companyLine}`;

                const known = new AgentRuns(neverCodex, { STUDIO_SESSION_AGENTS: 'opencode', STUDIO_VENDOR_REVISION: imported, THEIA_CONFIG_DIR: root },
                    undefined, fakeOpenCode(answer, {}, root));
                const withRevision = await settle(known, known.ask(ask).runId);
                expect(withRevision.answer).toContain(companyLine);
                expect(withRevision.answer).not.toContain(vendorLine);

                const unknown = new AgentRuns(neverCodex, { STUDIO_SESSION_AGENTS: 'opencode', THEIA_CONFIG_DIR: root },
                    undefined, fakeOpenCode(answer, {}, root));
                const withoutRevision = await settle(unknown, unknown.ask(ask).runId);
                expect(withoutRevision.answer).not.toContain(companyLine);
                expect(withoutRevision.answer).not.toContain(vendorLine);
                expect(withoutRevision.filtered?.withheld).toBe(2);
            } finally {
                fs.rmSync(root, { recursive: true, force: true });
            }
        });

        it('gives no answer when the vendor code could not all be read, and reads again when the sources change (#1333)', async () => {
            const env = { STUDIO_SESSION_AGENTS: 'opencode', THEIA_CONFIG_DIR: fs.mkdtempSync(path.join(os.tmpdir(), 'gh-state-')) };
            let sources = 'shop@none';
            let built = 0;
            const answers = () => {
                built++;
                const index = vendorIndex();
                if (sources === 'shop@none') {
                    (index as unknown as { problem(why: string): void }).problem('the source shop could not be read (still being cloned?)');
                }
                return index;
            };
            const runs = new AgentRuns(neverCodex, env, undefined, fakeOpenCode(`Here:\n${vendorLine}`), answers, () => sources);

            const refused = await settle(runs, runs.ask(ask).runId);
            expect(refused.status).toBe('failed');
            expect(refused.answer).toBeUndefined();
            expect(refused.error).toContain('the answer is not given');
            expect(refused.error).not.toContain('priceWithTax');

            sources = 'shop@abc123';
            const answered = await settle(runs, runs.ask(ask).runId);
            expect(answered.status).toBe('done');
            expect(answered.answer).not.toContain('priceWithTax');
            await settle(runs, runs.ask(ask).runId);
            expect(built).toBe(2);
        });

        it('keeps withholding a vendor line an earlier index knew, after the sources change', async () => {
            const env = { STUDIO_SESSION_AGENTS: 'opencode', THEIA_CONFIG_DIR: fs.mkdtempSync(path.join(os.tmpdir(), 'gh-state-')) };
            const editedLine = 'export function priceWithTaxRounded(amount: number, rate: number): number {';
            let sources = 'before the edit';
            const answers = () => {
                const index = new VendorAnswerIndex();
                index.add('src/tax.ts', sources === 'before the edit' ? vendorLine : editedLine);
                if (sources === 'mid-checkout') {
                    (index as unknown as { problem(why: string): void }).problem('a checkout is under way');
                }
                return index;
            };
            // The conversation goes on, and the agent repeats the line it saw before the edit.
            const runs = new AgentRuns(neverCodex, env, undefined, fakeOpenCode(`Again:\n${vendorLine}`), answers, () => sources);
            expect((await settle(runs, runs.ask(ask).runId)).filtered?.withheld).toBe(1);

            sources = 'mid-checkout';
            expect((await settle(runs, runs.ask(ask).runId)).status).toBe('failed');

            sources = 'after the edit';
            const after = await settle(runs, runs.ask(ask).runId);
            expect(after.status).toBe('done');
            expect(after.answer).not.toContain('priceWithTax');
            expect(after.filtered?.withheld).toBe(1);
        });

        it('withholds a vendor line the agent read before the source changed during its turn', async () => {
            const env = { STUDIO_SESSION_AGENTS: 'opencode', THEIA_CONFIG_DIR: fs.mkdtempSync(path.join(os.tmpdir(), 'gh-state-')) };
            const editedLine = 'export function priceWithTaxRounded(amount: number, rate: number): number {';
            // The first turn of the session: no index yet. The agent reads the vendor's line, then a pull changes the
            // file before the turn ends, so the line is no longer on disk when the answer is checked.
            let disk = vendorLine;
            let sources = 'before the pull';
            const answers = () => {
                const index = new VendorAnswerIndex();
                index.add('src/tax.ts', disk);
                return index;
            };
            const openCode = {
                available: () => true,
                workspace: () => '/workspace',
                turn: async (_request: OpenCodeTurnRequest, onStep: (step: AgentStep) => void) => {
                    onStep({ kind: 'search', summary: 'read' });
                    const read = disk;
                    disk = editedLine;
                    sources = 'after the pull';
                    return { answer: `It starts with:\n${read}`, threadId: 'ses_1' };
                }
            } as unknown as OpenCodeAsk;
            const runs = new AgentRuns(neverCodex, env, undefined, openCode, answers, () => sources);
            const done = await settle(runs, runs.ask(ask).runId);
            expect(done.status).toBe('done');
            expect(done.answer).not.toContain('priceWithTax');
            expect(done.filtered?.withheld).toBe(1);
        });

        it('refuses a session whose code cannot all be read before the model is asked', async () => {
            const env = { STUDIO_SESSION_AGENTS: 'opencode', THEIA_CONFIG_DIR: fs.mkdtempSync(path.join(os.tmpdir(), 'gh-state-')) };
            const answers = () => {
                const index = vendorIndex();
                (index as unknown as { problem(why: string): void }).problem('a checkout is under way');
                return index;
            };
            const seen: { request?: OpenCodeTurnRequest } = {};
            const runs = new AgentRuns(neverCodex, env, undefined, fakeOpenCode(vendorLine, seen), answers, () => 'shop@none');
            const refused = await settle(runs, runs.ask(ask).runId);
            expect(refused.status).toBe('failed');
            expect(refused.error).toContain('the answer is not given');
            expect(seen.request).toBeUndefined();
        });

        it('refuses Codex, and a turn that writes, even where OpenCode can run', () => {
            const runs = new AgentRuns(neverCodex, { STUDIO_SESSION_AGENTS: 'opencode' }, undefined, fakeOpenCode('x'), vendorIndex);
            expect(() => runs.ask({ ...ask, agent: 'codex' })).toThrow(AgentNotAllowedError);
            expect(() => runs.ask({ ...ask, sandbox: 'workspace-write' })).toThrow(AgentNotAllowedError);
        });

        it('leaves the answer unfiltered outside Glasshouse, where OpenCode may be asked for by name', async () => {
            const runs = new AgentRuns(neverCodex, { STUDIO_IDE_BOUNDARY: 'off' }, undefined, fakeOpenCode(vendorLine), vendorIndex);
            const done = await settle(runs, runs.ask({ ...ask, agent: 'opencode' }).runId);
            expect(done.answer).toBe(vendorLine);
            expect(done.filtered).toBeUndefined();
        });
    });
});
