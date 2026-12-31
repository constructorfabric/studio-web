/**
 * The catalogs the shell reads to give the address its names (ADR-0028,
 * "`materialize` is the only writer of the context").
 *
 * Nothing here decides what is selected. Each read writes a list, or a status,
 * into the slice and calls `onChange`, and `materialize` decides what the
 * address names against the list that is now there. The scope guards are the
 * ones the old effects had: an answer for an organization or workspace since
 * left is dropped, not applied to whatever is current now.
 */
import { apiRegistry, eventBus, type FrontXApp } from '@gears-frontx/react';
import {
  AccountsApiService,
  TENANT_TYPES,
  errorMessage,
  responseStatus,
  type Tenant,
} from '@constructor-studio/mfe-shared';
import { IdentityApiService, PLATFORM_ROOT_TENANT_ID, type Membership } from '@/app/api';
import {
  readAppContext,
  setContextAccess,
  setContextPlatformAdmin,
  setContextAdministeredOrgs,
  setContextLoading,
  setContextOrganizations,
  setContextProjects,
  setContextProjectsStatus,
  setContextWorkspaces,
  setContextWorkspacesStatus,
  type ContextEntity,
} from '@/app/slices/appContextSlice';

/**
 * What a tenant read for an address's project came back with: the tenant, a
 * definite refusal (`null` — the backend answered that there is no such tenant
 * for this caller), or nothing at all (`'unavailable'` — the read failed and
 * said nothing about the project).
 */
export type ProjectLookup = Tenant | null | 'unavailable';

export interface ContextCatalogs {
  loadOrganizations(): Promise<void>;
  loadWorkspaces(orgId: string, isRetry?: boolean): void;
  loadProjects(workspaceId: string): void;
  resolveProject(projectId: string): Promise<ProjectLookup>;
}

/**
 * A membership that makes its holder a platform administrator: an active one
 * of the platform root (docs/glossary.md, "Platform administrator"). The
 * backend seeds it for the installation's configured administrators, whose
 * token is often homed elsewhere — signed in through an identity broker — so
 * the home tenant alone does not say it (`is_platform_admin` on the backend).
 */
function isPlatformMembership(membership: Membership): boolean {
  return membership.org_id === PLATFORM_ROOT_TENANT_ID && membership.status === 'active';
}

function isOrganization(tenant: Tenant): boolean {
  return tenant.tenant_type === TENANT_TYPES.organization;
}

function toEntity(tenant: Tenant): ContextEntity {
  return {
    id: tenant.id,
    name: tenant.name,
    ...(tenant.child_count !== undefined && { count: tenant.child_count }),
  };
}

/**
 * A 404 or 403 is the backend's answer about the tenant — outside the caller's
 * subtree account-management answers 404 by design. Anything else (a network
 * failure, an aborted request, a 5xx) is not an answer.
 */
function isRefusal(error: unknown): boolean {
  const status = responseStatus(error);
  return status === 404 || status === 403;
}

