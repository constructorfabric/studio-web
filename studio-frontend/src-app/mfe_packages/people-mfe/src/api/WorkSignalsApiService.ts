/**
 * Where somebody works, as other kits' gears know it: the open pull requests
 * and the activity of a project's repositories (the artifact graph, which the
 * project-git kit brings) and Insight's per-person figures. Each is optional:
 * People is a core screen and draws without any of them (ADR-0079 §1), so
 * `useOrgActivity` asks only where the kit is there and reads an absent one
 * (`kitAbsent`) as nothing to show, not a failure. Out of mfe-shared, so no
 * core package names these gears.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type { ActivityEvent, OpenPullRequest } from '@constructor-studio/mfe-shared';

const q = (params: Record<string, string>) => new URLSearchParams(params).toString();

/** The kit whose gear holds the open pull requests and the activity feed. */
export const GIT_KIT = 'project-git';
/** The kit name Insight's figures come with, for the absent state. */
export const INSIGHT_KIT = 'insight';

export class WorkSignalsApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    super({ baseURL: '/cf' }, restProtocol, new RestEndpointProtocol(restProtocol));
  }

  readonly openPullRequests = this.protocol(RestEndpointProtocol).queryWith<
    { items: OpenPullRequest[]; total?: number },
    { projectId: string }
  >(({ projectId }) => `/studio-artifact-ingest/v1/open-pull-requests?${q({ project_id: projectId })}`);

  readonly activityFeed = this.protocol(RestEndpointProtocol).queryWith<
    { items: ActivityEvent[]; total?: number },
    { projectId: string }
  >(({ projectId }) => `/studio-artifact-ingest/v1/activity?${q({ project_id: projectId })}`);

  /** Insight's figures for the organization's members' git accounts: the
   *  ones they confirmed of `logins`, asked by the server. */
  readonly insightPeople = this.protocol(RestEndpointProtocol).mutation<
    InsightPeopleFigures,
    { organization_id: string; logins: string[]; days: number }
  >('POST', '/studio-insight/v1/people/figures');
}

/** `POST /studio-insight/v1/people/figures`. */
export interface InsightPeopleFigures {
  /** The logins asked about: the confirmed ones of those given. */
  logins: string[];
  authored: Record<string, unknown>[];
  reviewed: Record<string, unknown>[];
  truncated: boolean;
}
