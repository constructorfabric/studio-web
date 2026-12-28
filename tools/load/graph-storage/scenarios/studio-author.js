// studio-author: people creating and editing in Studio. Writes.
//
// Each VU creates one project named loadtest-<RUN_ID>-<vu> (the minimal
// creation: no brief, repository, sources, kits or type, so nothing leaves
// Studio), waits for it, then loops: create a spec document, edit it a few
// times, move the project's phase, read it back through the model query.
// Every write lands as a graph object (documents are searchable domain
// objects, embedded on write; a phase is an upsert of the project object).
//
// Refuses to start unless ALLOW_WRITES=1. Run `cleanup` afterwards with the
// same RUN_ID. Use a dedicated organization: deleting a project removes its
// tenant but not its graph objects (organizations/tenant_delete.rs).
//
// Needs: ORG_ID, WORKSPACE_ID. Optional: AUTHOR_DOC_TYPE (a type_key of the
// workspace; default: the first type the workspace lists), PROJECT_ID (a
// project of the same org used for the phase probe).
import exec from 'k6/execution';
import { Counter, Trend } from 'k6/metrics';
import { sleep } from 'k6';
import { PREFIX, call, cfg, defaultSteps, items, json, needIds, options as opts, preflight, summary, tagStep, think } from '../lib/common.js';
import { API_PREFIX as P, dm, docs } from '../lib/routes.js';

needIds('ORG_ID', 'WORKSPACE_ID');
defaultSteps('1,2,5,10,25');

const creationWait = new Trend('project_creation_ready_ms', true);
const phaseRefused = new Counter('phase_move_refused');
const creationFailed = new Counter('project_creation_failed');

const ROUTES = [
  'org.project_create',
  'org.project_create_poll',
  'docs.create',
  'docs.update',
  'docs.get',
  'phase.get',
  'phase.put',
  'dm.query',
];
export const options = opts({ mode: 'vus', routes: ROUTES });

function docType() {
  if (__ENV.AUTHOR_DOC_TYPE) return __ENV.AUTHOR_DOC_TYPE;
  const list = items(docs.types());
  const t = list.find((x) => x && (x.key || x.type_key));
  return t ? t.key || t.type_key : 'prd';
}

export function setup() {
  if (!cfg.allowWrites) {
    exec.test.abort('studio-author writes: set ALLOW_WRITES=1 to run it (and run cleanup afterwards)');
  }
  const probes = {
    'docs.types': () => docs.types(),
    'dm.query': () => dm.query({ type: 'project', limit: 1 }),
  };
  if (cfg.project) {
    // The probe only says whether the route exists; 404 (no phase yet) passes.
    probes['phase.get'] = () => {
      const r = phaseGet(cfg.project);
      return r.status === 404 ? { status: 200 } : r;
    };
  }
  const enabled = preflight(probes);
  return { enabled, docType: docType() };
}

function phaseGet(p) {
  // A project with no phase yet, or an organization without the lifecycle
  // kit, answers 404: expected, not an error.
  return call('GET', `${P}/studio-kits/v1/project-phase`, { route: 'phase.get', query: { project_id: p }, expect: [200, 404] });
}

function createProject() {
  const name = `${PREFIX}${cfg.runId}-${exec.vu.idInTest}`;
  const res = call('POST', `${P}/studio-organizations/v1/project-creations`, {
    route: 'org.project_create',
    query: { organization_id: cfg.org },
    body: { workspace_id: cfg.workspace, name, idempotency_key: name },
    expect: [200, 201, 202],
  });
  const run = json(res);
  if (!run || !run.run_id) return null;
  const started = Date.now();
  // A creation is a background run on the task queue (about seven at once
  // across the stand); give it two minutes.
  for (let i = 0; i < 60; i += 1) {
    const r = json(
      call('GET', `${P}/studio-organizations/v1/project-creations/${run.run_id}`, {
        route: 'org.project_create_poll',
        query: { organization_id: cfg.org },
      }),
    );
    if (r && r.state === 'succeeded') {
      creationWait.add(Date.now() - started);
      return run.project_id;
    }
    if (r && (r.state === 'failed' || r.state === 'cancelled')) break;
    sleep(2);
  }
  creationFailed.add(1);
  return null;
}

function body(n) {
  const para = `Requirement ${n}: the service shall answer within the agreed time for each request it accepts. `;
  return `# ${PREFIX}${cfg.runId} specification\n\n${Array.from({ length: 20 + (n % 40) }, (_, i) => `## R${i}\n\n${para.repeat(3)}`).join('\n\n')}\n`;
}

let myProject = null;
let tried = false;

export default function (data) {
  tagStep();
  if (!tried) {
    tried = true;
    myProject = createProject();
  }
  if (!myProject) {
    // Nothing to write into; do not spin.
    sleep(10);
    return;
  }
  // A spec document, edited a few times.
  const created = json(
    docs.create(myProject, { type_key: data.docType, title: `${PREFIX}${cfg.runId} doc ${exec.vu.iterationInScenario}`, content: body(1) }),
  );
  const id = created && (created.id || created.document_id);
  think(1);
  if (id) {
    const edits = 1 + Math.floor(Math.random() * 3);
    for (let i = 0; i < edits; i += 1) {
      docs.update(id, { content: body(i + 2) });
      think(1);
    }
    docs.get(id);
  }
  // Move the phase on to one of the moves the kit offers from here.
  const ph = json(phaseGet(myProject));
  if (ph && ph.installed && Array.isArray(ph.next) && ph.next.length) {
    const move = ph.next[Math.floor(Math.random() * ph.next.length)];
    const res = call('PUT', `${P}/studio-kits/v1/project-phase`, {
      route: 'phase.put',
      query: { project_id: myProject },
      body: { phase: move.to },
      expect: [200, 409],
    });
    if (res.status === 409) phaseRefused.add(1);
  }
  think(1);
  // Read what was written, the way the portal does.
  dm.query({ type: 'project', limit: 50 });
  think(2);
}

export const handleSummary = summary('studio-author');