export function createContextCatalogs(app: FrontXApp, onChange: () => void): ContextCatalogs {
  const dispatch = app.store.dispatch;
  const context = () => readAppContext(app);

  let workspacesInFlightFor: string | null = null;
  const projectsInFlightFor = new Set<string>();

  // A failure here is the caller's to judge: swallowed into an empty list it
  // would read as "member of nothing" and show the administrator the
  // onboarding screen (reviewer finding).
  // Every page: an organization past the first one would be missing from the
  // switcher, and an address naming it "not one of yours".
  const platformOrganizations = async (rootId: string): Promise<Tenant[]> => {
    const accounts = apiRegistry.getService(AccountsApiService);
    const children: Tenant[] = [];
    const seen = new Set<string>();
    let cursor: string | undefined;
    do {
      const page = await accounts.getChildren(cursor ? { tenantId: rootId, cursor } : { tenantId: rootId }).fetch();
      children.push(...(page?.items ?? []));
      const next = page?.page_info?.next_cursor ?? undefined;
      cursor = next && !seen.has(next) ? next : undefined;
      if (cursor) seen.add(cursor);
    } while (cursor);
    return children.filter(isOrganization);
  };

  /**
   * The caller's memberships, asked for at once — beside `/me`, not after it:
   * every caller whose token is not homed in the platform root needs them (to
   * list their organizations, or to find the root membership that makes them
   * the platform administrator), so waiting for `/me` to say so put one more
   * round trip in front of the first screen. A failure is the caller's to see,
   * and only if it reads the answer.
   */
  const startMemberships = (): Promise<Membership[]> | null => {
    if (!apiRegistry.has(IdentityApiService)) return null;
    const identity = apiRegistry.getService(IdentityApiService);
    const read = Promise.resolve()
      .then(() => identity.myMemberships.fetch())
      .then((page) => page?.items ?? []);
    // A caller homed in the root never reads it: no unhandled rejection then.
    read.catch(() => undefined);
    return read;
  };

  const memberOrganizations = async (memberships: Membership[]): Promise<Tenant[]> => {
    const accounts = apiRegistry.getService(AccountsApiService);
    const resolved = await Promise.all(
      memberships.map(async (membership) => {
        try {
          return await accounts.getTenant({ tenantId: membership.org_id }).fetch();
        } catch (error) {
          // Outside a self-managed organization's subtree the backend answers
          // 404 by design: that membership is dropped. A read that failed for
          // another reason says nothing about it, and the whole resolve fails
          // rather than reading as "member of fewer" (reviewer finding).
          if (isRefusal(error)) return null;
          throw error;
        }
      })
    );
    return resolved.filter((tenant): tenant is Tenant => tenant !== null).filter(isOrganization);
  };

  const loadWorkspaces = (orgId: string, isRetry = false): void => {
    if (!apiRegistry.has(AccountsApiService)) {
      dispatch(setContextWorkspaces([]));
      dispatch(setContextWorkspacesStatus('ready'));
      onChange();
      return;
    }
    if (workspacesInFlightFor === orgId) return;
    workspacesInFlightFor = orgId;
    const accounts = apiRegistry.getService(AccountsApiService);
    dispatch(setContextWorkspacesStatus('pending'));
    void (async () => {
      try {
        // @cpt-begin:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-1
        const page = await accounts.getWorkspaces({ organizationId: orgId }).fetch();
        // @cpt-end:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-1
        // @cpt-begin:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-2
        // @cpt-begin:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-3
        if (context().org?.id !== orgId) return;
        // @cpt-end:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-2
        // @cpt-end:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-3
        // @cpt-begin:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-7
        dispatch(setContextWorkspaces((page?.items ?? []).map(toEntity)));
        dispatch(setContextWorkspacesStatus('ready'));
        onChange();
        // @cpt-end:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-7
      } catch (error) {
        if (context().org?.id !== orgId) return;
        // @cpt-begin:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-4
        console.warn('Failed to list workspaces:', errorMessage(error));
        dispatch(setContextWorkspacesStatus('failed'));
        onChange();
        // Once: the retry is for an aborted duplicate, not for a gear that is down.
        if (!isRetry) eventBus.emit('app/context/workspaces/failed');
        // @cpt-end:cpt-studiofrontend-algo-workspace-scope-resolve:p1:inst-4
      } finally {
        if (workspacesInFlightFor === orgId) workspacesInFlightFor = null;
      }
    })();
  };

  const loadOrganizations = async (): Promise<void> => {
    if (!apiRegistry.has(AccountsApiService)) return;
    const accounts = apiRegistry.getService(AccountsApiService);
    dispatch(setContextLoading(true));
    try {
      const membershipsRead = startMemberships();
      const me = await accounts.getMe.fetch();
      // The home tenant no longer decides WHICH organizations are on offer —
      // only, with the memberships, whether this caller is the platform
      // administrator (ADR-0011): homed in the platform root, or holding an
      // active membership of it, which is how the backend seeds the
      // installation's configured administrators and how it decides itself.
      const homedInRoot = me?.subject_tenant_id === PLATFORM_ROOT_TENANT_ID;
      const memberships = homedInRoot || !membershipsRead ? [] : await membershipsRead;
      const platformAdmin = homedInRoot || memberships.some(isPlatformMembership);
      const organizations = platformAdmin
        ? await platformOrganizations(PLATFORM_ROOT_TENANT_ID)
        : await memberOrganizations(memberships);
      const items = organizations.map(toEntity);
      dispatch(setContextOrganizations(items));
      // Before the access, so whatever reads both on `access` sees the fact too.
      // Which organizations this person may administer is the backend's
      // answer on each membership; a platform administrator administers every
      // one by the same rule, so theirs is not read.
      dispatch(
        setContextAdministeredOrgs(memberships.filter((m) => m.may_administer === true).map((m) => m.org_id))
      );
      dispatch(setContextPlatformAdmin(platformAdmin));
      // An authenticated person with no organization is a supported state, and
      // the shell has to say so rather than render an empty switcher. The
      // platform administrator with none is not onboarded: the levels above
      // the organization (the platform, Admin, where the first organization
      // is created) are theirs without one.
      dispatch(setContextAccess(items.length > 0 ? 'ready' : platformAdmin ? 'platform' : 'unassigned'));
      // The workspaces of whichever organization the address names are loaded
      // by `materialize` on this callback; loading the first organization's
      // here would race it and be thrown away when the address names another.
      onChange();
    } catch (error) {
      console.warn('Failed to resolve organizations:', errorMessage(error));
      // A failed resolve is not the same as having no access: leave the access
      // state alone so a transient failure does not show an onboarding screen
      // to somebody who has an organization.
    } finally {
      dispatch(setContextLoading(false));
    }
  };

  const loadProjects = (workspaceId: string): void => {
    if (!apiRegistry.has(AccountsApiService)) {
      dispatch(setContextProjects([]));
      return;
    }
    if (projectsInFlightFor.has(workspaceId)) return;
    projectsInFlightFor.add(workspaceId);
    const accounts = apiRegistry.getService(AccountsApiService);
    void (async () => {
      try {
        const page = await accounts.getProjects({ parentId: workspaceId }).fetch();
        if (context().workspace?.id !== workspaceId) return;
        dispatch(setContextProjects((page?.items ?? []).map(toEntity)));
        onChange();
      } catch (error) {
        if (context().workspace?.id !== workspaceId) return;
        console.warn('Failed to list projects:', errorMessage(error));
        // Once per workspace: `materialize` asks while the list is pending,
        // and a list that could not be read is not pending. The MFE's own
        // list, published when its screen shows, still fills the switcher.
        dispatch(setContextProjectsStatus('failed'));
      } finally {
        projectsInFlightFor.delete(workspaceId);
      }
    })();
  };

  const resolveProject = async (projectId: string): Promise<ProjectLookup> => {
    if (!apiRegistry.has(AccountsApiService)) return null;
    try {
      return await apiRegistry.getService(AccountsApiService).getTenant({ tenantId: projectId }).fetch();
    } catch (error) {
      console.warn(`Failed to read project ${projectId}:`, errorMessage(error));
      return isRefusal(error) ? null : 'unavailable';
    }
  };

  return { loadOrganizations, loadWorkspaces, loadProjects, resolveProject };
}
