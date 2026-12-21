/**
 * What Organization › Vendor snapshots, Project › Shared with and the
 * company's "Invitations from vendors" block read and write, through the
 * gateway (`/cf`) with every gear named in its path: the snapshots and the
 * shares (studio-vendor-code), the run that publishes one (studio-tasks),
 * the organizations the caller sees (account-management, studio-user), their
 * Git connections and repositories (studio-connector), and a vendor's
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
  type Me,
  type MetadataEntry,
  type Page,
  type ProjectConfig,
  type RemoteRepoListDto,
  type StudioRun,
  type Tenant,
} from '@constructor-studio/mfe-shared';
import type {
  AcceptShareBody,
  MembershipList,
  ProjectShare,
  ProjectShareList,
  PublishSnapshotBody,
  ShareProjectAccepted,
  ShareProjectBody,
  SharePlan,
  ShareWorkspacePlan,
  SnapshotAccepted,
  VendorSnapshotList,
} from './types';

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

/** Share project (ADR-0086 Amendment 1): the whole project with one company. */
export const PROJECT_SHARES_PATH = '/studio-vendor-code/v1/project-shares';

/** The project's shares, one per company, at most 200 (a project is shared with few). */
export function sharesPath({ projectId }: { projectId: string }): string {
  return `/studio-vendor-code/v1/shares?${new URLSearchParams({ project_id: projectId, limit: '200' }).toString()}`;
}

/** What Share project proposes for the project and a company. */
export function sharePlanPath({ projectId, companyId }: { projectId: string; companyId: string }): string {
  return `/studio-vendor-code/v1/share-plan?${new URLSearchParams({
    project_id: projectId,
    company_organization_id: companyId,
  }).toString()}`;
}

/** The most received shares one read answers (`limit` is 1..=200 on the server). */
export const INVITATIONS_PAGE_SIZE = 200;

/**
 * The shares a company organization received (ADR-0086 §5): its invitations
 * and the shares it answered, newest first, a page from `offset`. Its owners'
 * only (403 `NOT_AN_OWNER` for anybody else).
 */
export function invitationsPath({ organizationId, offset = 0 }: { organizationId: string; offset?: number }): string {
  return `/studio-vendor-code/v1/share-invitations?${new URLSearchParams({
    organization_id: organizationId,
    offset: String(offset),
    limit: String(INVITATIONS_PAGE_SIZE),
  }).toString()}`;
}

/** An owner of the company organization accepts or declines a share. */
export type ShareAnswer = 'accept' | 'decline';

export function answerPath({
  shareId,
  organizationId,
  answer,
}: {
  shareId: string;
  organizationId: string;
  answer: ShareAnswer;
}): string {
  return `/studio-vendor-code/v1/shares/${encodeURIComponent(shareId)}/${answer}?${new URLSearchParams({
    organization_id: organizationId,
  }).toString()}`;
}

/** Where an invitation's company project would go if accepted now (ADR-0086 Amendment 3). */
export function shareWorkspacePath({ shareId, organizationId }: { shareId: string; organizationId: string }): string {
  return `/studio-vendor-code/v1/shares/${encodeURIComponent(shareId)}/workspace?${new URLSearchParams({
    organization_id: organizationId,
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

  /** The project's shares, one per company, each with its newest version. Read with `staleTime: 0`. */
  readonly shares = this.protocol(RestEndpointProtocol).queryWith<ProjectShareList, { projectId: string }>(sharesPath);

  /** The rows Share project proposes for a company. Read with `staleTime: 0`. */
  readonly sharePlan = this.protocol(RestEndpointProtocol).queryWith<
    SharePlan,
    { projectId: string; companyId: string }
  >(sharePlanPath);

  /** Share the whole project with a company, or again: the next version is published at once. */
  readonly shareProject = this.protocol(RestEndpointProtocol).mutation<ShareProjectAccepted, ShareProjectBody>(
    'POST',
    PROJECT_SHARES_PATH
  );

  /** A page of the shares the company organization received, each answered or waiting. Read with `staleTime: 0`. */
  readonly invitations = this.protocol(RestEndpointProtocol).queryWith<
    ProjectShareList,
    { organizationId: string; offset?: number }
  >(invitationsPath);

  /**
   * Where an invitation's company project would go if accepted now: the
   * vendor's workspace when the company has one, and the company's
   * workspaces (`project_share_workspace`). Read with `staleTime: 0`.
   */
  readonly shareWorkspace = this.protocol(RestEndpointProtocol).queryWith<
    ShareWorkspacePlan,
    { shareId: string; organizationId: string }
  >(shareWorkspacePath);

  /**
   * Accept or decline a share, as an owner of the company organization: the
   * same call as the `project_share_accept` and `project_share_decline` MCP
   * tools. An accept may say where the company's project goes
   * ({@link AcceptShareBody}); without it, the vendor's workspace. The answer
   * is the share as the company sees it, with the accept's `workspace` and
   * `project_error`.
   */
  answerShare(params: { shareId: string; organizationId: string; answer: ShareAnswer }) {
    return this.protocol(RestEndpointProtocol).mutation<ProjectShare, AcceptShareBody | void>(
      'POST',
      answerPath(params)
    );
  }

  /** The organizations the caller is a member of. */
  readonly memberships = this.protocol(RestEndpointProtocol).query<MembershipList>('/studio-user/v1/me/memberships');
}
