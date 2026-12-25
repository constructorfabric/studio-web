// One read-only turn of the session's OpenCode for a caller outside the IDE
// (ADR-0094 D3/D9/D11, #1319): the harness Glasshouse drives, with the IDE
// chat's configuration -- the relay as the only model provider (the caller's
// own Studio token is the model credential, ADR-0030), the boundary's policies
// and guard plugin -- and on top of it nothing that writes or runs: no edit,
// no write, no patch, no shell. What it answers leaves the session only
// through the answers filter (`AgentRuns`, glasshouse-answers.ts).
//
// The turn is `opencode run --format json`: OpenCode's non-interactive run,
// one JSON event per line. The token is handed to the relay for the turn and
// forgotten after it; it is never on the command line, in the environment or
// in a log.

import { spawn } from 'child_process';
import { randomBytes } from 'crypto';
import * as fs from 'fs';
import * as path from 'path';
import { BoundaryPolicy, boundaryOpenCodeConfig } from '../common/glasshouse-boundary';
import type { AgentStep } from './agent-runs';
import { agentBoundaryPolicy, auditFile, lockAgentEnv, sealedConfigHome } from './glasshouse-boundary';

/** The slice of the relay a turn uses: a key for the caller's token, and where the relay listens. */
export interface OpenCodeRelayLink {
    register(key: string, token: () => string): string | undefined;
    unregister(key: string): void;
    address(): string | undefined;
}

export interface OpenCodeTurnRequest {
    readonly prompt: string;
    readonly token: string;
    /** OpenCode's session id from an earlier turn, to continue it. */
    readonly threadId?: string;
    /** When the turn is given up on, as `Date.now()` milliseconds. */
    readonly deadline: number;
}

export interface OpenCodeTurnResult {
    readonly answer: string;
    readonly threadId?: string;
}

/** A started process, as much of it as a turn reads. */
export interface OpenCodeProcess {
    // Only the 'data' events are read; a narrow shape keeps a child process's
    // Readable assignable under every TypeScript the IDE builds with.
    readonly stdout: { on(event: 'data', listener: (chunk: Buffer | string) => void): unknown };
    readonly stderr: { on(event: 'data', listener: (chunk: Buffer | string) => void): unknown };
    on(event: 'close', listener: (code: number | null) => void): unknown;
    on(event: 'error', listener: (error: Error) => void): unknown;
    kill(signal?: NodeJS.Signals): unknown;
}

export type OpenCodeSpawn = (command: string, args: readonly string[], options: { cwd: string; env: NodeJS.ProcessEnv }) => OpenCodeProcess;

const defaultSpawn: OpenCodeSpawn = (command, args, options) =>
    spawn(command, [...args], { cwd: options.cwd, env: options.env, stdio: ['ignore', 'pipe', 'pipe'] });

/** Tools that change the working tree or run a program: none of them in an outside client's turn. */
const WRITING_TOOLS = ['edit', 'write', 'patch', 'multiedit', 'bash', 'shell'];

/**
 * The configuration of an outside client's turn: the boundary's, with no
 * shell at all whatever the policy allows the IDE's chat, and every writing
 * tool denied.
 */
export function readOnlyTurnConfig(
    relayConfig: string,
    policy: BoundaryPolicy,
    options: { guard: string; workspace: string; audit: string; relay?: string }
): Record<string, unknown> {
    // No shell, and none of Studio's MCP tools: an outside client's turn only reads the workspace.
    const boundary = boundaryOpenCodeConfig({ ...policy, shellAllow: [], tools: policy.tools?.filter(tool => !tool.startsWith('mcp:')) }, options);
    const deny = (action: string, resource = '*') => ({ action, resource, effect: 'deny' as const });
    return {
        ...JSON.parse(relayConfig),
        ...boundary,
        policies: [
            ...(boundary.policies as unknown[]),
            ...WRITING_TOOLS.map(tool => deny('tool.use', `${tool}:*`)),
        ],
        permissions: [
            ...(boundary.permissions as unknown[]),
            deny('edit'),
            deny('write'),
            deny('shell'),
        ],
        tools: Object.fromEntries(WRITING_TOOLS.map(tool => [tool, false])),
    };
}

/** A tool call as a step an outside reader may see: what kind, and the tool's name, never its input or output. */
export function openCodeStep(tool: string): AgentStep {
    const name = tool.replace(/[^A-Za-z0-9_.-]/g, '').slice(0, 40) || 'tool';
    if (['read', 'grep', 'glob', 'list', 'ls', 'codesearch'].includes(name)) {
        return { kind: 'search', summary: name };
    }
    if (['bash', 'shell'].includes(name)) {
        return { kind: 'command', summary: name };
    }
    if (['edit', 'write', 'patch', 'multiedit'].includes(name)) {
        return { kind: 'file_change', summary: name };
    }
    return { kind: 'tool', summary: name };
}

interface OpenCodeEvent {
    readonly type?: string;
    readonly sessionID?: string;
    readonly part?: { readonly type?: string; readonly text?: string; readonly tool?: string; readonly sessionID?: string };
    readonly error?: { readonly message?: string; readonly name?: string; readonly data?: { readonly message?: string } };
    readonly text?: string;
}

/** Runs one turn of OpenCode in this session for an outside client. */
export class OpenCodeAsk {
    constructor(
        private readonly relay: OpenCodeRelayLink,
        private readonly guard: () => string,
        private readonly env: NodeJS.ProcessEnv = process.env,
        private readonly start: OpenCodeSpawn = defaultSpawn
    ) { }

