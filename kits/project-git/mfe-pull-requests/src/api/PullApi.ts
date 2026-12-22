import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';

export interface Check {
  name: string;
  state: string;
  url?: string | null;
}
export interface Pull {
  number: number;
  source: string;
  title: string;
  author?: string;
  provider: string;
  updated: string;
  reviewers: string[];
  checks: Check[] | null;
  state: string;
  sha: string;
  url: string;
  head: string;
  base: string;
}
export interface Note {
  author?: string;
  state?: string;
  body?: string;
}
export interface Detail extends Pull {
  discussion: { reviews: Note[]; comments: Note[] };
}
export interface Diff {
  sha: string;
  diff: {
    files: { path: string; additions: number | null; deletions: number | null }[];
    truncated: boolean;
    patch: string;
  };
}
export interface Listing {
  items: Pull[];
  unavailable: string[];
  sources: {
    source: string;
    repo: string;
    provider: string;
    protection?: { branch: string; restricted: boolean; required_approvals: number } | null;
  }[];
}
export interface Answer<T> {
  result: T;
  merge_through_studio: boolean;
  can_manage: boolean;
  refusal?: string;
  effective_rules?: {
    scope: string;
    rules: { principal: string; effect: string; conditions: Record<string, unknown> }[];
  }[];
}
export interface Target {
  project_id: string;
  source: string;
  number: number;
}
export interface Change extends Target {
  sha: string;
  event?: string;
  body?: string;
  style?: string;
}
const writes = {
  comment: '/studio-connector/v1/pull-requests/comment',
  review: '/studio-connector/v1/pull-requests/review',
  merge: '/studio-connector/v1/pull-requests/merge',
};
const params = (target: Target) => new URLSearchParams({ ...target, number: String(target.number) }).toString();

export class PullApi extends BaseApiService {
  constructor() {
    const protocol = new RestProtocol({ timeout: 120000 });
    super({ baseURL: '/cf' }, protocol, new RestEndpointProtocol(protocol));
  }
  readonly list = this.protocol(RestEndpointProtocol).queryWith<Answer<Listing>, { project: string; page: number }>(
    ({ project, page }) =>
      `/studio-connector/v1/pull-requests/list?project_id=${encodeURIComponent(project)}&page=${page}`,
  );
  readonly get = this.protocol(RestEndpointProtocol).queryWith<Answer<Detail>, Target>(
    (q) => `/studio-connector/v1/pull-requests/get?${params(q)}`,
  );
  readonly diff = this.protocol(RestEndpointProtocol).queryWith<Answer<Diff>, Target>(
    (q) => `/studio-connector/v1/pull-requests/diff?${params(q)}`,
  );
  change(action: 'comment' | 'review' | 'merge') {
    return this.protocol(RestEndpointProtocol).mutation<Answer<Pull>, Change>('POST', writes[action]);
  }
  policy() {
    return this.protocol(RestEndpointProtocol).mutation<
      Answer<null>,
      { project_id: string; merge_through_studio?: boolean; source?: string; required_approvals?: number }
    >('POST', `/studio-connector/v1/pull-requests/policy-set`);
  }
  open(project: string, source: string) {
    return this.protocol(RestEndpointProtocol).mutation<
      { number: number; url?: string },
      { head: string; base?: string; title: string }
    >(
      'POST',
      `/studio-connector/v1/sources/${encodeURIComponent(source)}/pull-requests?project_id=${encodeURIComponent(project)}`,
    );
  }
}
