// studio-browse: people reading Studio's portal. Read-only.
//
// One VU is one person clicking through the organization's Overview, a
// project's screens (status, activity, issues, documents, bindings, specs)
// and the model screens, with think time between screens. The mix is
// weighted towards what the portal opens most; routes the stand cannot
// serve are dropped by the preflight probe.
//
// Needs: BASE_URL, TOKEN_FILE (or TOKEN), ORG_ID, WORKSPACE_ID, PROJECT_ID
// (PROJECT_IDS=a,b,c spreads the reads over several projects).
import { group } from 'k6';
import { defaultSteps, needIds, options as opts, preflight, summary, tagStep, think, weighted, items, pick } from '../lib/common.js';
import { ai, dm, docs, orgs, mapping } from '../lib/routes.js';

needIds('ORG_ID', 'WORKSPACE_ID', 'PROJECT_ID');
defaultSteps('1,5,10,25,50');

// [route, weight, screen]
const MIX = [
  ['org.rollups', 10, () => orgs.rollups()],
  ['org.overview', 6, () => orgs.overview()],
  ['org.metrics', 2, () => orgs.metrics('7d')],
  ['org.project_status', 8, () => orgs.projectStatus()],
  ['ai.activity', 10, () => ai.activity()],
  ['ai.nodes', 8, () => ai.nodes(undefined, 'issue')],
  ['ai.source_activity', 3, () => ai.sourceActivity()],
  ['docs.list', 10, () => docList()],
  ['docs.bindings', 6, () => docs.bindings()],
  ['docs.spec_rows', 3, () => docs.specRows()],
  ['docs.stage_status', 3, () => docs.stageStatus()],
  ['dm.type_counts', 4, () => dm.typeCounts()],
  ['dm.types', 4, () => dm.types()],
  ['dm.query', 8, () => dm.query()],
  ['mapping.plan', 2, () => mapping.plan()],
];

// Opening the documents list usually opens one document next.
function docList() {
  const res = docs.list();
  const d = pick(items(res));
  if (d && (d.id || d.document_id) && Math.random() < 0.6) {
    think(0.3);
    docs.get(d.id || d.document_id);
  }
  return res;
}

const ROUTES = [...MIX.map(([r]) => r), 'docs.get'];
export const options = opts({ mode: 'vus', routes: ROUTES });

export function setup() {
  const probes = {};
  for (const [route, , fn] of MIX) probes[route] = fn;
  return { enabled: preflight(probes) };
}

export default function (data) {
  tagStep();
  // A session: the overview first, then a handful of screens.
  group('session', () => {
    if (data.enabled['org.rollups']) orgs.rollups();
    think(1);
    const screens = 4 + Math.floor(Math.random() * 5);
    for (let i = 0; i < screens; i += 1) {
      const [, , fn] = weighted(MIX, data.enabled);
      fn();
      think(1);
    }
  });
}

export const handleSummary = summary('studio-browse');
