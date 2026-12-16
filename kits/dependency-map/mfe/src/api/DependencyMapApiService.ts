/**
 * What the Dependency map kit calls: studio-dependency-map, through the
 * gateway (`/cf`). Every route takes `?project_id=`.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type { DependencyMap } from './types';

const BASE = '/studio-dependency-map/v1';

export function mapPath({ projectId }: { projectId: string }): string {
  return `${BASE}/map?${new URLSearchParams({ project_id: projectId }).toString()}`;
}

export class DependencyMapApiService extends BaseApiService {
  constructor() {
    // A first read lists and reads every repository's manifests: seconds.
    const restProtocol = new RestProtocol({ timeout: 60000 });
    super({ baseURL: '/cf' }, restProtocol, new RestEndpointProtocol(restProtocol));
  }

  /** The project's map, read from its repositories at the synced commits. */
  readonly map = this.protocol(RestEndpointProtocol).queryWith<DependencyMap, { projectId: string }>(mapPath);
}
