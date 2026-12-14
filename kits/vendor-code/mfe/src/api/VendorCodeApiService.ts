/**
 * What Organization › Vendor snapshots and Project › Shared with read and
 * write, through the gateway (`/cf`) with every gear named in its path: the
 * snapshots (studio-vendor-code), the run that publishes one (studio-tasks),
 * the organizations the caller sees (account-management, studio-user), their
 * Git connections and repositories (studio-connector), and a Vendor product
 * project's repositories (its `project.config` in account-management). The
 * connector and account paths are mfe-shared's, so they cannot drift from the
 * other screens'.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import {
  ACCOUNTS_API_BASE_URL,
  CONNECTORS_API_BASE_URL,
  GATEWAY_BASE_URL,
  PROJECT_CONFIG_TYPE,
  STUDIO_TASKS_API_BASE_URL,
  connectionTestPath,
  connectionsPath,
  mePath,
  organizationsPath,
  repositoriesPath,
  tenantMetadataPath,
  tenantPath,
  type ConnectionListDto,
  type ConnectionTestDto,
  type DomainQueryRequest,
  type DomainQueryResult,
  type Me,
  type MetadataEntry,
  type Page,
  type ProjectConfig,
  type RemoteRepoListDto,
  type StudioRun,
  type Tenant,
} from '@constructor-studio/mfe-shared';
import type { MembershipList, PublishSnapshotBody, SnapshotAccepted, VendorSnapshotList } from './types';

/** `/cf/studio-x/v1` → `/studio-x/v1`: a full path under the gateway. */
const under = (base: string) => base.slice(GATEWAY_BASE_URL.length);

export const SNAPSHOTS_PATH = '/studio-vendor-code/v1/snapshots';

/** Snapshots a page of the list shows; the server's default page too. */
export const SNAPSHOTS_PAGE_SIZE = 50;

export function snapshotsPath({
  tenantId,
  offset = 0,
  limit = SNAPSHOTS_PAGE_SIZE,
}: {
  tenantId: string;
  offset?: number;
  limit?: number;
}): string {
  return `${SNAPSHOTS_PATH}?${new URLSearchParams({
    tenant: tenantId,
    offset: String(offset),
    limit: String(limit),
  }).toString()}`;
}

export function runPath({ runId, tenantId }: { runId: string; tenantId: string }): string {
  return `${under(STUDIO_TASKS_API_BASE_URL)}/runs/${encodeURIComponent(runId)}?${new URLSearchParams({
    tenant: tenantId,
  }).toString()}`;
}

export class VendorCodeApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    super({ baseURL: GATEWAY_BASE_URL }, restProtocol, new RestEndpointProtocol(restProtocol));
  }

  /** The snapshots the organization published, newest first. */
  readonly snapshots = this.protocol(RestEndpointProtocol).queryWith<
    VendorSnapshotList,
    { tenantId: string; offset?: number; limit?: number }
  >(snapshotsPath);

  /** Queue a snapshot; the answer names the run to follow. */
  readonly publish = this.protocol(RestEndpointProtocol).mutation<SnapshotAccepted, PublishSnapshotBody>(
    'POST',
    SNAPSHOTS_PATH
  );

  /** The run publishing a snapshot, filed under the vendor's organization. Read with `staleTime: 0`. */
  readonly run = this.protocol(RestEndpointProtocol).queryWith<StudioRun, { runId: string; tenantId: string }>(
    runPath
  );

  /** A tenant's connections. */
  readonly connections = this.protocol(RestEndpointProtocol).queryWith<ConnectionListDto, { tenantId: string }>(
    (p) => `${under(CONNECTORS_API_BASE_URL)}${connectionsPath(p)}`
  );

  /**
   * Whether a connection can be used, as Connections' "Test again" asks it:
   * the provider is called with the stored token. A refusal says why.
   */
  connectionTest(params: { connectionId: string; tenantId: string }) {
    return this.protocol(RestEndpointProtocol).mutation<ConnectionTestDto, void>(
      'POST',
      `${under(CONNECTORS_API_BASE_URL)}${connectionTestPath(params)}`
    );
  }

  /** The repositories a connection reaches. */
  readonly repositories = this.protocol(RestEndpointProtocol).queryWith<
    RemoteRepoListDto,
    { connectionId: string; tenantId: string; search?: string; limit?: number }
  >((p) => `${under(CONNECTORS_API_BASE_URL)}${repositoriesPath(p)}`);

  /** Whom the token authenticates as: its home tenant says whether it is the platform's. */
  readonly me = this.protocol(RestEndpointProtocol).query<Me>(`${under(ACCOUNTS_API_BASE_URL)}${mePath()}`);

  /** The organizations under a tenant: the platform administrator's catalogue. */
  readonly organizations = this.protocol(RestEndpointProtocol).queryWith<Page<Tenant>, { tenantId: string }>(
    (p) => `${under(ACCOUNTS_API_BASE_URL)}${organizationsPath(p)}`
  );

  /** One tenant: a membership names an organization by id only. */
  readonly tenant = this.protocol(RestEndpointProtocol).queryWith<Tenant, { tenantId: string }>(
    (p) => `${under(ACCOUNTS_API_BASE_URL)}${tenantPath(p)}`
  );

  /**
   * A project's `project.config`: its repositories (`sources`), each with the
   * organization's connection it is read through and the branch Studio reads.
   */
  readonly projectConfig = this.protocol(RestEndpointProtocol).queryWith<
    MetadataEntry<ProjectConfig>,
    { projectId: string }
  >(({ projectId }) =>
    `${under(ACCOUNTS_API_BASE_URL)}${tenantMetadataPath({ tenantId: projectId, metadataType: PROJECT_CONFIG_TYPE })}`
  );

  /**
   * The project's object in the organization's model (`POST
   * /studio-domain-model/v1/query`, a read): a Vendor product's `default_ref`.
   */
  projectObject(orgId: string) {
    return this.protocol(RestEndpointProtocol).mutation<DomainQueryResult, DomainQueryRequest>(
      'POST',
      `/studio-domain-model/v1/query?${new URLSearchParams({ organization_id: orgId }).toString()}`
    );
  }

  /** The organizations the caller is a member of. */
  readonly memberships = this.protocol(RestEndpointProtocol).query<MembershipList>('/studio-user/v1/me/memberships');
}
