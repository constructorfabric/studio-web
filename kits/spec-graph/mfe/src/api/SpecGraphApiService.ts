/**
 * What the Spec graph kit calls: its gear, studio-spec-graph. Every route takes `?project_id=`.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type {
  Calibration,
  Decision,
  FactDot,
  Facts,
  GraphNode,
  Metrics,
  Neighbors,
  Ontology,
  Picture,
  SearchHit,
  SharedConcept,
  OpenPullRequest,
  ProfileInference,
  RuleOverride,
  ProfileView,
  Review,
  ReviewRecord,
  Run,
  Verdict,
  SpecGraphCheck,
  SpecGraphFindingList,
  SpecGraphProject,
} from './types';

const q = (params: Record<string, string>) => new URLSearchParams(params).toString();
const BASE = '/studio-spec-graph/v1';

export class SpecGraphApiService extends BaseApiService {
  constructor() {
    // A check reads the repository and runs every rule: seconds, not minutes.
    const restProtocol = new RestProtocol({ timeout: 60000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: '/cf' }, restProtocol, restEndpoints);
  }

  readonly project = this.protocol(RestEndpointProtocol).queryWith<SpecGraphProject, { projectId: string }>(
    ({ projectId }) => `${BASE}/project?${q({ project_id: projectId })}`
  );

  readonly findings = this.protocol(RestEndpointProtocol).queryWith<
    SpecGraphFindingList,
    { projectId: string; dismissed?: boolean }
  >(
    ({ projectId, dismissed }) =>
      `${BASE}/findings?${q({ project_id: projectId, limit: '500', ...(dismissed ? { dismissed: 'true' } : {}) })}`
  );

  /** Every deterministic finding now, at the project's branch. */
  check(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<SpecGraphCheck, Record<string, never>>(
      'POST',
      `${BASE}/checks?${q({ project_id: projectId })}`
    );
  }

  /** Which documents to read: the project's first Git source, at its branch. */
  setup(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<SpecGraphProject, { scope: string }>(
      'PUT',
      `${BASE}/project?${q({ project_id: projectId })}`
    );
  }

  /** Recorded in Application model's decision table; a dismissal also leaves checks and reviews. */
  decide(projectId: string, fingerprint: string) {
    return this.protocol(RestEndpointProtocol).mutation<
      unknown,
      { decision: Decision; rule: string; note?: string }
    >('POST', `${BASE}/findings/${encodeURIComponent(fingerprint)}/decision?${q({ project_id: projectId })}`);
  }

  /** Take a decision back, its label with it: a dismissed finding shows again. */
  undecide(projectId: string, fingerprint: string) {
    return this.protocol(RestEndpointProtocol).mutation<unknown, Record<string, never>>(
      'DELETE',
      `${BASE}/findings/${encodeURIComponent(fingerprint)}/decision?${q({ project_id: projectId })}`
    );
  }

  /** The project's open pull requests (Studio's sync of its repositories). */
  readonly openPullRequests = this.protocol(RestEndpointProtocol).queryWith<
    { items: OpenPullRequest[]; total: number },
    { projectId: string }
  >(({ projectId }) => `/studio-artifact-ingest/v1/open-pull-requests?${q({ project_id: projectId, limit: '200' })}`);

  /** A pull request's findings and threads; with the model, a run whose result holds them. */
  review(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<
      { review: Review | null; run: Run | null },
      { base: string; head: string; model: boolean; key?: string }
    >('POST', `${BASE}/reviews?${q({ project_id: projectId })}`);
  }

  /** A run; waits up to 5 s for it to end, so a page following it shows its progress as it goes. */
  readonly run = this.protocol(RestEndpointProtocol).queryWith<{ run: Run }, { projectId: string; runId: string }>(
    ({ projectId, runId }) => `${BASE}/runs/${encodeURIComponent(runId)}?${q({ project_id: projectId, wait: '5' })}`
  );

  /** The project's runs, newest first; a running one with its progress. */
  readonly runs = this.protocol(RestEndpointProtocol).queryWith<{ items: Run[]; total: number }, { projectId: string; job: string }>(
    ({ projectId, job }) => `${BASE}/runs?${q({ project_id: projectId, job, limit: '5' })}`
  );

  /** Start a long job: `index` (params.facts) or `prepare`. */
  startRun(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<
      { run: Run },
      { job: 'index' | 'prepare' | 'contradictions' | 'realization'; params?: Record<string, unknown>; key?: string }
    >('POST', `${BASE}/runs?${q({ project_id: projectId })}`);
  }

  /** The latest review of each pull request branch, to show again after a reload. */
  readonly reviews = this.protocol(RestEndpointProtocol).queryWith<{ items: ReviewRecord[]; total: number }, { projectId: string }>(
    ({ projectId }) => `${BASE}/reviews?${q({ project_id: projectId })}`
  );

  /** The project's Git sources (the first is the one the graph reads by default). */
  readonly sources = this.protocol(RestEndpointProtocol).queryWith<
    { items: { name: string }[] },
    { projectId: string }
  >(({ projectId }) => `/studio-git/v1/sources?${q({ project_id: projectId })}`);

  /** Search the project's graph (full text and vectors). */
  search(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<
      { answer: SearchHit[] | { hits?: SearchHit[] } },
      { query: string; limit?: number; types?: string[] }
    >('POST', `${BASE}/graph/search?${q({ project_id: projectId })}`);
  }

  readonly node = this.protocol(RestEndpointProtocol).queryWith<{ answer: GraphNode }, { projectId: string; key: string }>(
    ({ projectId, key }) => `${BASE}/graph/node?${q({ project_id: projectId, key })}`
  );

  readonly neighbors = this.protocol(RestEndpointProtocol).queryWith<
    { answer: Neighbors },
    { projectId: string; key: string }
  >(({ projectId, key }) => `${BASE}/graph/neighbors?${q({ project_id: projectId, key })}`);

  readonly facts = this.protocol(RestEndpointProtocol).queryWith<{ answer: Facts }, { projectId: string; key: string }>(
    ({ projectId, key }) => `${BASE}/graph/facts?${q({ project_id: projectId, key })}`
  );

  readonly sharedConcepts = this.protocol(RestEndpointProtocol).queryWith<
    { answer: { concepts: SharedConcept[] } },
    { projectId: string }
  >(({ projectId }) => `${BASE}/graph/shared-concepts?${q({ project_id: projectId })}`);

  readonly factMap = this.protocol(RestEndpointProtocol).queryWith<{ answer: { facts: FactDot[] } }, { projectId: string }>(
    ({ projectId }) => `${BASE}/graph/fact-map?${q({ project_id: projectId })}`
  );

  /** The graph around one node, `depth` hops out; `types` keeps only those of the nodes found. */
  readonly subgraph = this.protocol(RestEndpointProtocol).queryWith<
    { answer: Picture },
    { projectId: string; key: string; depth: number; types: string }
  >(({ projectId, key, depth, types }) =>
    `${BASE}/graph/subgraph?${q({ project_id: projectId, key, depth: String(depth), ...(types ? { types } : {}) })}`
  );

  /** The whole graph, or the nodes of `types` (comma-separated) and the edges between them. */
  readonly overview = this.protocol(RestEndpointProtocol).queryWith<{ answer: Picture }, { projectId: string; types: string }>(
    ({ projectId, types }) => `${BASE}/graph/overview?${q({ project_id: projectId, ...(types ? { types } : {}) })}`
  );

  /** The node and edge types, with the project's count of each node type. */
  readonly ontology = this.protocol(RestEndpointProtocol).queryWith<{ answer: Ontology }, { projectId: string }>(
    ({ projectId }) => `${BASE}/graph/ontology?${q({ project_id: projectId })}`
  );

  /** Stop a run: a queued one never starts, a running one's step is ended. */
  cancelRun(projectId: string, runId: string) {
    return this.protocol(RestEndpointProtocol).mutation<{ run: Run }, Record<string, never>>(
      'POST',
      `${BASE}/runs/${encodeURIComponent(runId)}/cancel?${q({ project_id: projectId })}`
    );
  }

  /** A label on a finding, for its rule's calibration: it neither hides nor records a decision. */
  label(projectId: string, fingerprint: string) {
    return this.protocol(RestEndpointProtocol).mutation<unknown, { verdict: Verdict; rule: string; note?: string }>(
      'PUT',
      `${BASE}/findings/${encodeURIComponent(fingerprint)}/label?${q({ project_id: projectId })}`
    );
  }

  readonly metrics = this.protocol(RestEndpointProtocol).queryWith<{ answer: Metrics }, { projectId: string }>(
    ({ projectId }) => `${BASE}/metrics?${q({ project_id: projectId })}`
  );

  readonly calibration = this.protocol(RestEndpointProtocol).queryWith<{ answer: Calibration }, { projectId: string }>(
    ({ projectId }) => `${BASE}/calibration?${q({ project_id: projectId })}`
  );

  /** Keep the project's rule overrides (an empty list clears them). */
  setRules(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<{ answer: unknown }, { rules: RuleOverride[] }>(
      'PUT',
      `${BASE}/rules?${q({ project_id: projectId })}`
    );
  }

  /** The project's profile in force, where each key came from, and the overrides kept. */
  readonly profile = this.protocol(RestEndpointProtocol).queryWith<{ answer: ProfileView }, { projectId: string }>(
    ({ projectId }) => `${BASE}/profile?${q({ project_id: projectId })}`
  );

  /** Keep the project's profile overrides (an empty object clears them). */
  setProfile(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<{ answer: unknown }, { overrides: Record<string, unknown> }>(
      'PUT',
      `${BASE}/profile?${q({ project_id: projectId })}`
    );
  }

  /** Work the profile out from the repository: a proposal, the evidence, what accepting would change. */
  inferProfile(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<{ answer: ProfileInference }, { effect?: boolean }>(
      'POST',
      `${BASE}/profile/infer?${q({ project_id: projectId })}`
    );
  }
}
