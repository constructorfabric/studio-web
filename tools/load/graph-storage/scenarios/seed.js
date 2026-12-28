// seed: give an empty test organization enough to read.
//
// 1. The workspace `loadtest-ws`: found by the rollups, or created as an
//    account-management tenant (the portal's own call,
//    POST /account-management/v1/tenants with the workspace tenant type).
// 2. SEED_PROJECTS (10) projects `loadtest-seed-NN`, the minimal creation
//    (nothing leaves Studio), all asked for first and then waited on, each
//    with SEED_DOCS (5) spec documents and one phase move when the
//    lifecycle kit applies.
// 3. With SEED_REPOS=1, SEED_REPO_PROJECTS (5) more projects
//    `loadtest-seed-repo-NN`, each with a repository in the organization's
//    Git space: the installation Gitea, inside the stand, never an outside
//    forge. The Git space is asked for when the organization has none; that
//    needs a platform administrator's approval unless the stand approves
//    automatically, and without it this step is skipped with a message.
//    Each repository gets SEED_FILES (30) files, one commit each, and
//    SEED_PRS (3) pull requests, through the connection's file route; then
//    Studio's own ingest is asked to sync it (the same sync a push event
//    queues), so the artifact routes have issues-less but real repository,
//    file, commit and pull-request graphs to read.
//    The creation's `repository` step is the product kit's (project-product,
//    gear studio-product); an edition without that kit (glasshouse) has no
//    such step and no Studio route that makes a repository. There
//    (SEED_REPO_MODE=sources, or auto when the kit catalogue says
//    project-product is not available in the deployment) the projects are
//    `loadtest-seed-src-NN`, created with the core `sources` step over a
//    repository that already exists in the Git space: one Studio lists by
//    that name, or one made through Gitea's own API with GITEA_TOKEN
//    (or GITEA_TOKEN_FILE; GITEA_URL, default BASE_URL/gitea), a token
//    that may create repositories in the Git space's Gitea organization.
//
// Writes `seed.env` (WORKSPACE_ID, PROJECT_ID, PROJECT_IDS; repository
// projects first) to SUMMARY_DIR, for run.sh's SEED_ENV. Idempotent: the
// creations are keyed by name, a repository that exists is taken as it is,
// a file that exists is rewritten with the same content. Needs ALLOW_WRITES=1
// and ORG_ID.
import exec from 'k6/execution';
import http from 'k6/http';
import { sleep } from 'k6';
import { PREFIX, call, cfg, items, json, needIds, preflight } from '../lib/common.js';
import { API_PREFIX as P, docs, orgs } from '../lib/routes.js';

needIds('ORG_ID');

const PROJECTS = Number(__ENV.SEED_PROJECTS || 10);
const DOCS = Number(__ENV.SEED_DOCS || 5);
const REPOS = __ENV.SEED_REPOS === '1';
const REPO_PROJECTS = Number(__ENV.SEED_REPO_PROJECTS || 5);
const FILES = Number(__ENV.SEED_FILES || 30);
const PRS = Number(__ENV.SEED_PRS || 3);
// `step` (the creation's repository step), `sources` (attach an existing
// repository) or `auto` (sources when project-product does not run here).
const REPO_MODE = (__ENV.SEED_REPO_MODE || 'auto').toLowerCase();
const GITEA_URL = (__ENV.GITEA_URL || `${cfg.baseUrl}/gitea`).replace(/\/+$/, '');
// open() works only in the init context.
const GITEA_TOKEN = __ENV.GITEA_TOKEN_FILE ? open(__ENV.GITEA_TOKEN_FILE).trim() : __ENV.GITEA_TOKEN || '';
const WS_NAME = `${PREFIX}ws`;
const WORKSPACE_TYPE = 'gts.cf.core.am.tenant_type.v1~cf.studio.tenant.workspace.v1~';

export const options = {
  scenarios: { seed: { executor: 'shared-iterations', vus: 1, iterations: 1, maxDuration: '5m', exec: 'default' } },
  thresholds: {},
  setupTimeout: '180m',
  userAgent: 'studio-load-kit/1 (k6)',
};

const pad = (n, w) => String(n).padStart(w, '0');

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

