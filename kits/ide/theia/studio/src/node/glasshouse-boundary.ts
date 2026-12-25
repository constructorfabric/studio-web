import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import {
    BOUNDARY_POLICY_ENV, BoundaryModelFilter, BoundaryPolicy, BoundaryPolicyReading, GLASSHOUSE_FALLBACK_POLICY, parseBoundaryPolicy,
} from '../common/glasshouse-boundary';

function stateDir(env: NodeJS.ProcessEnv): string {
    // The member's choice, not the workspace's: a newly opened workspace must start guarded.
    return env.THEIA_CONFIG_DIR || env.STUDIO_DATA_DIR || path.join(os.homedir(), '.theia');
}

const flagFile = (env: NodeJS.ProcessEnv): string => path.join(stateDir(env), 'glasshouse-boundary.json');

const warned = new Set<string>();

/** The policy the session was launched with (STUDIO_IDE_BOUNDARY, #1146). */
export function readBoundaryPolicy(env: NodeJS.ProcessEnv = process.env): BoundaryPolicyReading {
    const reading = parseBoundaryPolicy(env[BOUNDARY_POLICY_ENV]);
    if (reading.kind === 'invalid' && !warned.has(reading.error)) {
        warned.add(reading.error);
        console.error(`[studio] ${reading.error}; the Glasshouse boundary applies with its built-in lists.`);
    }
    return reading;
}

/**
 * The lists the agent runs under while the boundary is on. Without a policy
 * from the launch (a backend from before #1146, or an unreadable one), the
 * built-in Glasshouse fallback: this side cannot see the window's layout, and
 * the window turns the boundary off where that fallback does not apply.
 */
export function agentBoundaryPolicy(env: NodeJS.ProcessEnv = process.env): BoundaryPolicy {
    const reading = readBoundaryPolicy(env);
    return reading.kind === 'policy' ? reading.policy : GLASSHOUSE_FALLBACK_POLICY;
}

/**
 * Whether the agent runs inside the boundary. In order: an installation with
 * no boundary (`STUDIO_IDE_BOUNDARY=off`) never does; a locked policy always
 * does; then, under a policy from the server, the member's last choice and
 * the policy's default: nothing of the session's own environment decides
 * (#1146). Without one (a backend from before #1146),
 * `STUDIO_GLASSHOUSE_BOUNDARY=on|off` pins it, then the member's choice.
 */
export function readBoundary(env: NodeJS.ProcessEnv = process.env): boolean {
    const reading = readBoundaryPolicy(env);
    if (reading.kind === 'none') {
        return false;
    }
    if (reading.kind === 'policy' && reading.policy.locked) {
        return true;
    }
    if (reading.kind !== 'policy' && (env.STUDIO_GLASSHOUSE_BOUNDARY === 'on' || env.STUDIO_GLASSHOUSE_BOUNDARY === 'off')) {
        return env.STUDIO_GLASSHOUSE_BOUNDARY === 'on';
    }
    try {
        return JSON.parse(fs.readFileSync(flagFile(env), 'utf8')).enabled === true;
    } catch {
        if (reading.kind === 'policy') {
            return reading.policy.enabled;
        }
        // Fallback (no policy from the launch): on by default where the IDE has the setting to turn it off,
        // the web IDE, not the desktop app.
        return !process.versions.electron;
    }
}

export function readModelFilter(env: NodeJS.ProcessEnv = process.env): BoundaryModelFilter {
    try {
        const stored = JSON.parse(fs.readFileSync(flagFile(env), 'utf8')).modelFilter;
        return stored === 'off' || stored === 'replace' ? stored : 'log';
    } catch {
        return 'log';
    }
}

export function writeBoundary(enabled: boolean, modelFilter: BoundaryModelFilter, env: NodeJS.ProcessEnv = process.env): void {
    fs.mkdirSync(stateDir(env), { recursive: true });
    fs.writeFileSync(flagFile(env), JSON.stringify({ enabled, modelFilter }));
    audit({ kind: 'boundary', enabled, modelFilter }, env);
}

export const auditFile = (env: NodeJS.ProcessEnv = process.env): string => path.join(stateDir(env), 'glasshouse-audit.jsonl');