    /** The program: the one the image pins for OpenChamber, else `opencode` on the PATH. */
    program(): string | undefined {
        const pinned = this.env.OPENCHAMBER_OPENCODE_PATH?.trim();
        if (pinned) {
            return fs.existsSync(pinned) ? pinned : undefined;
        }
        for (const dir of (this.env.PATH ?? '').split(path.delimiter).filter(Boolean)) {
            const candidate = path.join(dir, 'opencode');
            if (fs.existsSync(candidate)) {
                return candidate;
            }
        }
        return undefined;
    }

    /** Whether a turn can run here: the relay listens (a caller's token can reach Studio's models) and the program is there. */
    available(): boolean {
        return !!this.relay.address() && !!this.program() && !!this.workspace();
    }

    workspace(): string | undefined {
        return this.env.STUDIO_WORKSPACE_ROOT?.trim() || this.env.STUDIO_REPOSITORY_ROOT?.trim() || undefined;
    }

    async turn(request: OpenCodeTurnRequest, onStep: (step: AgentStep) => void, onThread: (id: string) => void): Promise<OpenCodeTurnResult> {
        const program = this.program();
        const workspace = this.workspace();
        if (!program || !workspace) {
            throw new Error('OpenCode is not available in this session');
        }
        const key = randomBytes(32).toString('hex');
        const token = request.token;
        const relayConfig = this.relay.register(key, () => token);
        if (!relayConfig) {
            throw new Error("Studio's model relay is not listening in this session");
        }
        try {
            const config = readOnlyTurnConfig(relayConfig, agentBoundaryPolicy(this.env), {
                guard: this.guard(),
                workspace,
                audit: auditFile(this.env),
                relay: this.relay.address(),
            });
            const env: NodeJS.ProcessEnv = {
                ...this.env,
                STUDIO_OPENCODE_RELAY_KEY: key,
                OPENCODE_CONFIG_CONTENT: JSON.stringify(config),
                // Otherwise a repository's own file could lift a policy or switch the guard off.
                OPENCODE_DISABLE_PROJECT_CONFIG: '1',
            };
            // Nothing points the turn at a configuration of its own (#1303), and it reads no global one
            // the session's user can write: this process only.
            lockAgentEnv(env);
            env.XDG_CONFIG_HOME = sealedConfigHome(this.env);
            env.STUDIO_OPENCODE_CONFIG_HOME = env.XDG_CONFIG_HOME;
            // The caller's token stays with the relay: no OpenAI-style key reaches the program.
            delete env.OPENAI_API_KEY;
            delete env.ANTHROPIC_API_KEY;
            const args = ['run', '--format', 'json', ...(request.threadId ? ['--session', request.threadId] : []), '--', request.prompt];
            return await this.run(program, args, workspace, env, request.deadline, onStep, onThread);
        } finally {
            this.relay.unregister(key);
        }
    }

    private run(
        program: string, args: string[], cwd: string, env: NodeJS.ProcessEnv, deadline: number,
        onStep: (step: AgentStep) => void, onThread: (id: string) => void
    ): Promise<OpenCodeTurnResult> {
        return new Promise((resolve, reject) => {
            const child = this.start(program, args, { cwd, env });
            const texts: string[] = [];
            let threadId: string | undefined;
            let failure: string | undefined;
            let buffer = '';
            const timer = setTimeout(() => {
                failure = 'the agent did not finish in time';
                child.kill('SIGTERM');
            }, Math.max(0, deadline - Date.now()));
            const take = (line: string): void => {
                if (!line.trim()) {
                    return;
                }
                let event: OpenCodeEvent;
                try {
                    event = JSON.parse(line);
                } catch {
                    return; // not an event: the program's own words, never passed on
                }
                const session = event.sessionID ?? event.part?.sessionID;
                if (session && session !== threadId && /^[A-Za-z0-9_-]{1,128}$/.test(session)) {
                    threadId = session;
                    onThread(session);
                }
                const type = event.type ?? event.part?.type;
                if (type === 'text') {
                    const text = event.part?.text ?? event.text;
                    if (text) {
                        texts.push(text);
                    }
                } else if (type === 'tool_use' || type === 'tool') {
                    onStep(openCodeStep(event.part?.tool ?? 'tool'));
                } else if (type === 'error') {
                    failure = event.error?.data?.message || event.error?.message || event.error?.name || 'the agent stopped with an error';
                }
            };
            child.stdout.on('data', (chunk: Buffer | string) => {
                buffer += chunk.toString();
                const lines = buffer.split('\n');
                buffer = lines.pop() ?? '';
                lines.forEach(take);
            });
            // Drained, never read: the program's own output may quote the code it read.
            child.stderr.on('data', () => undefined);
            child.on('error', error => {
                clearTimeout(timer);
                reject(new Error(`OpenCode could not start: ${error.message}`));
            });
            child.on('close', code => {
                clearTimeout(timer);
                take(buffer);
                if (failure) {
                    reject(new Error(failure));
                } else if (code !== 0) {
                    reject(new Error(`OpenCode stopped with exit code ${code ?? 'unknown'}`));
                } else {
                    resolve({ answer: texts.join('\n\n').trim(), threadId });
                }
            });
        });
    }
}
