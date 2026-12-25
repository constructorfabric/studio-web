// seed: give an empty test organization enough to read.
//
// Finds the organization's workspace `loadtest-ws` (by the rollups) or
// creates it as an account-management tenant (the portal's own call:
// POST /account-management/v1/tenants with the workspace tenant type), then
// creates SEED_PROJECTS projects named loadtest-seed-<n> (the minimal
// creation, nothing leaves Studio), each with SEED_DOCS spec documents, and
// moves each project's phase once when the lifecycle kit applies.
//
// Writes `seed.env` to SUMMARY_DIR (WORKSPACE_ID, PROJECT_ID, PROJECT_IDS)
// for run.sh to source with SEED_ENV=<file>. Idempotent: projects use their
// name as the idempotency key, so a rerun finishes what a failed one began.
// Needs ALLOW_WRITES=1 and ORG_ID.
import exec from 'k6/execution';
import { sleep } from 'k6';
import { PREFIX, call, cfg, items, json, needIds, preflight } from '../lib/common.js';
import { API_PREFIX as P, docs, orgs } from '../lib/routes.js';

needIds('ORG_ID');

const PROJECTS = Number(__ENV.SEED_PROJECTS || 10);
const DOCS = Number(__ENV.SEED_DOCS || 5);
const WS_NAME = `${PREFIX}ws`;
const WORKSPACE_TYPE = 'gts.cf.core.am.tenant_type.v1~cf.studio.tenant.workspace.v1~';

export const options = {
  scenarios: { seed: { executor: 'shared-iterations', vus: 1, iterations: 1, maxDuration: '45m', exec: 'default' } },
  thresholds: {},
  setupTimeout: '45m',
  userAgent: 'studio-load-kit/1 (k6)',
};


function workspace() {
  if (cfg.workspace) return cfg.workspace;
  const ws = items(orgs.rollups()).find((r) => r && r.kind === 'workspace' && r.name === WS_NAME);
  if (ws) return ws.id;
  const res = call('POST', `${P}/account-management/v1/tenants`, {
    route: 'am.create_workspace',
    body: { name: WS_NAME, parent_id: cfg.org, tenant_type: WORKSPACE_TYPE },
    expect: [200, 201],
  });
  const t = json(res);
  if (!t || !t.id) exec.test.abort(`could not create the workspace: ${res.status} ${String(res.body).slice(0, 300)}`);
  return t.id;
}

function project(ws, n) {
  const name = `${PREFIX}seed-${String(n).padStart(2, '0')}`;
  const run = json(
    call('POST', `${P}/studio-organizations/v1/project-creations`, {
      route: 'org.project_create',
      query: { organization_id: cfg.org },
      body: { workspace_id: ws, name, idempotency_key: name },
      expect: [200, 201, 202],
    }),
  );
  if (!run || !run.run_id) return null;
  for (let i = 0; i < 90; i += 1) {
    const r = json(
      call('GET', `${P}/studio-organizations/v1/project-creations/${run.run_id}`, {
        route: 'org.project_create_poll',
        query: { organization_id: cfg.org },
      }),
    );
    if (r && r.state === 'succeeded') return run.project_id;
    if (r && (r.state === 'failed' || r.state === 'cancelled')) {
      console.error(`${name}: ${r.state}: ${r.error}`);
      return null;
    }
    sleep(2);
  }
  console.error(`${name}: not ready after 3 minutes`);
  return null;
}

function text(p, d) {
  const sections = Array.from(
    { length: 12 + ((p * 7 + d * 3) % 24) },
    (_, i) =>
      `## Requirement ${i + 1}\n\nThe service shall record each change to item ${i} with who made it and when, ` +
      `and shall answer a read of it within one second for ninety-five percent of requests.`,
  );
  return `# ${PREFIX}seed project ${p}, document ${d}\n\n${sections.join('\n\n')}\n`;
}

// The seeding runs in setup so that its result reaches handleSummary
// (as setup_data), which is the only place k6 can write a file from.
export function setup() {
  if (!cfg.allowWrites) exec.test.abort('seed writes: set ALLOW_WRITES=1');
  preflight({ 'org.rollups': () => orgs.rollups() });
  const ws = workspace();
  // `cfg.workspace` is what the document routes put in their path.
  cfg.workspace = ws;
  const types = items(docs.types());
  const typeKeys = types.map((t) => t && (t.key || t.type_key)).filter(Boolean);
  if (!typeKeys.length) console.warn('the workspace lists no document types; documents are skipped');
  const ids = [];
  for (let n = 1; n <= PROJECTS; n += 1) {
    const id = project(ws, n);
    if (!id) continue;
    ids.push(id);
    const have = items(docs.list(id)).length;
    for (let d = have; d < DOCS && typeKeys.length; d += 1) {
      docs.create(id, { type_key: typeKeys[d % typeKeys.length], title: `${PREFIX}seed ${n}.${d + 1}`, content: text(n, d) });
    }
    const ph = json(call('GET', `${P}/studio-kits/v1/project-phase`, { route: 'phase.get', query: { project_id: id }, expect: [200, 404, 409, 412] }));
    if (ph && ph.installed && Array.isArray(ph.next) && ph.next.length && !ph.phase) {
      call('PUT', `${P}/studio-kits/v1/project-phase`, {
        route: 'phase.put',
        query: { project_id: id },
        body: { phase: ph.next[0].to },
        expect: [200, 409],
      });
    }
    console.log(`seeded ${PREFIX}seed-${n}`);
  }
  console.log(`seed: ${ids.length}/${PROJECTS} projects, workspace ready`);
  if (!ids.length) exec.test.abort('no project was seeded');
  return { ws, ids };
}

export default function () {}

export function handleSummary(data) {
  const seeded = data.setup_data || { ws: '', ids: [] };
  return out(seeded.ws, seeded.ids);
}

function out(ws, ids) {
  const env = `WORKSPACE_ID=${ws}\nPROJECT_ID=${ids[0] || ''}\nPROJECT_IDS=${ids.join(',')}\n`;
  return { stdout: `seed.env:\n${env}`, [`${cfg.summaryDir}/seed.env`]: env };
}