/** Ask for a creation; answers its run id, or null. */
function askProject(ws, name, repository, sources) {
  const body = { workspace_id: ws, name, idempotency_key: name };
  if (repository) body.repository = repository;
  if (sources) body.sources = sources;
  const res = call('POST', `${P}/studio-organizations/v1/project-creations`, {
    route: 'org.project_create',
    query: { organization_id: cfg.org },
    body,
    expect: [200, 201, 202],
  });
  const run = json(res);
  if (!run || !run.run_id) {
    console.error(`${name}: not accepted: ${res.status} ${String(res.body).slice(0, 200)}`);
    return null;
  }
  return run.run_id;
}

/** Wait for every run in `pending` ({name: run_id}); answers {name: project_id}. */
function awaitProjects(pending) {
  const done = {};
  const left = new Set(Object.keys(pending));
  const deadline = Date.now() + Math.max(10, left.size) * 60 * 1000;
  while (left.size && Date.now() < deadline) {
    for (const name of Array.from(left)) {
      const r = json(
        call('GET', `${P}/studio-organizations/v1/project-creations/${pending[name]}`, {
          route: 'org.project_create_poll',
          query: { organization_id: cfg.org },
        }),
      );
      if (r && r.state === 'succeeded') {
        done[name] = r.project_id;
        left.delete(name);
      } else if (r && (r.state === 'failed' || r.state === 'cancelled')) {
        console.error(`${name}: ${r.state}: ${r.error}`);
        if (String(r.error).includes('does the `repository` step')) {
          console.error('this deployment has no repository step (project-product is off); rerun with SEED_REPO_MODE=sources');
        }
        left.delete(name);
      }
    }
    if (left.size) sleep(3);
  }
  for (const name of left) console.error(`${name}: not ready in time`);
  return done;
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

function fillProject(id, n, typeKeys) {
  const have = items(docs.list(id)).length;
  for (let d = have; d < DOCS && typeKeys.length; d += 1) {
    docs.create(id, { type_key: typeKeys[d % typeKeys.length], title: `${PREFIX}seed ${n}.${d + 1}`, content: text(n, d) });
  }
  const ph = json(
    call('GET', `${P}/studio-kits/v1/project-phase`, { route: 'phase.get', query: { project_id: id }, expect: [200, 404] }),
  );
  if (ph && ph.installed && !ph.phase && Array.isArray(ph.next) && ph.next.length) {
    call('PUT', `${P}/studio-kits/v1/project-phase`, {
      route: 'phase.put',
      query: { project_id: id },
      body: { phase: ph.next[0].to },
      expect: [200, 409],
    });
  }
}

// ------------------------------------------------------------ Git space

/** The organization's Git space connection, asking for one if need be; null if none comes. */
function gitSpace() {
  const status = () =>
    json(call('GET', `${P}/studio-connector/v1/git-space`, { route: 'git.space', query: { organization_id: cfg.org } }));
  let s = status();
  if (!s) return null;
  const connection = (x) => x && x.request && x.request.progress && x.request.progress.connection_id;
  if (!connection(s) && !s.request) {
    if (!s.available) {
      console.warn('this installation offers no Git space: repositories are skipped');
      return null;
    }
    call('POST', `${P}/studio-connector/v1/git-space-requests`, {
      route: 'git.space_request',
      body: { organization_id: cfg.org, note: 'load-test seed data' },
      expect: [200, 201, 202, 409],
    });
  }
  for (let i = 0; i < 60 && !connection(s); i += 1) {
    if (s && s.request && ['rejected', 'failed'].includes(s.request.status)) break;
    sleep(5);
    s = status();
  }
  if (!connection(s)) {
    const st = s && s.request ? s.request.status : 'none';
    console.warn(
      `the Git space is not ready (request: ${st}). A platform administrator approves it in Admin ` +
        '(or turns on automatic approval); then run seed again. Repositories are skipped.',
    );
    return null;
  }
  const id = connection(s);
  const conns = items(
    call('GET', `${P}/studio-connector/v1/connections`, { route: 'git.connections', query: { tenant: cfg.org, with_ancestors: true } }),
  );
  const c = conns.find((x) => x && x.id === id);
  if (!c) {
    console.warn('the Git space connection is not visible to this user: repositories are skipped');
    return null;
  }
  return { id, provider: c.provider, base_url: c.base_url, secret_ref: c.secret_ref, owner: s.request.progress.gitea_org };
}

function commitFile(conn, repo, path, content, message, branch, pr) {
  const body = { repo, path, content, message };
  if (branch) body.branch = branch;
  if (pr) body.pull_request = pr;
  return call('POST', `${P}/studio-connector/v1/connections/${conn.id}/files`, {
    route: 'git.write_file',
    body,
    expect: [200, 201],
  });
}

function fillRepo(conn, repo, n) {
  for (let f = 0; f < FILES; f += 1) {
    const dir = ['src', 'docs', 'tests', 'config'][f % 4];
    commitFile(conn, repo, `${dir}/file-${pad(f, 3)}.md`, `# ${repo} file ${f}\n\n${'Line of content for the seed. '.repeat(10 + (f % 20))}\n`, `seed: file ${f}`);
  }
  for (let p = 0; p < PRS; p += 1) {
    commitFile(
      conn,
      repo,
      `docs/change-${p}.md`,
      `# Change ${p} of ${repo}\n\nA proposed change for the load test.\n`,
      `seed: change ${p}`,
      `seed/change-${p}`,
      { title: `${PREFIX}seed change ${n}.${p}`, body: 'Seeded for the load test.' },
    );
  }
}

/**
 * Whether project creation has a `repository` step here: the product kit's.
 * The kit catalogue says whether the deployment runs project-product
 * (`available_in_deployment`); a library without it has no step either.
 */
function hasRepositoryStep() {
  if (REPO_MODE === 'step') return true;
  if (REPO_MODE === 'sources') return false;
  const res = call('GET', `${P}/studio-kits/v1/catalog/project-product`, {
    route: 'kits.catalog_kit',
    query: { organization_id: cfg.org },
    expect: [200, 404],
  });
  if (res.status === 404) return false;
  const kit = json(res);
  return !(kit && kit.available_in_deployment === false);
}

function listRepos(conn) {
  return new Map(
    items(call('GET', `${P}/studio-connector/v1/connections/${conn.id}/repositories`, { route: 'git.repositories' })).map((r) => [r.name, r]),
  );
}

/** Make repository `name` in the Git space's Gitea organization through Gitea's API; answers it, or null. */
function giteaCreate(conn, name) {
  const res = http.post(
    `${GITEA_URL}/api/v1/orgs/${encodeURIComponent(conn.owner)}/repos`,
    JSON.stringify({ name, private: true, auto_init: true, default_branch: 'main' }),
    {
      headers: { Authorization: `token ${GITEA_TOKEN}`, 'Content-Type': 'application/json', Accept: 'application/json' },
      tags: { route: 'gitea.create_repo', name: 'gitea.create_repo' },
      responseCallback: http.expectedStatuses(201, 409),
    },
  );
  if (res.status === 409) return { name, full_path: `${conn.owner}/${name}` };
  const r = json(res);
  if (res.status !== 201 || !r) {
    console.error(`${name}: Gitea did not make the repository: ${res.status} ${String(res.body).slice(0, 200)}`);
    return null;
  }
  return { name, full_path: r.full_name, clone_url: r.clone_url, default_branch: r.default_branch };
}

/** Ask for the repository projects with the creation's repository step; answers {name: run_id}. */
function askWithStep(ws, conn, known) {
  const pending = {};
  for (let n = 1; n <= REPO_PROJECTS; n += 1) {
    const name = `${PREFIX}seed-repo-${pad(n, 2)}`;
    const have = known.get(name);
    const repository = have
      ? { mode: 'existing', connection_id: conn.id, full_path: have.full_path, clone_url: have.clone_url, default_branch: have.default_branch }
      : { mode: 'new', connection_id: conn.id, name, owner: conn.owner, is_org: true, private: true };
    const run = askProject(ws, name, repository);
    if (run) pending[name] = run;
  }
  return pending;
}

/**
 * Ask for the repository projects with the core `sources` step, each over a
 * repository that exists: listed by Studio, or made through Gitea's API
 * when a GITEA_TOKEN is given. Answers {name: run_id}.
 */
function askWithSources(ws, conn, known) {
  const names = Array.from({ length: REPO_PROJECTS }, (_, i) => `${PREFIX}seed-src-${pad(i + 1, 2)}`);
  const missing = names.filter((n) => !known.has(n));
  if (missing.length && !GITEA_TOKEN) {
    console.warn(
      `no repository step here and no Studio route makes a repository: ${missing.length} of ${names.length} ` +
        'repositories are skipped. Give GITEA_TOKEN (or GITEA_TOKEN_FILE), a Gitea token that may create ' +
        `repositories in the organization ${conn.owner}, or create ${missing.join(', ')} there yourself.`,
    );
  }
  const made = {};
  if (GITEA_TOKEN) {
    for (const name of missing) {
      const r = giteaCreate(conn, name);
      if (r) made[name] = r;
    }
  }
  // Studio's own view of what was just made, when it lists it already.
  const listed = Object.keys(made).length ? listRepos(conn) : known;
  const pending = {};
  for (const name of names) {
    const have = listed.get(name) || known.get(name) || made[name];
    if (!have) continue;
    const full = have.full_path || `${conn.owner}/${name}`;
    const source = {
      connection_id: conn.id,
      full_path: full,
      clone_url: have.clone_url || `${(conn.base_url || GITEA_URL).replace(/\/+$/, '')}/${full}.git`,
    };
    if (have.default_branch) source.default_branch = have.default_branch;
    const run = askProject(ws, name, null, [source]);
    if (run) pending[name] = run;
  }
  return pending;
}

function seedRepos(ws) {
  const conn = gitSpace();
  if (!conn) return [];
  const known = listRepos(conn);
  const step = hasRepositoryStep();
  if (!step) console.log('seed: no repository step in this deployment; repositories are attached as project sources');
  const pending = step ? askWithStep(ws, conn, known) : askWithSources(ws, conn, known);
  const done = awaitProjects(pending);
  const ids = [];
  for (const [name, id] of Object.entries(done)) {
    const repo = `${conn.owner}/${name}`;
    fillRepo(conn, repo, name.slice(-2));
    call('POST', `${P}/studio-artifact-ingest/v1/sync`, {
      route: 'ai.sync',
      headers: { 'Idempotency-Key': `${name}-${cfg.runId}` },
      body: {
        provider: conn.provider,
        base_url: conn.base_url,
        secret_ref: conn.secret_ref,
        repo_full_path: repo,
        project_id: id,
        workspace_id: ws,
        repo_dir: name,
      },
      expect: [200, 202],
    });
    ids.push(id);
    console.log(`seeded ${name} with ${FILES} files and ${PRS} pull requests; ingest queued`);
  }
  return ids;
}

// The seeding runs in setup so that its result reaches handleSummary
// (as setup_data), which is the only place k6 can write a file from.
export function setup() {
  if (!cfg.allowWrites) exec.test.abort('seed writes: set ALLOW_WRITES=1');
  preflight({ 'org.rollups': () => orgs.rollups() });
  const ws = workspace();
  // `cfg.workspace` is what the document routes put in their path.
  cfg.workspace = ws;
  const typeKeys = items(docs.types())
    .map((t) => t && (t.key || t.type_key))
    .filter(Boolean);
  if (!typeKeys.length) console.warn('the workspace lists no document types; documents are skipped');

  const pending = {};
  const number = {};
  for (let n = 1; n <= PROJECTS; n += 1) {
    const name = `${PREFIX}seed-${pad(n, 2)}`;
    number[name] = n;
    const run = askProject(ws, name);
    if (run) pending[name] = run;
  }
  const done = awaitProjects(pending);
  const ids = [];
  for (const [name, id] of Object.entries(done)) {
    fillProject(id, number[name], typeKeys);
    ids.push(id);
  }
  console.log(`seed: ${ids.length}/${PROJECTS} projects with documents`);
  const repoIds = REPOS ? seedRepos(ws) : [];
  if (REPOS) console.log(`seed: ${repoIds.length}/${REPO_PROJECTS} projects with repositories`);
  if (!ids.length && !repoIds.length) exec.test.abort('no project was seeded');
  return { ws, ids: [...repoIds, ...ids] };
}

export default function () {}

export function handleSummary(data) {
  const seeded = data.setup_data || { ws: '', ids: [] };
  const env = `WORKSPACE_ID=${seeded.ws}\nPROJECT_ID=${seeded.ids[0] || ''}\nPROJECT_IDS=${seeded.ids.join(',')}\n`;
  return { stdout: `seed.env written (${seeded.ids.length} projects)\n`, [`${cfg.summaryDir}/seed.env`]: env };
}
