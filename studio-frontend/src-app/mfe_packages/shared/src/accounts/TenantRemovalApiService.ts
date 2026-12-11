/**
 * Deleting a project, a workspace or an organization — through
 * studio-organizations, not account-management's own DELETE: the gear checks
 * who may (an administrator of the organization for a workspace or a project,
 * its owner for the organization), ends a project's IDE sessions first, ends an
 * organization's memberships, and with `cascade` deletes what the tenant holds,
 * deepest first. Without `cascade` a tenant that still holds something is
 * refused with `NOT_EMPTY` and how many, so a screen can name them and ask.
 *
 * The git provider's repositories are never touched, nor the cluster
 * namespaces of a project's environments.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';

export const ORGANIZATIONS_API_BASE_URL = '/cf/studio-organizations/v1';

const id = (value: string): string => encodeURIComponent(value);
const cascaded = (cascade: boolean): string => (cascade ? '?cascade=true' : '');

// A project and a workspace are named in the query, never in the path
// (docs/api-conventions.md C2, `scope-in-path`).
export const projectRemovalPath = (projectId: string): string => `/projects?project_id=${id(projectId)}`;
export const workspaceRemovalPath = (workspaceId: string, cascade = false): string =>
  `/workspaces?workspace_id=${id(workspaceId)}${cascade ? '&cascade=true' : ''}`;
export const organizationRemovalPath = (organizationId: string, cascade = false): string =>
  `/organizations/${id(organizationId)}${cascaded(cascade)}`;

/** Whether what was typed confirms deleting `name`: the name itself, spaces around it aside. */
export function confirmsName(typed: string, name: string): boolean {
  const wanted = name.trim();
  return wanted.length > 0 && typed.trim() === wanted;
}

export class TenantRemovalApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 120000 });
    super({ baseURL: ORGANIZATIONS_API_BASE_URL }, restProtocol, new RestEndpointProtocol(restProtocol));
  }

  private get rest() {
    return this.protocol(RestEndpointProtocol);
  }

  /** The project's IDE sessions end, then the project goes. */
  deleteProject(projectId: string) {
    return this.rest.mutation<void, void>('DELETE', projectRemovalPath(projectId));
  }

  /** With `cascade`, its projects go first. */
  deleteWorkspace(workspaceId: string, cascade = false) {
    return this.rest.mutation<void, void>('DELETE', workspaceRemovalPath(workspaceId, cascade));
  }

  /** With `cascade`, its workspaces and projects go first. */
  deleteOrganization(organizationId: string, cascade = false) {
    return this.rest.mutation<void, void>('DELETE', organizationRemovalPath(organizationId, cascade));
  }
}
