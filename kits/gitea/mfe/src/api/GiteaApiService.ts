/**
 * What the Gitea kit's section of Admin › Git spaces reads and writes:
 * studio-gitea's runner settings and each organization's runner (ADR-0090
 * §5, §8), and studio-connector's list of the Git spaces that are ready, the
 * organizations a runner can be provisioned for. A platform administrator's
 * alone: the gears refuse anybody else.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type { GitSpaceRequestListDto } from '@constructor-studio/mfe-shared';

/** Where provisioning reads the runner cluster and images from now. */
export type RunnerSettingsSource = 'stored' | 'environment' | 'none';

/**
 * The runner settings as a platform administrator reads them
 * (`GET /studio-gitea/v1/runner-settings`). Stored here, they win over the
 * deployment's environment variables, which apply only while nothing is
 * stored. The token is never answered: only whether one is kept.
 */
export interface RunnerSettings {
  source: RunnerSettingsSource;
  /** The cluster's API address, `https://` only. */
  cluster_url: string | null;
  /** The cluster's CA, PEM, as stored. */
  cluster_ca: string | null;
  /** The runner's image, pinned by digest. */
  runner_image: string | null;
  /** The image each job runs in, pinned by digest. */
  job_image: string | null;
  /** A deployer token is kept in credstore. */
  token_set: boolean;
  /** The deployment's `STUDIO_RUNNER_CLUSTER_*` variables are set (the fallback). */
  environment: boolean;
  /** RFC 3339. */
  updated_at: string | null;
  /** The subject who saved them. */
  updated_by: string | null;
}

/** What a platform administrator saves (`PUT`): the whole of it, the token only when it changes. */
export interface RunnerSettingsBody {
  cluster_url: string;
  cluster_ca: string;
  /** Write-only: omitted keeps the token kept; required while none is. */
  cluster_token?: string;
  runner_image: string;
  job_image: string;
}

/** An organization's runner (`GET /studio-gitea/v1/runners`): its namespace, how many registered, whether it runs. */
export interface RunnerStatus {
  namespace: string;
  ready: boolean;
  registered: number;
}

const q = (params: Record<string, string>) => new URLSearchParams(params).toString();

export class GiteaApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    // The gateway prefix: every path below names its gear.
    super({ baseURL: '/cf' }, restProtocol, restEndpoints);
  }

  /** The runner settings and where provisioning reads them from. */
  readonly runnerSettings = this.protocol(RestEndpointProtocol).query<RunnerSettings>('/studio-gitea/v1/runner-settings');

  /** Save the runner settings; validated as provisioning reads them (https, a PEM CA, images by digest). */
  readonly updateRunnerSettings = this.protocol(RestEndpointProtocol).mutation<RunnerSettings, RunnerSettingsBody>(
    'PUT',
    '/studio-gitea/v1/runner-settings'
  );

  /** Clear the stored settings and the token: the deployment's environment variables apply again. */
  readonly clearRunnerSettings = this.protocol(RestEndpointProtocol).mutation<void, void>(
    'DELETE',
    '/studio-gitea/v1/runner-settings'
  );

  /** The Git spaces that are ready: the organizations a runner can be provisioned for. */
  readonly readyGitSpaces = this.protocol(RestEndpointProtocol).query<GitSpaceRequestListDto>(
    '/studio-connector/v1/git-space-requests?status=ready'
  );

  /** An organization's runner, as the cluster and the installation Git say it now. */
  readonly runner = this.protocol(RestEndpointProtocol).queryWith<RunnerStatus, { organizationId: string }>(
    ({ organizationId }) => `/studio-gitea/v1/runners?${q({ organization_id: organizationId })}`
  );

  provisionRunner(organizationId: string) {
    return this.protocol(RestEndpointProtocol).mutation<RunnerStatus, void>(
      'POST',
      '/studio-gitea/v1/runners?' + q({ organization_id: organizationId })
    );
  }

  removeRunner(organizationId: string) {
    return this.protocol(RestEndpointProtocol).mutation<RunnerStatus, void>(
      'DELETE',
      '/studio-gitea/v1/runners?' + q({ organization_id: organizationId })
    );
  }
}
