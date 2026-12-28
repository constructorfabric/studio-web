// glasshouse-session: what an IDE session and its agent ask of Studio.
//
// Inside a Glasshouse session the IDE and the agent reach Studio through the
// session gate's /studio-api/*, which forwards to the gateway's /cf/* with
// the person's own bearer token (kits/ide/theia/docker/entrypoint.sh). So
// from Studio's side a session is the person's token calling the same
// routes, and this scenario calls them directly: BASE_URL is the Studio
// gateway, not a session URL.
//
// One VU is one session: on open, the spec documents and MCP tools/list;
// then a loop of agent turns, each a few MCP tool calls that read the graph
// (domain_model_query, project_activity, build_list), a spec document read,
// and an artifact listing.
//
// Audit pressure, opt-in (GLASSHOUSE_AUDIT=1, needs ALLOW_WRITES=1): each
// turn also posts an agent refusal (POST /studio-theia/v1/agent-refusals),
// the noted audit event the Glasshouse guard writes; it needs no live
// session. `model.called` is not written by any code today (ADR-0092 D11
// only), and `model_request.checked` needs a provider key on a real model
// route, so neither is exercised. Gated (blocking) audit events come only
// from administrative writes (kit installs, boundary policy, platform
// grants); this kit does not issue them.
//
// Needs: ORG_ID, WORKSPACE_ID, PROJECT_ID.
import { Rate } from 'k6/metrics';
import { call, cfg, currentPhase, defaultSteps, needIds, options as opts, preflight, summary, tagStep, think, items, pick } from '../lib/common.js';
import { API_PREFIX as P, ai, docs, mcp, mcpOk, project } from '../lib/routes.js';

needIds('ORG_ID', 'WORKSPACE_ID', 'PROJECT_ID');
defaultSteps('1,5,10,25,50');

const toolErrors = new Rate('mcp_tool_errors');

const audit = __ENV.GLASSHOUSE_AUDIT === '1' && cfg.allowWrites;

function tool(name, args) {
  const res = mcp('tools/call', { name, arguments: args });
  toolErrors.add(!mcpOk(res), { route: `mcp.${name}`, phase: currentPhase() });
  return res;
}

const TOOLS = {
  'mcp.domain_model_query': () => tool('domain_model_query', { type: __ENV.DM_TYPE || 'project', project_id: project(), limit: 50 }),
  'mcp.project_activity': () => tool('project_activity', { project_id: project(), kind: 'all', limit: 50 }),
  'mcp.build_list': () => tool('build_list', { project_id: project(), limit: 20 }),
  'mcp.domain_model_types': () => tool('domain_model_types', {}),
};

function refusal() {
  return call('POST', `${P}/studio-theia/v1/agent-refusals`, {
    route: 'theia.agent_refusal',
    // target is one of path, command, url, none (kits/ide/backend/src/rest.rs AgentRefusalRequest).
    body: { workspace_id: cfg.workspace, rule: 'internet', tool: 'webfetch', target: 'url', count: 1 },
    expect: [200, 202, 204],
  });
}

const ROUTES = [
  'mcp.tools_list',
  ...Object.keys(TOOLS),
  'docs.list',
  'docs.get',
  'ai.nodes',
  ...(audit ? ['theia.agent_refusal'] : []),
];
export const options = opts({ mode: 'vus', routes: ROUTES });
options.thresholds['mcp_tool_errors{phase:load}'] = [{ threshold: `rate<${cfg.maxErrorRate}`, abortOnFail: true, delayAbortEval: '20s' }];

export function setup() {
  const probes = {
    'mcp.tools_list': () => mcp('tools/list'),
    'docs.list': () => docs.list(),
    'ai.nodes': () => ai.nodes(undefined, 'file'),
  };
  for (const [route, fn] of Object.entries(TOOLS)) {
    probes[route] = () => {
      const res = fn();
      // A tool the session cannot use answers 200 with isError: leave it out,
      // saying why.
      if (mcpOk(res)) return res;
      let msg = '';
      try {
        const b = res.json();
        msg = JSON.stringify((b.error && b.error.message) || (b.result && b.result.content) || b).slice(0, 200);
      } catch (_) {
        msg = String(res.body).slice(0, 200);
      }
      return { status: 422, body: JSON.stringify({ reason: `tool error: ${msg}` }) };
    };
  }
  if (audit) probes['theia.agent_refusal'] = refusal;
  return { enabled: preflight(probes) };
}

let opened = false;
let docIds = [];

export default function (data) {
  tagStep();
  const on = data.enabled;
  if (!opened) {
    opened = true;
    if (on['mcp.tools_list']) mcp('tools/list');
    if (on['docs.list']) docIds = items(docs.list()).map((d) => d.id || d.document_id).filter(Boolean);
    think(1);
  }
  // One agent turn: a few tool calls, a document, a listing.
  const calls = 2 + Math.floor(Math.random() * 3);
  const live = Object.keys(TOOLS).filter((r) => on[r]);
  for (let i = 0; i < calls && live.length; i += 1) {
    TOOLS[pick(live)]();
    think(0.5);
  }
  const id = pick(docIds);
  if (id && on['docs.list']) docs.get(id);
  if (on['ai.nodes']) ai.nodes(undefined, 'file');
  if (audit && on['theia.agent_refusal']) refusal();
  // The person reads the answer before the next turn.
  think(3);
}

export const handleSummary = summary('glasshouse-session');
