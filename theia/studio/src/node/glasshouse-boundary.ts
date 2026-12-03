import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { BoundaryModelFilter } from '../common/glasshouse-boundary';

function stateDir(env: NodeJS.ProcessEnv): string {
    // The member's choice, not the workspace's: a newly opened workspace must start guarded.
    return env.THEIA_CONFIG_DIR || env.STUDIO_DATA_DIR || path.join(os.homedir(), '.theia');
}

const flagFile = (env: NodeJS.ProcessEnv): string => path.join(stateDir(env), 'glasshouse-boundary.json');

/** A deployment can force the boundary on; otherwise the member's last choice applies. */
export function readBoundary(env: NodeJS.ProcessEnv = process.env): boolean {
    if (env.STUDIO_GLASSHOUSE_BOUNDARY === 'on' || env.STUDIO_GLASSHOUSE_BOUNDARY === 'off') {
        return env.STUDIO_GLASSHOUSE_BOUNDARY === 'on';
    }
    try {
        return JSON.parse(fs.readFileSync(flagFile(env), 'utf8')).enabled === true;
    } catch {
        // On by default where the IDE has the setting to turn it off: the web IDE, not the desktop app.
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
