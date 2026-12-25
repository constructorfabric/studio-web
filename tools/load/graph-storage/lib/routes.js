// The Studio routes the scenarios call, one function per route, each tagged
// with a stable route name. Costs are summarised in README.md ("Route cost
// map"); the code reasons are cited there.
import { call, cfg, items, pick } from './common.js';

const P = (__ENV.API_PREFIX === undefined ? '/cf' : __ENV.API_PREFIX).replace(/\/+$/, '');
const org = () => ({ organization_id: cfg.org || undefined });

export function project() {
  return pick(cfg.projects) || cfg.project;
}

// ------------------------------------------------------------ organizations

export const orgs = {
  capabilities: () => call('GET', `${P}/studio-organizations/v1/capabilities`, { route: 'org.capabilities' }),
  rollups: (q = {}) =>
    call('GET', `${P}/studio-organizations/v1/rollups`, { route: 'org.rollups', query: { ...org(), ...q } }),
  overview: () => call('GET', `${P}/studio-organizations/v1/overview`, { route: 'org.overview', query: org() }),
  metrics: (range = '7d') =>
    call('GET', `${P}/studio-organizations/v1/metrics`, { route: 'org.metrics', query: { ...org(), range } }),
  projectStatus: (p = project()) =>
    call('GET', `${P}/studio-organizations/v1/project-status`, { route: 'org.project_status', query: { project_id: p } }),
  projectSettings: (p = project()) =>
    call('GET', `${P}/studio-organizations/v1/project-settings`, {
      route: 'org.project_settings',
      query: { project_id: p },
    }),
  creationTypes: () =>
    call('GET', `${P}/studio-organizations/v1/project-creation-types`, {
      route: 'org.creation_types',
      query: org(),
    }),
};

// ------------------------------------------------------------- domain model

export const dm = {
  types: () => call('GET', `${P}/studio-domain-model/v1/types`, { route: 'dm.types', query: org() }),
  relations: () => call('GET', `${P}/studio-domain-model/v1/relations`, { route: 'dm.relations', query: org() }),
  typeCounts: () =>
    call('GET', `${P}/studio-domain-model/v1/type-counts`, { route: 'dm.type_counts', query: org() }),
  modelGraph: () =>
    call('GET', `${P}/studio-domain-model/v1/model/graph`, { route: 'dm.model_graph', query: org() }),
  objects: (type = __ENV.DM_TYPE || 'project', limit = 50) =>
    call('GET', `${P}/studio-domain-model/v1/objects`, {
      route: 'dm.objects',
      query: { ...org(), type, limit },
    }),
  objectsGraph: (limit = 500) =>
    call('GET', `${P}/studio-domain-model/v1/objects/graph`, {
      route: 'dm.objects_graph',
      query: { ...org(), limit },
    }),
  // The portal's and the MCP tool's query: one type, a page, one include.
  query: (body) =>
    call('POST', `${P}/studio-domain-model/v1/query`, {
      route: 'dm.query',
      query: org(),
      body: body || { type: __ENV.DM_TYPE || 'project', limit: 50 },
    }),
  // The fan-out shape: the same query over every project id we were given.
  queryProjects: () =>
    call('POST', `${P}/studio-domain-model/v1/query`, {
      route: 'dm.query_projects',
      query: org(),
      body: { type: __ENV.DM_PROJECT_TYPE || 'repository-file', project_ids: cfg.projects.slice(0, 200), limit: 50 },
    }),
  queryInclude: () =>
    call('POST', `${P}/studio-domain-model/v1/query`, {
      route: 'dm.query_include',
      query: org(),
      body: { type: 'project', limit: 50, include: JSON.parse(__ENV.DM_INCLUDE || '{}') },
    }),
};

// ---------------------------------------------------------- artifact ingest

