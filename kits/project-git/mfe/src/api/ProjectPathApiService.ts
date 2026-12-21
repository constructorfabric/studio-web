/**
 * The project's path, as the Git kit draws it on the Overview: the status the
 * core keeps for every project (`GET /studio-organizations/v1/project-status`),
 * read for its `stages` (and, from a server before them, its `path`).
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type { StatusPathStep } from '@constructor-studio/mfe-shared/path';

/** The part of a project's status the path needs. */
export interface ProjectPathStatus {
  stages?: unknown;
  path?: StatusPathStep[] | null;
}

export class ProjectPathApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: '/cf/studio-organizations/v1' }, restProtocol, restEndpoints);
  }

  readonly status = this.protocol(RestEndpointProtocol).queryWith<ProjectPathStatus, { projectId: string }>(
    ({ projectId }) => `/project-status?${new URLSearchParams({ project_id: projectId })}`
  );
}
