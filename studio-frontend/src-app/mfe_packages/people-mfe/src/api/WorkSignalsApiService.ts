/**
 * Where somebody works, as the kits know it: the projects' open pull requests
 * and what happened in them, through the core's work-signals port
 * (`GET /studio-user/v1/me/work-signals`, which asks every kit that applies to
 * the organization and names none), and Insight's per-person figures. Each is
 * optional: People is a core screen and draws without any of them (ADR-0079
 * §1). The port says which registrations apply (`providers`): none, and
 * nothing is read; an absent Insight (`kitAbsent`) is nothing to show, not
 * a failure.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type { ActivityEvent, OpenPullRequest } from '@constructor-studio/mfe-shared';

const q = (params: Record<string, string>) => new URLSearchParams(params).toString();

/**
 * The most projects one read of the work signals asks about: this page's own
 * batch size, under the port's limit of 50 projects a read (it refuses more).
 */
export const SIGNALS_PROJECTS = 40;

/** The kit name Insight's figures come with, for the absent state. */
export const INSIGHT_KIT = 'insight';

export class WorkSignalsApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    super({ baseURL: '/cf' }, restProtocol, new RestEndpointProtocol(restProtocol));
  }

  /** The projects' signals, from every registration that applies; with no project, which apply. */
  readonly workSignals = this.protocol(RestEndpointProtocol).queryWith<WorkSignals, { organizationId: string; projectIds: string[] }>(
    ({ organizationId, projectIds }) =>
      `/studio-user/v1/me/work-signals?${q({ organization_id: organizationId, ...(projectIds.length ? { project_ids: projectIds.join(',') } : {}) })}`
  );

  /** Insight's figures for the organization's members' git accounts: the
   *  ones they confirmed of `logins`, asked by the server. */
  readonly insightPeople = this.protocol(RestEndpointProtocol).mutation<
    InsightPeopleFigures,
    { organization_id: string; logins: string[]; days: number }
  >('POST', '/studio-insight/v1/people/figures');
}

/** A part of a project's signals a registration could not read. */
export interface WorkSignalUnread {
  provider: string;
  /** `open_pull_requests` or `events`. */
  part: string;
  detail: string;
}

/** `GET /studio-user/v1/me/work-signals`. */
export interface WorkSignals {
  /** The registrations that apply to the organization; none: no kit here knows. */
  providers: string[];
  projects: {
    project_id: string;
    open_pull_requests: OpenPullRequest[];
    events: ActivityEvent[];
    unread: WorkSignalUnread[];
  }[];
}

/** `POST /studio-insight/v1/people/figures`. */
export interface InsightPeopleFigures {
  /** The logins asked about: the confirmed ones of those given. */
  logins: string[];
  authored: Record<string, unknown>[];
  reviewed: Record<string, unknown>[];
  truncated: boolean;
}