export const ai = {
  nodes: (p = project(), type = 'issue') =>
    call('GET', `${P}/studio-artifact-ingest/v1/nodes`, {
      route: 'ai.nodes',
      query: { scope: p, type, sort: 'updated', limit: 50 },
    }),
  // `q` takes the read off the paged path: every node of the type in scope.
  nodesQ: (p = project()) =>
    call('GET', `${P}/studio-artifact-ingest/v1/nodes`, {
      route: 'ai.nodes_q',
      query: { scope: p, q: __ENV.SEARCH_TEXT || 'a', limit: 50 },
    }),
  edges: (p = project()) =>
    call('GET', `${P}/studio-artifact-ingest/v1/edges`, { route: 'ai.edges', query: { scope: p, limit: 50 } }),
  activity: (p = project(), cursor) =>
    call('GET', `${P}/studio-artifact-ingest/v1/activity`, {
      route: 'ai.activity',
      query: { project_id: p, limit: 30, cursor },
    }),
  sourceActivity: (p = project()) =>
    call('GET', `${P}/studio-artifact-ingest/v1/source-activity`, {
      route: 'ai.source_activity',
      query: { scope: p, days: 30 },
    }),
  // Calls the embedding provider once per request: off unless named.
  search: () =>
    call('POST', `${P}/studio-artifact-ingest/v1/search`, {
      route: 'ai.search',
      body: { text: __ENV.SEARCH_TEXT || 'service', limit: 20 },
    }),
};

// ---------------------------------------------------------------- documents

const ws = () => cfg.workspace;

export const docs = {
  list: (p = project()) =>
    call('GET', `${P}/studio-documents/v1/workspaces/${ws()}/projects/${p}/documents`, {
      route: 'docs.list',
      query: { limit: 50 },
    }),
  get: (id) => call('GET', `${P}/studio-documents/v1/workspaces/${ws()}/documents/${id}`, { route: 'docs.get' }),
  bindings: (p = project()) =>
    call('GET', `${P}/studio-documents/v1/workspaces/${ws()}/projects/${p}/document-bindings`, {
      route: 'docs.bindings',
      query: { limit: 50 },
    }),
  types: () => call('GET', `${P}/studio-documents/v1/workspaces/${ws()}/types`, { route: 'docs.types' }),
  specRows: (p = project()) =>
    call('GET', `${P}/studio-documents/v1/spec-rows`, { route: 'docs.spec_rows', query: { project_id: p } }),
  stageStatus: (p = project()) =>
    call('GET', `${P}/studio-documents/v1/workspaces/${ws()}/projects/${p}/stage-status`, {
      route: 'docs.stage_status',
    }),
  create: (p, body) =>
    call('POST', `${P}/studio-documents/v1/workspaces/${ws()}/projects/${p}/documents`, {
      route: 'docs.create',
      body,
      expect: [200, 201],
    }),
  update: (id, body) =>
    call('PUT', `${P}/studio-documents/v1/workspaces/${ws()}/documents/${id}`, { route: 'docs.update', body }),
  remove: (id) =>
    call('DELETE', `${P}/studio-documents/v1/workspaces/${ws()}/documents/${id}`, {
      route: 'docs.delete',
      expect: [200, 204, 404],
    }),
};

export function firstDocumentId(p = project()) {
  const list = items(docs.list(p));
  const d = pick(list);
  return d && (d.id || d.document_id);
}

// ---------------------------------------------------------- spec mapping

export const mapping = {
  plan: (p = project()) =>
    call('GET', `${P}/studio-spec-mapping/v1/plan`, { route: 'mapping.plan', query: { project_id: p } }),
  decisions: (p = project()) =>
    call('GET', `${P}/studio-spec-mapping/v1/decisions`, { route: 'mapping.decisions', query: { project_id: p } }),
};

// ---------------------------------------------------------------------- MCP

let rpcId = 0;
export function mcp(method, params, route) {
  rpcId += 1;
  return call('POST', `${P}/studio-mcp/v1/messages`, {
    route: route || `mcp.${method === 'tools/call' ? params.name : method.replace('/', '_')}`,
    body: { jsonrpc: '2.0', id: rpcId, method, ...(params ? { params } : {}) },
  });
}

/** A tools/call whose JSON-RPC answer is not an error (HTTP 200 alone is not enough). */
export function mcpOk(res) {
  try {
    const b = res.json();
    return !b.error && !(b.result && b.result.isError);
  } catch (_) {
    return false;
  }
}

export { P as API_PREFIX };
