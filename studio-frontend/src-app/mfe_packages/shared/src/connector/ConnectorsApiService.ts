/**
 * The studio-connector client, for every MFE that talks to that gear.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type {
  ConnectionListDto,
  ConnectionTestDto,
  CreateConnectionBody,
  GitSpaceDecisionBody,
  GitSpaceRequestDto,
  GitSpaceRequestListDto,
  GitSpaceSettingsBody,
  GitSpaceSettingsDto,
  GitSpaceStatus,
  GitSpaceStatusDto,
  NotifyTargetListDto,
  ProviderListDto,
  RemoteRepoListDto,
  SendMessageBody,
  SentMessageDto,
} from './connectorTypes';

export const CONNECTORS_API_BASE_URL = '/cf/studio-connector/v1';

export const REPOSITORY_PAGE_LIMIT = 100;

export interface ConnectionsParams {
  /** Organization tenant whose catalogue to read. */
  tenantId: string;
  /**
   * The tenant's own connections together with those held above it up to its
   * organization, each marked `inherited` (a project's Sources). Without it the
   * nearest tenant with a catalogue answers alone.
   */
  withAncestors?: boolean;
}

export interface ConnectionTestParams {
  connectionId: string;
  tenantId: string;
}

export interface RepositoriesParams {
  connectionId: string;
  tenantId: string;
  search?: string;
  limit?: number;
}

/** Same three parameters as a repository listing, for the same reason. */
export type TargetsParams = RepositoriesParams;

export interface SendMessageParams {
  connectionId: string;
  tenantId: string;
}

export function connectionsPath({ tenantId, withAncestors }: ConnectionsParams): string {
  const path = `/connections?tenant=${encodeURIComponent(tenantId)}`;
  return withAncestors ? `${path}&with_ancestors=true` : path;
}

export function connectionTestPath({ connectionId, tenantId }: ConnectionTestParams): string {
  return `/connections/${encodeURIComponent(connectionId)}/test?tenant=${encodeURIComponent(
    tenantId
  )}`;
}

export function repositoriesPath(params: RepositoriesParams): string {
  return listingPath(params, (connection) => `/connections/${connection}/repositories`);
}

/**
 * A filtered listing under one connection, at the path `at` builds from the
 * connection's encoded id. Shared by repositories and notification channels
 * so the two cannot drift on tenant scoping or on dropping an empty
 * `search` — the bug the path tests describe.
 */
function listingPath(
  { connectionId, tenantId, search, limit }: RepositoriesParams,
  at: (connection: string) => string
): string {
  const query = new URLSearchParams({ tenant: tenantId });
  if (search) query.set('search', search);
  if (limit !== undefined) query.set('limit', String(limit));
  return `${at(encodeURIComponent(connectionId))}?${query.toString()}`;
}

export function targetsPath(params: TargetsParams): string {
  return listingPath(params, (connection) => `/connections/${connection}/targets`);
}

export function sendMessagePath({ connectionId, tenantId }: SendMessageParams): string {
  return `/connections/${encodeURIComponent(connectionId)}/messages?tenant=${encodeURIComponent(
    tenantId
  )}`;
}

/** An organization's Git space status (ADR-0087). */
export function gitSpacePath(organizationId: string): string {
  return `/git-space?organization_id=${encodeURIComponent(organizationId)}`;
}

/** Every Git space request, or those in one status. */
export function gitSpaceRequestsPath(status?: GitSpaceStatus): string {
  return status ? `/git-space-requests?status=${encodeURIComponent(status)}` : '/git-space-requests';
}

export class ConnectorsApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);

    super({ baseURL: CONNECTORS_API_BASE_URL }, restProtocol, restEndpoints);
  }

  readonly providers = this.protocol(RestEndpointProtocol).query<ProviderListDto>('/providers');

  readonly connections = this.protocol(RestEndpointProtocol).queryWith<
    ConnectionListDto,
    ConnectionsParams
  >(connectionsPath);

  readonly repositories = this.protocol(RestEndpointProtocol).queryWith<
    RemoteRepoListDto,
    RepositoriesParams
  >(repositoriesPath);

  readonly targets = this.protocol(RestEndpointProtocol).queryWith<
    NotifyTargetListDto,
    TargetsParams
  >(targetsPath);

  readonly createConnection = this.protocol(RestEndpointProtocol).mutation<
    ConnectionTestDto,
    CreateConnectionBody
  >('POST', '/connections');

  /**
   * The second half of a connection made by signing in (ADR-0049): what the
   * identity provider sent back to the callback page becomes a stored, verified
   * connection. Only the person who started the sign-in can finish it.
   */
  readonly completeSignIn = this.protocol(RestEndpointProtocol).mutation<
    ConnectionTestDto,
    { state: string; code: string }
  >('POST', '/oauth/complete');

  /**
   * Post through a notification connection. A mutation per connection rather
   * than one taking the id in its body, because the gear puts it in the path.
   */
  sendMessage(params: SendMessageParams) {
    return this.protocol(RestEndpointProtocol).mutation<SentMessageDto, SendMessageBody>(
      'POST',
      sendMessagePath(params)
    );
  }

  connectionTest(params: ConnectionTestParams) {
    return this.protocol(RestEndpointProtocol).mutation<ConnectionTestDto, void>(
      'POST',
      connectionTestPath(params)
    );
  }

  /** An organization's Git space: whether it can ask, and its request (ADR-0087). */
  readonly gitSpace = this.protocol(RestEndpointProtocol).queryWith<GitSpaceStatusDto, { organizationId: string }>(
    ({ organizationId }) => gitSpacePath(organizationId)
  );

  /**
   * The organization's owner asks for a Git space; a platform administrator
   * may for any organization, approved at once (ADR-0087 Amendment 1).
   */
  readonly requestGitSpace = this.protocol(RestEndpointProtocol).mutation<
    GitSpaceRequestDto,
    { organization_id: string; note?: string }
  >('POST', '/git-space-requests');

  /** Every request: a platform administrator's. */
  readonly gitSpaceRequests = this.protocol(RestEndpointProtocol).queryWith<
    GitSpaceRequestListDto,
    { status?: GitSpaceStatus }
  >(({ status }) => gitSpaceRequestsPath(status));

  /** A platform administrator approves (or retries) or rejects a request. */
  readonly decideGitSpace = this.protocol(RestEndpointProtocol).mutation<GitSpaceRequestDto, GitSpaceDecisionBody>(
    'POST',
    '/git-space-requests/decide'
  );

  /** The installation Git and whether requests are approved automatically. */
  readonly gitSpaceSettings = this.protocol(RestEndpointProtocol).query<GitSpaceSettingsDto>('/git-space-settings');

  readonly setGitSpaceSettings = this.protocol(RestEndpointProtocol).mutation<GitSpaceSettingsDto, GitSpaceSettingsBody>(
    'PUT',
    '/git-space-settings'
  );
}