/** One line per event, written by the IDE backend and never by the agent. */
export function audit(event: Record<string, unknown>, env: NodeJS.ProcessEnv = process.env): void {
    try {
        fs.mkdirSync(stateDir(env), { recursive: true });
        fs.appendFileSync(path.join(stateDir(env), 'glasshouse-audit.jsonl'),
            JSON.stringify({ time: new Date().toISOString(), actor: env.STUDIO_ACTOR_ID, ...event }) + '\n');
    } catch (error) {
        console.warn('[studio] Could not write the Glasshouse audit', error);
    }
}

/**
 * OpenCode's variables that point it at a configuration of its own, read
 * after or beside the one the IDE backend writes: under the boundary they are
 * taken out of the agent's environment, so only that one applies (#1303).
 */
export const AGENT_CONFIG_OVERRIDE_ENV = ['OPENCODE_CONFIG', 'OPENCODE_CONFIG_DIR', 'OPENCODE_PERMISSION', 'OPENCODE_TEST_HOME'] as const;

/**
 * Takes {@link AGENT_CONFIG_OVERRIDE_ENV} out of `env` and keeps the workspace's configuration unread:
 * OpenCode 2 reads `OPENCODE_CONFIG_PROJECT_DISABLE` before `OPENCODE_DISABLE_PROJECT_CONFIG`, so both
 * are set. Answers the names it took.
 */
export function lockAgentEnv(env: NodeJS.ProcessEnv): string[] {
    const taken: string[] = [];
    for (const name of AGENT_CONFIG_OVERRIDE_ENV) {
        if (env[name] !== undefined) {
            taken.push(name);
            delete env[name];
        }
    }
    if (env.OPENCODE_CONFIG_PROJECT_DISABLE !== undefined && env.OPENCODE_CONFIG_PROJECT_DISABLE !== '1') {
        taken.push('OPENCODE_CONFIG_PROJECT_DISABLE');
    }
    env.OPENCODE_DISABLE_PROJECT_CONFIG = '1';
    env.OPENCODE_CONFIG_PROJECT_DISABLE = '1';
    return taken;
}

/**
 * The directory OpenCode reads its global configuration from under the boundary (#1303), in place of
 * the person's `~/.config`: the image's, which the session's user cannot write
 * (`STUDIO_OPENCODE_SEALED_CONFIG`, holding an empty `opencode/`). Without one (an image from before),
 * an empty one the IDE backend prepares in its own state directory: not the person's, though the
 * session's user can write it, so the detection of {@link agentConfigOverrides} stays.
 */
export function sealedConfigHome(env: NodeJS.ProcessEnv = process.env): string {
    const sealed = env.STUDIO_OPENCODE_SEALED_CONFIG?.trim();
    if (sealed && path.isAbsolute(sealed) && fs.existsSync(path.join(sealed, 'opencode'))) {
        return sealed;
    }
    const own = path.join(stateDir(env), 'opencode-config');
    try {
        fs.mkdirSync(path.join(own, 'opencode'), { recursive: true });
        for (const name of ['opencode.json', 'opencode.jsonc']) {
            fs.rmSync(path.join(own, 'opencode', name), { force: true });
        }
    } catch (error) {
        console.warn('[studio] Could not prepare the agent\'s configuration directory', error);
    }
    return own;
}

/**
 * The agent's own configuration files the session holds, which the boundary
 * does not apply (#1303): the workspace's (`opencode.json`, `.opencode/`),
 * which OPENCODE_DISABLE_PROJECT_CONFIG keeps OpenCode from reading, and the
 * person's own (`~/.config/opencode`), whose permissions and tools the
 * backend's configuration and the guard override. Names relative to their
 * folder, never their content.
 */
export function agentConfigOverrides(workspace: string | undefined, env: NodeJS.ProcessEnv = process.env): string[] {
    const found: string[] = [];
    const look = (dir: string, names: string[], label: string) => {
        for (const name of names) {
            try {
                fs.statSync(path.join(dir, name));
                found.push(`${label}${name}`);
            } catch {
                // not there
            }
        }
    };
    if (workspace) {
        look(workspace, ['opencode.json', 'opencode.jsonc', '.opencode'], '');
    }
    const configHome = env.XDG_CONFIG_HOME || path.join(env.HOME || os.homedir(), '.config');
    look(path.join(configHome, 'opencode'), ['opencode.json', 'opencode.jsonc', 'config.json'], '~/.config/opencode/');
    return found;
}
