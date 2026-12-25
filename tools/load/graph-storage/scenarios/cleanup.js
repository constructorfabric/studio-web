// cleanup: delete what studio-author created.
//
// Finds every project of WORKSPACE_ID whose name starts with
// loadtest-<RUN_ID>- (or, with CLEANUP_ALL=1, with loadtest-), deletes its
// documents (so their graph objects are marked deleted), then deletes the
// project. Prints what it deleted. Needs ALLOW_WRITES=1, ORG_ID,
// WORKSPACE_ID; a token whose holder may restructure the organization.
//
// Deleting a project removes its tenant, not every graph object written
// under it: see README.md, "What cleanup leaves behind".
import exec from 'k6/execution';
import { PREFIX, call, cfg, items, needIds, preflight } from '../lib/common.js';
import { API_PREFIX as P, docs, orgs } from '../lib/routes.js';

needIds('ORG_ID', 'WORKSPACE_ID');

export const options = {
  scenarios: { cleanup: { executor: 'shared-iterations', vus: 1, iterations: 1, maxDuration: '30m', exec: 'default' } },
  thresholds: {},
  userAgent: 'studio-load-kit/1 (k6)',
};

export function setup() {
  if (!cfg.allowWrites) exec.test.abort('cleanup deletes: set ALLOW_WRITES=1');
  preflight({ 'org.rollups': () => orgs.rollups({ workspace_id: cfg.workspace }) });
}

export default function () {
  const prefix = __ENV.CLEANUP_ALL === '1' ? PREFIX : `${PREFIX}${cfg.runId}-`;
  if (prefix === PREFIX) console.warn(`CLEANUP_ALL=1: every project named ${PREFIX}* in the workspace goes`);
  const rows = items(orgs.rollups({ workspace_id: cfg.workspace }));
  const doomed = rows.filter((r) => r && r.kind === 'project' && typeof r.name === 'string' && r.name.startsWith(prefix));
  console.log(`${doomed.length} project(s) named ${prefix}*`);
  let deleted = 0;
  for (const p of doomed) {
    // Documents first, a page at a time, until none is left.
    for (let page = 0; page < 50; page += 1) {
      const list = items(docs.list(p.id));
      if (!list.length) break;
      for (const d of list) docs.remove(d.id || d.document_id);
    }
    const res = call('DELETE', `${P}/studio-organizations/v1/projects`, {
      route: 'org.project_delete',
      query: { project_id: p.id, organization_id: cfg.org },
      expect: [200, 204, 404],
    });
    if (res.status < 300 || res.status === 404) {
      deleted += 1;
      console.log(`deleted ${p.name}`);
    } else {
      console.error(`could not delete ${p.name}: ${res.status} ${String(res.body).slice(0, 200)}`);
    }
  }
  console.log(`cleanup: ${deleted}/${doomed.length} deleted`);
  if (deleted < doomed.length) exec.test.fail('some projects were not deleted');
}

export function handleSummary() {
  return { stdout: '' };
}
