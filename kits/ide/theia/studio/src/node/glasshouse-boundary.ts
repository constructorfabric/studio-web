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
