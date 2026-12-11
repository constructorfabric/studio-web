/**
 * A project's phase (the built-in Project lifecycle kit, ADR-0068 §7): read,
 * and moved along the lifecycle the kit declares. Served by the kit's own
 * function on studio-kits' router (`project_lifecycle`), which a deployment
 * that does not run the kit does not mount.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';

export interface PhaseMove {
  transition: string;
  to: string;
}

export interface ProjectPhase {
  project_id: string;
  installed: boolean;
  phase: string | null;
  phase_owner: string | null;
  phase_since: string | null;
  states: string[];
  next: PhaseMove[];
}

export class ProjectPhaseApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: '/cf/studio-kits/v1' }, restProtocol, restEndpoints);
  }

  readonly phase = this.protocol(RestEndpointProtocol).queryWith<ProjectPhase, { projectId: string }>(
    ({ projectId }) => `/project-phase?${new URLSearchParams({ project_id: projectId })}`
  );

  setPhase(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<ProjectPhase, { phase: string; owner?: string }>(
      'PUT',
      `/project-phase?${new URLSearchParams({ project_id: projectId })}`
    );
  }
}
