// graph-hot: one expensive graph route at a time, open model, step ramp.
//
// HOT_ROUTE names the route (the runner runs this script once per route in
// HOT_ROUTES, so an abort on one route does not stop the next). The arrival
// rate climbs through STEPS (iterations per second, default 1,2,5,10,25);
// the step where p95 bends or errors start is the knee, read from the
// per-step table of the summary.
//
// Read-only. ai.search is in the catalogue but not in the default list: each
// call embeds the query with the configured provider.
import { defaultSteps, needIds, options as opts, preflight, summary, tagStep } from '../lib/common.js';
import { ai, dm, docs, orgs } from '../lib/routes.js';

needIds('ORG_ID', 'PROJECT_ID');
defaultSteps('1,2,5,10,25');

export const HOT = {
  // GET /objects drains every page of the type before it pages (unbounded).
  'dm.objects': () => dm.objects(),
  // 1 graph read per request with no TTL (model_current), plus uncached user reads.
  'dm.types': () => dm.types(),
  // Drains the object-type nodes of every model the tenant ran.
  'dm.model_graph': () => dm.modelGraph(),
  // Up to 10k rows read for 500, then ceil(n/250) traversals.
  'dm.objects_graph': () => dm.objectsGraph(500),
  // The fan-out: per-project scans when the read model is not filled.
  'dm.query_projects': () => dm.queryProjects(),
  'dm.query': () => dm.query(),
  // 4 unbounded node scans in scope plus every edge of the organization, per page.
  'ai.edges': () => ai.edges(),
  // `q` leaves the paged path: every node of the type in scope.
  'ai.nodes_q': () => ai.nodesQ(),
  // Every pull request and commit in scope, folded in memory.
  'ai.source_activity': () => ai.sourceActivity(),
  // Every binding, document and file node of the project.
  'docs.spec_rows': () => docs.specRows(),
  // Single-flighted 30 s cache: should stay flat, a control.
  'org.rollups': () => orgs.rollups(),
  // 60 s cache without single-flight: concurrent misses each compute.
  'org.metrics': () => orgs.metrics('30d'),
  // Hybrid search: embedding call + one get_node per hit.
  'ai.search': () => ai.search(),
};

const route = __ENV.HOT_ROUTE || 'dm.types';
if (!HOT[route]) throw new Error(`HOT_ROUTE=${route} is not one of: ${Object.keys(HOT).join(', ')}`);

export const options = opts({ mode: 'arrival', routes: [route], maxVUs: Number(__ENV.MAX_VUS || 0) || undefined });

export function setup() {
  return { enabled: preflight({ [route]: HOT[route] }) };
}

export default function () {
  tagStep();
  HOT[route]();
}

export const handleSummary = summary(`graph-hot-${route}`);
