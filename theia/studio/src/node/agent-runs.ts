// The session's AI coding agent, run for a caller outside the IDE (ADR-0082).
//
// `agentAsk` starts a turn of the same Codex agent the IDE's chat panel uses --
// the same binary (THEIA_CODEX_PATH), the same model endpoint (OPENAI_BASE_URL,
// Studio's provider proxy) and the same credential rule (ADR-0030): the
// caller's own Studio token is the model credential, never this shared
// process's. `agentRun` reads where the turn stands. Runs live in memory only:
// a restarted session has none, and a caller that lost one asks again.
//
// The token is used for the turn and dropped; it is never logged and never in
// a snapshot.
//
// Not in Glasshouse (ADR-0094 amendment, 2026-12-23): only OpenCode runs
// there, so a run is refused with AGENT_NOT_ALLOWED_IN_GLASSHOUSE, not started
// read-only, until it goes through the OpenCode host under the boundary.

import { randomUUID } from 'crypto';
import { readBoundary, readBoundaryPolicy } from './glasshouse-boundary';

/** The stable code of the refusal where only OpenCode runs. */
export const AGENT_NOT_ALLOWED_IN_GLASSHOUSE = 'AGENT_NOT_ALLOWED_IN_GLASSHOUSE';

/**
 * Whether this session runs OpenCode alone: the Glasshouse image says so
 * (STUDIO_SESSION_AGENTS=opencode), or the launch gave a boundary policy and
 * the boundary is on. A session with no policy from the launch keeps
 * ADR-0082's behaviour.
 */
export function opencodeOnly(env: NodeJS.ProcessEnv = process.env): boolean {
    if (env.STUDIO_SESSION_AGENTS?.trim() === 'opencode') {
        return true;
    }
    return readBoundaryPolicy(env).kind === 'policy' && readBoundary(env);
}

export class AgentNotAllowedError extends Error {
    readonly code = AGENT_NOT_ALLOWED_IN_GLASSHOUSE;
    constructor() {
        super(`${AGENT_NOT_ALLOWED_IN_GLASSHOUSE}: only OpenCode runs in this session; the Codex agent run is refused`);
    }
}

export type AgentRunStatus = 'running' | 'done' | 'failed';

/** What the agent may do to the working tree: read it, or also change it. */
export type AgentSandbox = 'read-only' | 'workspace-write';

export interface AgentAskRequest {
    /** The question or task, as the caller wrote it. */
    readonly prompt: string;
    /** The caller's short-lived Studio token: the model credential for this turn. */
    readonly token: string;
    /** Who asked (the backend's subject id): only they read the run back. */
    readonly owner: string;
    /** Continue an earlier conversation instead of starting one. */
    readonly threadId?: string;
    readonly sandbox?: AgentSandbox;
}

export interface AgentRunRequest {
    readonly runId: string;
    readonly owner: string;
}

/** One thing the agent did on the way, said briefly. */
export interface AgentStep {
    readonly kind: 'command' | 'file_change' | 'tool' | 'search' | 'note';
    readonly summary: string;
}

export interface AgentRunSnapshot {
    readonly runId: string;
    readonly status: AgentRunStatus;
    /** The conversation, to continue with a later `agentAsk`. Known once the turn starts. */
    readonly threadId?: string;
    /** The agent's last message; set when `status` is `done`. */
    readonly answer?: string;
    /** Why it failed; set when `status` is `failed`. */
    readonly error?: string;
    readonly steps: readonly AgentStep[];
    readonly startedAt: string;
    readonly finishedAt?: string;
}

/* The slice of `@openai/codex-sdk` used here (0.49, as `@theia/ai-codex` loads it). */

interface CodexItem {
    readonly type: string;
    readonly text?: string;
    readonly command?: string;
    readonly exit_code?: number;
    readonly changes?: ReadonlyArray<{ readonly path: string; readonly kind: string }>;
    readonly server?: string;
    readonly tool?: string;
    readonly query?: string;
    readonly message?: string;
}

interface CodexEvent {
    readonly type: string;
    readonly thread_id?: string;
    readonly item?: CodexItem;
    readonly error?: { readonly message: string };
    readonly message?: string;
}

export interface CodexThread {
    readonly id: string | null;
    runStreamed(input: string): Promise<{ events: AsyncIterable<CodexEvent> }>;
}

export interface CodexClient {
    startThread(options?: CodexThreadOptions): CodexThread;
    resumeThread(id: string, options?: CodexThreadOptions): CodexThread;
}

export interface CodexThreadOptions {
    readonly sandboxMode?: AgentSandbox;
    readonly skipGitRepoCheck?: boolean;
}

export interface CodexClientOptions {
    readonly apiKey?: string;
    readonly baseUrl?: string;
    readonly codexPathOverride?: string;
}

export type CodexFactory = (options: CodexClientOptions) => Promise<CodexClient>;

/** The SDK is ESM; loaded the way `@theia/ai-codex` loads it. */
export const loadCodex: CodexFactory = async options => {
    const dynamicImport = new Function('specifier', 'return import(specifier)') as
        (specifier: string) => Promise<{ Codex: new (o: CodexClientOptions) => CodexClient }>;
    const { Codex } = await dynamicImport('@openai/codex-sdk');
    return new Codex(options);
};

/** How many turns may run at once in one session. */
const MAX_RUNNING = 2;
/** How many runs are kept to be read back; the oldest finished go first. */
const MAX_KEPT = 50;
/** A turn longer than this is given up on. */
const MAX_TURN_MS = 15 * 60 * 1000;
/** A step's summary is cut to this many characters. */
const MAX_SUMMARY = 200;

