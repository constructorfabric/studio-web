/**
 * Assembly Domain - API Service
 *
 * `studio-assembly`: what is deployed here, for About this Studio (user menu)
 * and a bug report. The portal's own build is not the backend's to say: it is
 * the image's `/version.json` (`layout/buildVersions.ts`).
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';

export const ASSEMBLY_API_BASE_URL = '/cf/studio-assembly/v1';

/** `AssemblyBuildDto`: what the backend was built from. Null fields: a local build. */
export interface BackendBuild {
  commit?: string | null;
  /** The branch or tag CI built (`main`, `v0.4.0`). */
  source_ref?: string | null;
  /** RFC 3339. */
  built_at?: string | null;
  version: string;
  features: string[];
}

/** `AssemblyChartDto`. */
export interface DeployedChart {
  name?: string | null;
  version?: string | null;
  app_version?: string | null;
  revision?: number | null;
}

/** `AssemblyKitDto`: a kit the deployment runs. */
export interface DeployedKit {
  slug: string;
  version?: string | null;
  /** `required`, `default` or `optional`. */
  level: string;
}

/** `AssemblyImageDto`: an image without its registry host. */
export interface DeployedImage {
  /** `backend`, `frontend`, `session` or `keycloak`. */
  component: string;
  /** For `session`: the IDE runtime (`theia`, `vscode`). */
  runtime?: string | null;
  name: string;
  tag?: string | null;
  digest?: string | null;
}

/** `AssemblyUpstreamDto`: a pin of the platform release. */
export interface Upstream {
  name: string;
  version?: string | null;
  commit?: string | null;
}

/** `AssemblyVersionsDto`: `GET /versions`. */
export interface DeployedVersions {
  backend: BackendBuild;
  /** Null where no Helm chart deployed the backend. */
  chart?: DeployedChart | null;
  edition: string;
  kits: DeployedKit[];
  images: DeployedImage[];
  upstreams: Upstream[];
}

export class AssemblyApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: ASSEMBLY_API_BASE_URL }, restProtocol, restEndpoints);
  }

  /** What is deployed: the build of every component the backend can name. */
  readonly versions = this.protocol(RestEndpointProtocol).query<DeployedVersions>('/versions');
}