interface RunRecord {
    owner: string;
    snapshot: AgentRunSnapshot;
}

export class AgentRuns {
    private readonly runs = new Map<string, RunRecord>();

    constructor(
        private readonly codex: CodexFactory = loadCodex,
        private readonly env: NodeJS.ProcessEnv = process.env,
        private readonly now: () => Date = () => new Date()
    ) { }

    /** Start a turn and answer at once with its first snapshot. */
    ask(request: AgentAskRequest): AgentRunSnapshot {
        if (opencodeOnly(this.env)) {
            throw new AgentNotAllowedError();
        }
        const prompt = request.prompt.trim();
        if (!prompt) {
            throw new Error('the question is empty');
        }
        if (!request.token.trim()) {
            throw new Error("no caller token: the agent runs with the caller's own credential");
        }
        if (!request.owner.trim()) {
            throw new Error('no caller: a run belongs to the person who asked');
        }
        const running = [...this.runs.values()].filter(r => r.snapshot.status === 'running').length;
        if (running >= MAX_RUNNING) {
            throw new Error(`the agent is already answering ${running} questions in this session; ask again when one ends`);
        }
        const runId = randomUUID();
        const record: RunRecord = {
            owner: request.owner,
            snapshot: { runId, status: 'running', threadId: request.threadId, steps: [], startedAt: this.now().toISOString() }
        };
        this.runs.set(runId, record);
        this.forgetOld();
        void this.turn(record, prompt, request);
        return record.snapshot;
    }

    /** Where a run stands, for the person who started it. */
    get(request: AgentRunRequest): AgentRunSnapshot {
        const record = this.runs.get(request.runId);
        if (!record || record.owner !== request.owner) {
            throw new Error(`no agent run ${request.runId} of yours in this session`);
        }
        return record.snapshot;
    }

    private async turn(record: RunRecord, prompt: string, request: AgentAskRequest): Promise<void> {
        const steps: AgentStep[] = [];
        let answer = '';
        const deadline = Date.now() + MAX_TURN_MS;
        try {
            const codex = await this.codex({
                ...(this.env.THEIA_CODEX_PATH ? { codexPathOverride: this.env.THEIA_CODEX_PATH } : {}),
                apiKey: request.token,
                ...(this.env.OPENAI_BASE_URL ? { baseUrl: this.env.OPENAI_BASE_URL } : {})
            });
            const options: CodexThreadOptions = { sandboxMode: request.sandbox ?? 'read-only', skipGitRepoCheck: true };
            const thread = request.threadId ? codex.resumeThread(request.threadId, options) : codex.startThread(options);
            const { events } = await thread.runStreamed(prompt);
            for await (const event of events) {
                if (event.type === 'thread.started' && event.thread_id) {
                    this.update(record, { threadId: event.thread_id });
                } else if (event.type === 'item.completed' && event.item) {
                    if (event.item.type === 'agent_message' && event.item.text) {
                        answer = event.item.text;
                    }
                    const step = stepOf(event.item);
                    if (step) {
                        steps.push(step);
                        this.update(record, { steps: [...steps] });
                    }
                } else if (event.type === 'turn.failed') {
                    throw new Error(event.error?.message || 'the agent could not finish the turn');
                } else if (event.type === 'error') {
                    throw new Error(event.message || 'the agent stopped with an error');
                } else if (event.type === 'turn.completed') {
                    break;
                }
                if (Date.now() > deadline) {
                    throw new Error(`the agent did not finish within ${MAX_TURN_MS / 60000} minutes`);
                }
            }
            this.update(record, {
                status: 'done',
                answer: answer || '(the agent finished without a message)',
                threadId: record.snapshot.threadId ?? thread.id ?? undefined,
                steps: [...steps],
                finishedAt: this.now().toISOString()
            });
        } catch (error) {
            this.update(record, {
                status: 'failed',
                error: error instanceof Error ? error.message : String(error),
                steps: [...steps],
                finishedAt: this.now().toISOString()
            });
        }
    }

    private update(record: RunRecord, change: Partial<AgentRunSnapshot>): void {
        record.snapshot = { ...record.snapshot, ...change };
    }

    private forgetOld(): void {
        if (this.runs.size <= MAX_KEPT) {
            return;
        }
        for (const [runId, record] of this.runs) {
            if (this.runs.size <= MAX_KEPT) {
                break;
            }
            if (record.snapshot.status !== 'running') {
                this.runs.delete(runId);
            }
        }
    }
}

/** A completed item as a step a reader can follow; `undefined` for the agent's own words. */
export function stepOf(item: CodexItem): AgentStep | undefined {
    switch (item.type) {
        case 'command_execution':
            return { kind: 'command', summary: cut(`${item.command ?? ''}${item.exit_code ? ` (exit ${item.exit_code})` : ''}`) };
        case 'file_change':
            return { kind: 'file_change', summary: cut((item.changes ?? []).map(c => `${c.kind} ${c.path}`).join(', ')) };
        case 'mcp_tool_call':
            return { kind: 'tool', summary: cut(`${item.server ?? ''}.${item.tool ?? ''}`) };
        case 'web_search':
            return { kind: 'search', summary: cut(item.query ?? '') };
        case 'error':
            return { kind: 'note', summary: cut(item.message ?? '') };
        default:
            return undefined;
    }
}

function cut(text: string): string {
    const one = text.replace(/\s+/g, ' ').trim();
    return one.length > MAX_SUMMARY ? `${one.slice(0, MAX_SUMMARY - 1)}…` : one;
}
