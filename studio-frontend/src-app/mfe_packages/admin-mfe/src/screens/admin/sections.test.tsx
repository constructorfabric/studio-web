import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { stubResizeObserver } from '@frontx-test-utils/stubResizeObserver';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { gatewayKey, KIT_CONTENT_SHOWN_EVENT, organizationVendorPath } from '@constructor-studio/mfe-shared';
import type { OrgMember, PlatformIdentity } from '../../api/types';

// The kit's DataGrid measures its table.
stubResizeObserver();

const { service, org, calls, openPlace, queryCache } = vi.hoisted(() => ({
  queryCache: { invalidate: vi.fn() },
  openPlace: vi.fn(),
  service: {} as Record<string, unknown>,
  org: { value: { id: 'o1', name: 'Acme' } as { id: string; name: string } | null },
  calls: [] as { what: string; arg?: unknown; body?: unknown }[],
}));

vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: org.value, loading: false, failed: false }),
  openPlace,
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
  useQueryCache: () => queryCache,
}));

import { PeopleSection } from './PeopleSection';
import { AccessSection } from './AccessSection';
import { IdentitiesSection } from './IdentitiesSection';
import { TenantsSection } from './TenantsSection';
import { ObjectsSection } from './ObjectsSection';
import { SecretsSection } from './SecretsSection';
import { OrganizationsSection } from './OrganizationsSection';

const refused = Object.assign(new Error('Request failed with status code 403'), {
  response: { status: 403, data: { detail: 'Only a platform administrator may list identities' } },
});

/** A read: `fetch` answers `value` (or rejects with it, when it is an Error). */
const read = (what: string, value: unknown) => {
  const fetch = () => {
    calls.push({ what });
    return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
  };
  return Object.assign((arg?: unknown) => {
    calls.push({ what, arg });
    return { fetch: () => (value instanceof Error ? Promise.reject(value) : Promise.resolve(value)) };
  }, { fetch });
};

/** A write: a factory taking path params, its `fetch` taking the body. */
const write = (what: string, answer: unknown = {}) =>
  (...arg: unknown[]) => ({
    fetch: (body: unknown) => {
      calls.push({ what, arg, body });
      return Promise.resolve(answer);
    },
  });

const member = (patch: Partial<OrgMember>): OrgMember => ({
  user_id: 'u1',
  display_name: 'Ann Owner',
  role: 'owner',
  status: 'active',
  source: 'creation',
  created_at_epoch_ms: 1_700_000_000_000,
  updated_at_epoch_ms: 0,
  ...patch,
});

const tenant = (id: string, name: string, patch: Record<string, unknown> = {}) => ({
  id,
  name,
  status: 'active',
  tenant_type: 'gts.cf.core.am.tenant_type.v1~cf.studio.tenant.organization.v1~',
  self_managed: false,
  depth: 1,
  child_count: 0,
  created_at: '',
  updated_at: '',
  ...patch,
});

function serve(over: Record<string, unknown> = {}) {
  for (const key of Object.keys(service)) delete service[key];
  Object.assign(service, {
    orgMembers: () => Promise.resolve([member({}), member({ user_id: 'u2', display_name: 'Bob', role: 'member' })]),
    myColleagues: () => Promise.resolve([]),
    invitations: read('invitations', { items: [] }),
    platformIdentities: read('platformIdentities', refused),
    putMembership: write('putMembership'),
    removeMembership: write('removeMembership'),
    invite: write('invite'),
    revokeInvitation: write('revokeInvitation'),
    resolvePerson: { fetch: () => Promise.resolve({ user_id: 'u9' }) },
    memberIdentities: read('memberIdentities', { user_id: 'u1', logins: [], aliases: [] }),
    accessCatalogue: read('accessCatalogue', {
      privileges: ['people.view', 'access.manage'],
      default_roles: [{ key: 'owner', name: 'Owner', privileges: ['people.view', 'access.manage'], system: true }],
    }),
    groups: read('groups', { items: [] }),
    myProfile: read('myProfile', { id: 'person-me', display_name: 'Me' }),
    getMe: read('getMe', { subject_id: 'subject-me', subject_tenant_id: 'o1' }),
    getTenant: read('getTenant', tenant('o1', 'Acme')),
    getOrganizations: read('getOrganizations', { items: [] }),
    getWorkspaces: read('getWorkspaces', { items: [tenant('w1', 'Web', { tenant_type: 'ws' })] }),
    getProjects: read('getProjects', { items: [tenant('p1', 'Site', { tenant_type: 'project' })] }),
    getTenantMetadata: read('getTenantMetadata', null),
    putTenantMetadata: write('putTenantMetadata'),
    accessConfig: read('accessConfig', { version: 0, document: {} }),
    saveAccessConfig: (orgId: string) => ({
      fetch: (body: { expected_version: number; document: unknown }) => {
        calls.push({ what: 'saveAccessConfig', arg: [orgId], body });
        return Promise.resolve({ version: body.expected_version + 1, document: body.document });
      },
    }),
    myMemberships: read('myMemberships', { items: [] }),
    inboundConversions: read('inboundConversions', { items: [] }),
    logo: read('logo', Object.assign(new Error('404'), { response: { status: 404 } })),
    renameTenant: write('renameTenant'),
    deleteWorkspace: write('deleteWorkspace'),
    deleteOrganization: write('deleteOrganization'),
    createTenant: { fetch: (body: unknown) => (calls.push({ what: 'createTenant', body }), Promise.resolve({})) },
    connections: read('connections', { items: [{ id: 'c1', secret_ref: 'gh-token' }] }),
    secret: read('secret', {}),
    vendor: read('vendor', { vendor: false }),
    setVendor: write('setVendor', { vendor: true }),
    ...over,
  });
}

// Base UI's checkbox builds a PointerEvent, which jsdom does not have.
globalThis.PointerEvent ??= MouseEvent as unknown as typeof PointerEvent;

/** The element once it is there: `waitFor` retries only a callback that throws. */
async function shown(selector: string): Promise<HTMLElement> {
  return waitFor(() => {
    const found = document.querySelector(selector);
    if (!found) throw new Error(`no ${selector}`);
    return found as HTMLElement;
  });
}

beforeEach(() => {
  queryCache.invalidate.mockClear();
  calls.length = 0;
  openPlace.mockClear();
  org.value = { id: 'o1', name: 'Acme' };
  serve();
});

describe('People', () => {
  it('asks for an organization when none is in scope', () => {
    org.value = null;
    render(<PeopleSection />);
    expect(screen.getByText('people_pick_org')).toBeTruthy();
  });

  it('lists the members, and keeps the only owner from being demoted or removed', async () => {
    render(<PeopleSection />);
    const ann = (await screen.findByText('Ann Owner')).closest('tr') as HTMLElement;
    expect(screen.getByText('Bob')).toBeTruthy();
    expect((within(ann).getByRole('combobox') as HTMLSelectElement).disabled).toBe(true);
    expect((ann.querySelector('[data-member-remove]') as HTMLButtonElement).disabled).toBe(true);
  });

  it('suspends a member through the membership write, keeping their role', async () => {
    render(<PeopleSection />);
    const bob = (await screen.findByText('Bob')).closest('tr') as HTMLElement;
    fireEvent.click(bob.querySelector('[data-member-standing]') as HTMLElement);
    await waitFor(() => expect(calls.find((c) => c.what === 'putMembership')).toBeTruthy());
    const put = calls.find((c) => c.what === 'putMembership');
    expect(put?.arg).toEqual(['u2', 'o1']);
    expect(put?.body).toEqual({ role: 'member', status: 'suspended' });
  });

  it('opens what a person is known by in place, in the row under theirs', async () => {
    render(<PeopleSection />);
    const ann = (await screen.findByText('Ann Owner')).closest('tr') as HTMLElement;
    const toggle = within(ann).getByRole('button', { name: 'people_details' });
    fireEvent.click(toggle);
    const panel = await shown('[data-member-panel="u1"]');
    expect(panel.closest('tr[data-grid-row-detail="u1"]')?.previousElementSibling).toBe(ann);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    // Escape closes it.
    fireEvent.keyDown(panel, { key: 'Escape' });
    await waitFor(() => expect(document.querySelector('[data-member-panel]')).toBeNull());
  });

  it('offers adding an identity only when the directory answers', async () => {
    const { unmount } = render(<PeopleSection />);
    await screen.findByText('Bob');
    expect(document.querySelector('[data-people-add-identity]')).toBeNull();
    unmount();
    const someone: PlatformIdentity = { id: 'kc9', username: 'zoe', status: 'unassigned' };
    serve({ platformIdentities: read('platformIdentities', { items: [someone] }) });
    render(<PeopleSection />);
    await waitFor(() => expect(document.querySelector('[data-people-add-identity]')).toBeTruthy());
  });

  it('invites by e-mail', async () => {
    render(<PeopleSection />);
    await screen.findByText('Bob');
    fireEvent.change(screen.getByLabelText('people_invite_email'), { target: { value: 'new@acme.io' } });
    fireEvent.click(document.querySelector('[data-people-invite]') as HTMLElement);
    await waitFor(() => expect(calls.find((c) => c.what === 'invite')?.body).toEqual({ email: 'new@acme.io', role: 'member' }));
  });
});

describe('Access', () => {
  it('keeps the owner from membership on switching to roles', async () => {
    const owner = {
      id: 'g-owner', subjectType: 'member', subjectId: 'person-owner', subjectName: 'Owner',
      roleKey: 'owner', scopeType: 'org', scopeId: 'o1', scopeName: 'Acme',
    };
    serve({ accessConfig: read('accessConfig', { version: 4, document: { model: 'tenant', grants: [owner] } }) });
    render(<AccessSection />);
    const roles = await screen.findByText('access_model_roles');
    fireEvent.click(roles.closest('label')?.querySelector('input') as HTMLElement);
    await shown('[data-access-grants] [data-access-grant]');
    expect(screen.queryByRole('button', { name: 'remove' })).toBeNull();
    fireEvent.click(document.querySelector('[data-access-save]') as HTMLElement);
    await waitFor(() => expect(calls.find((c) => c.what === 'saveAccessConfig')).toBeTruthy());
    const saved = calls.find((c) => c.what === 'saveAccessConfig');
    expect(saved?.arg).toEqual(['o1']);
    expect(saved?.body).toMatchObject({ expected_version: 4, document: { model: 'roles', grants: [owner] } });
  });

  it('offers projects rather than their parent workspaces for grant scope', async () => {
    serve({ accessConfig: read('accessConfig', { version: 4, document: { model: 'roles' } }) });
    render(<AccessSection />);
    const project = await screen.findByRole('option', { name: 'Site' });
    expect(project.getAttribute('value')).toBe('p1');
    expect(screen.queryByRole('option', { name: 'Web' })).toBeNull();
    expect(screen.queryByRole('option', { name: 'Owner' })).toBeNull();
    expect(calls.filter((call) => call.what === 'getProjects').map((call) => call.arg))
      .toEqual([{ parentId: 'o1' }, { parentId: 'w1' }]);
  });

  it("names a kit's privilege in the words its kit declared in the catalogue", async () => {
    serve({
      accessConfig: read('accessConfig', { version: 4, document: { model: 'roles' } }),
      accessCatalogue: read('accessCatalogue', {
        privileges: ['people.view', 'widget.manage'],
        default_roles: [{ key: 'owner', name: 'Owner', privileges: ['people.view', 'widget.manage'], system: true }],
        kit_privileges: [{ id: 'widget.manage', kit: 'widgets', group: 'Widgets', label: 'Manage widgets' }],
      }),
    });
    render(<AccessSection />);
    expect(await screen.findByText('Manage widgets')).toBeTruthy();
    expect(screen.getByText('Widgets')).toBeTruthy();
    expect(screen.queryByText('widget.manage')).toBeNull();
  });

  it('requires the organization to already have an owner before enabling roles', async () => {
    render(<AccessSection />);
    await screen.findByText('access_owner_required');
    const roles = document.querySelector<HTMLInputElement>('[data-access-model="roles"]');
    expect(roles?.disabled).toBe(true);
    expect(calls.some((call) => call.what === 'saveAccessConfig')).toBe(false);
  });

  it('retains the draft on conflict and reloads the concurrent settings only on request', async () => {
    const owner = {
      id: 'g-owner', subjectType: 'member', subjectId: 'person-owner', subjectName: 'Owner',
      roleKey: 'owner', scopeType: 'org', scopeId: 'o1', scopeName: 'Acme',
    };
    const starting = { version: 4, document: { model: 'tenant', grants: [owner] } };
    const concurrent = { version: 5, document: { ...starting.document, roles: [
      { key: 'viewer', name: 'Concurrent role', privileges: ['people.view'] },
    ] } };
    let snapshot = starting;
    const save = vi.fn(async () => {
      snapshot = concurrent;
      throw Object.assign(new Error('Access changed'), { response: { status: 409 } });
    });
    serve({
      accessConfig: () => ({ fetch: async () => snapshot }),
      saveAccessConfig: () => ({ fetch: save }),
    });
    render(<AccessSection />);
    const toggle = (await screen.findByText('access_model_roles')).closest('label')?.querySelector('input');
    fireEvent.click(toggle!);
    fireEvent.click(await shown('[data-access-save]'));
    await screen.findByText('access_save_conflict');
    expect(toggle?.checked).toBe(true);
    expect((await shown('[data-access-save]') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'access_reload_after_conflict' }));
    await waitFor(() => expect(toggle?.checked).toBe(false));
    expect(save).toHaveBeenCalledOnce();
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ expected_version: 4 }));
  });

  it('shows a notice, not the editor, for a self-managed organization', async () => {
    serve({ getTenant: read('getTenant', tenant('o1', 'Acme', { self_managed: true })) });
    render(<AccessSection />);
    await waitFor(() => expect(document.querySelector('[data-access-self-managed]')).toBeTruthy());
    expect(screen.queryByText('access_model_roles')).toBeNull();
  });
});

describe('All identities and Project tenants', () => {
  it('show the backend’s refusal to somebody who is not a platform administrator', async () => {
    render(<IdentitiesSection />);
    expect(await screen.findByText('Only a platform administrator may list identities')).toBeTruthy();
  });

  it('lists the workspaces of every organization and creates one in an organization', async () => {
    serve({ getOrganizations: read('getOrganizations', { items: [tenant('o1', 'Acme')] }) });
    render(<TenantsSection />);
    expect(await screen.findByText('Web')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('tenants_new_name'), { target: { value: 'Docs' } });
    fireEvent.click(document.querySelector('[data-tenant-create]') as HTMLElement);
    await waitFor(() =>
      expect(calls.find((c) => c.what === 'createTenant')?.body).toEqual({
        name: 'Docs',
        parent_id: 'o1',
        tenant_type: 'gts.cf.core.am.tenant_type.v1~cf.studio.tenant.workspace.v1~',
      })
    );
  });

  it('deletes a workspace through studio-organizations with its projects, after asking', async () => {
    serve({
      getOrganizations: read('getOrganizations', { items: [tenant('o1', 'Acme')] }),
      getWorkspaces: read('getWorkspaces', { items: [tenant('w1', 'Web', { tenant_type: 'ws', child_count: 2 })] }),
    });
    render(<TenantsSection />);
    expect(await screen.findByText('Web')).toBeTruthy();
    fireEvent.click(document.querySelector('[data-tenant-delete]') as HTMLElement);
    fireEvent.click(await shown('[data-admin-confirm-go]'));
    await waitFor(() => expect(calls.find((c) => c.what === 'deleteWorkspace')?.arg).toEqual(['w1', true]));
    expect(calls.some((c) => c.what === 'deleteTenant')).toBe(false);
  });

  it('shows the refusal to read the platform root', async () => {
    serve({ getOrganizations: read('getOrganizations', Object.assign(new Error('x'), { response: { status: 404, data: { detail: 'Not found' } } })) });
    render(<TenantsSection />);
    expect(await screen.findByText('Not found')).toBeTruthy();
  });
});

describe('Objects', () => {
  it('leaves the types to a kit: an anchor below the title, and no read of its own', async () => {
    render(<ObjectsSection />);
    expect(screen.getByText('objects_title')).toBeTruthy();
    const section = await shown('[data-objects-section]');
    const anchor = section.querySelector('[data-kit-content-anchor]') as HTMLElement;
    expect(anchor.dataset.kitContentAnchor).toBe('admin.objects.content');
    // Nothing is drawn in it until a kit contributes.
    expect(anchor.childElementCount).toBe(0);
    expect(calls).toEqual([]);
  });

  it('says so in a line naming no kit where the shell tells it nothing shows there', async () => {
    render(<ObjectsSection />);
    const section = await shown('[data-objects-section]');
    const anchor = section.querySelector('[data-kit-content-anchor]') as HTMLElement;
    const told = (count: number) =>
      act(() => {
        anchor.dispatchEvent(new CustomEvent(KIT_CONTENT_SHOWN_EVENT, { detail: { name: 'admin.objects.content', count } }));
      });
    // Until the shell says, the screen claims nothing.
    expect(section.querySelector('[data-objects-empty]')).toBeNull();
    told(0);
    expect(within(section).getByText('objects_none')).toBeTruthy();
    // A kit's section came: the line goes.
    told(1);
    expect(section.querySelector('[data-objects-empty]')).toBeNull();
  });

  it('asks for an organization when none is in scope, and draws no anchor', () => {
    org.value = null;
    render(<ObjectsSection />);
    expect(screen.getByText('no_org')).toBeTruthy();
    expect(document.querySelector('[data-kit-content-anchor]')).toBeNull();
  });
});

describe('Secrets', () => {
  it('lists the references the workspaces name and probes one', async () => {
    serve({
      getTenantMetadata: read('getTenantMetadata', {
        value: { sources: [{ connection_id: 'c1', full_path: 'acme/web', clone_url: 'https://g/acme/web.git' }] },
      }),
    });
    render(<SecretsSection />);
    const row = (await screen.findByText('gh-token')).closest('tr') as HTMLElement;
    fireEvent.click(row.querySelector('[data-secret-check]') as HTMLElement);
    expect(await within(row).findByText('secrets_readable')).toBeTruthy();
    // A project's config is read from the project, never from a workspace (walk 2026-11-16: 404s on every workspace).
    const configReads = calls
      .filter((c) => c.what === 'getTenantMetadata')
      .map((c) => c.arg as { tenantId: string; metadataType: string } | undefined)
      .filter((a) => a?.metadataType?.includes('project.config'))
      .map((a) => a?.tenantId);
    expect(configReads).toContain('p1');
    expect(configReads).not.toContain('w1');
  });

  it('asks a new value in place, under the reference, its field focused; Escape closes it', async () => {
    render(<SecretsSection />);
    const row = (await screen.findByText('gh-token')).closest('tr') as HTMLElement;
    const rotate = row.querySelector('[data-secret-rotate]') as HTMLElement;
    rotate.focus();
    fireEvent.click(rotate);
    const form = await shown('[data-secret-rotating="gh-token"]');
    expect(form.closest('tr[data-grid-row-detail="gh-token"]')?.previousElementSibling).toBe(row);
    expect(rotate.getAttribute('aria-expanded')).toBe('true');
    expect(document.activeElement).toBe(form.querySelector('input[type="password"]'));
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'Escape' });
    await waitFor(() => expect(document.querySelector('[data-secret-rotating]')).toBeNull());
    expect(document.activeElement).toBe(rotate);
  });
});

describe('Organizations', () => {
  it('shows the organization the path bar picked, and renames it', async () => {
    serve({ myMemberships: read('myMemberships', { items: [{ org_id: 'o1', role: 'owner', status: 'active' }] }) });
    render(<OrganizationsSection />);
    const card = await shown('[data-org-card="o1"]');
    fireEvent.click(card.querySelector('[data-org-rename]') as HTMLElement);
    fireEvent.change(screen.getByLabelText('org_rename'), { target: { value: 'Acme Corp' } });
    fireEvent.click(screen.getByText('save'));
    await waitFor(() => expect(calls.find((c) => c.what === 'renameTenant')?.body).toEqual({ name: 'Acme Corp' }));
  });

  it('deletes an organization through studio-organizations, cascading, after asking', async () => {
    serve({
      getMe: read('getMe', { subject_id: 'subject-me', subject_tenant_id: 'elsewhere' }),
      // The caller's home is another organization: Acme's danger zone is offered.
      getTenant: ({ tenantId }: { tenantId: string }) => ({
        fetch: () => Promise.resolve(tenant(tenantId, tenantId === 'o1' ? 'Acme' : 'Home')),
      }),
      myMemberships: read('myMemberships', { items: [{ org_id: 'o1', role: 'owner', status: 'active' }] }),
    });
    render(<OrganizationsSection />);
    const danger = await shown('[data-org-danger]');
    fireEvent.click(danger.querySelector('[data-org-delete]') as HTMLElement);
    fireEvent.click(await shown('[data-admin-confirm-go]'));
    await waitFor(() => expect(calls.find((c) => c.what === 'deleteOrganization')?.arg).toEqual(['o1', true]));
    expect(calls.some((c) => c.what === 'deleteTenant')).toBe(false);
  });

  // Dev 2026-11-26: the create sent the caller's home organization as the
  // parent, and account-management refused an organization inside one.
  it('does not offer a new organization to somebody who is not a platform administrator', async () => {
    serve({ myMemberships: read('myMemberships', { items: [{ org_id: 'o1', role: 'owner', status: 'active' }] }) });
    render(<OrganizationsSection />);
    expect(await screen.findByText('org_new_platform_only')).toBeTruthy();
    expect(document.querySelector('[data-org-new]')).toBeNull();
    expect(calls.find((c) => c.what === 'createTenant')).toBeUndefined();
  });

  it.each([
    ['homed in the platform root', { subject_tenant_id: '00000000-0000-0000-0000-000000000001' }, []],
    [
      'a member of the platform root',
      { subject_tenant_id: 'o1' },
      [{ org_id: '00000000-0000-0000-0000-000000000001', role: 'owner', status: 'active' }],
    ],
  ])('creates an organization under the platform root for a platform administrator %s', async (_, me, held) => {
    serve({
      getMe: read('getMe', { subject_id: 's', ...me }),
      myMemberships: read('myMemberships', { items: held }),
      getOrganizations: read('getOrganizations', { items: [tenant('o1', 'Acme')] }),
    });
    render(<OrganizationsSection />);
    fireEvent.click(await shown('[data-org-new]'));
    fireEvent.change(screen.getByLabelText('org_create_name'), { target: { value: 'Globex' } });
    fireEvent.click(screen.getByText('org_create'));
    await waitFor(() =>
      expect(calls.find((c) => c.what === 'createTenant')?.body).toEqual({
        name: 'Globex',
        parent_id: '00000000-0000-0000-0000-000000000001',
        tenant_type: 'gts.cf.core.am.tenant_type.v1~cf.studio.tenant.organization.v1~',
      })
    );
    expect(screen.queryByText('org_new_platform_only')).toBeNull();
  });

  // A platform administrator reaches an organization they are not a member
  // of from the list: its name shows it below, Open switches the shell to it.
  describe('a row of the list, for a platform administrator', () => {
    const asAdmin = () =>
      serve({
        getMe: read('getMe', { subject_id: 's', subject_tenant_id: '00000000-0000-0000-0000-000000000001' }),
        getTenant: read('getTenant', tenant('00000000-0000-0000-0000-000000000001', 'Platform', { tenant_type: 'root' })),
        getOrganizations: read('getOrganizations', { items: [tenant('o1', 'Acme'), tenant('o2', 'Globex')] }),
        orgMembers: (id: string) => (id === 'o2' ? Promise.reject(refused) : Promise.resolve([member({})])),
      });

    it("shows the organization whose name is clicked below, without switching the shell's", async () => {
      asAdmin();
      render(<OrganizationsSection />);
      await shown('[data-org-card="o1"]');
      fireEvent.click(await shown('[data-org-select="o2"]'));
      await shown('[data-org-card="o2"]');
      expect(document.querySelector('[data-org-card="o1"]')).toBeNull();
      expect(openPlace).not.toHaveBeenCalled();
    });

    it("switches the shell to the organization of the row's Open, one the administrator is not a member of", async () => {
      asAdmin();
      render(<OrganizationsSection />);
      fireEvent.click(await shown('[data-org-open="o2"]'));
      expect(openPlace).toHaveBeenCalledWith(null, { organizationId: 'o2' });
    });
  });

  // ADR-0073 Amendment 4: being a vendor is the organization's flag, which a
  // platform administrator alone sets: on its card, and when creating it.
  describe('the vendor flag', () => {
    const PLATFORM = '00000000-0000-0000-0000-000000000001';
    /** A platform administrator; `vendors` are the organizations that are vendors. */
    const asPlatformAdmin = (vendors: string[], over: Record<string, unknown> = {}) =>
      serve({
        getMe: read('getMe', { subject_id: 's', subject_tenant_id: PLATFORM }),
        getTenant: read('getTenant', tenant(PLATFORM, 'Platform', { tenant_type: 'root' })),
        getOrganizations: read('getOrganizations', { items: [tenant('o1', 'Acme'), tenant('o2', 'Globex')] }),
        vendor: ({ orgId }: { orgId: string }) => ({
          fetch: () => {
            calls.push({ what: 'vendor', arg: orgId });
            return Promise.resolve({ vendor: vendors.includes(orgId) });
          },
        }),
        ...over,
      });

    it("marks a vendor's row in the list, and no other", async () => {
      asPlatformAdmin(['o2']);
      render(<OrganizationsSection />);
      await shown('[data-org-vendor-badge="o2"]');
      expect(document.querySelector('[data-org-vendor-badge="o1"]')).toBeNull();
    });

    it("marks the shown organization a vendor from its card, and reads the flags again", async () => {
      asPlatformAdmin([]);
      render(<OrganizationsSection />);
      const card = await shown('[data-org-card="o1"]');
      expect(within(card).getByText('org_vendor_is_not')).toBeTruthy();
      const before = calls.filter((c) => c.what === 'vendor').length;
      fireEvent.click(await shown('[data-org-vendor="o1"]'));
      await waitFor(() =>
        expect(calls.find((c) => c.what === 'setVendor')).toEqual({ what: 'setVendor', arg: ['o1'], body: { vendor: true } })
      );
      await waitFor(() => expect(calls.filter((c) => c.what === 'vendor').length).toBeGreaterThan(before));
      // The shell's tabs follow: its read of the flag (shared cache key) is stale.
      expect(queryCache.invalidate).toHaveBeenCalledWith(gatewayKey(organizationVendorPath('o1')));
    });

    it("takes the flag back from a vendor's card", async () => {
      asPlatformAdmin(['o1']);
      render(<OrganizationsSection />);
      const card = await shown('[data-org-card="o1"]');
      await waitFor(() => expect(within(card).getByText('org_vendor_is')).toBeTruthy());
      fireEvent.click(await shown('[data-org-vendor="o1"]'));
      await waitFor(() => expect(calls.find((c) => c.what === 'setVendor')?.body).toEqual({ vendor: false }));
    });

    it("shows the backend's refusal on the card", async () => {
      asPlatformAdmin([], {
        setVendor: () => ({
          fetch: () => Promise.reject(Object.assign(new Error('403'), { response: { status: 403, data: { detail: 'Only a platform administrator may' } } })),
        }),
      });
      render(<OrganizationsSection />);
      fireEvent.click(await shown('[data-org-vendor="o1"]'));
      expect(await screen.findByText('Only a platform administrator may')).toBeTruthy();
    });

    it('creates a vendor organization when the box is ticked', async () => {
      asPlatformAdmin([], {
        createTenant: { fetch: (body: unknown) => (calls.push({ what: 'createTenant', body }), Promise.resolve({ id: 'o9', name: 'Globex' })) },
      });
      render(<OrganizationsSection />);
      fireEvent.click(await shown('[data-org-new]'));
      fireEvent.change(screen.getByLabelText('org_create_name'), { target: { value: 'Vendorco' } });
      fireEvent.click(await shown('[data-org-create-vendor]'));
      fireEvent.click(screen.getByText('org_create'));
      await waitFor(() =>
        expect(calls.find((c) => c.what === 'setVendor')).toEqual({ what: 'setVendor', arg: ['o9'], body: { vendor: true } })
      );
      expect(queryCache.invalidate).toHaveBeenCalledWith(gatewayKey(organizationVendorPath('o9')));
      await waitFor(() => expect(document.querySelector('[data-org-create]')).toBeNull());
    });

    it('creates an organization that is no vendor without marking it', async () => {
      asPlatformAdmin([], {
        createTenant: { fetch: (body: unknown) => (calls.push({ what: 'createTenant', body }), Promise.resolve({ id: 'o9', name: 'Globex' })) },
      });
      render(<OrganizationsSection />);
      fireEvent.click(await shown('[data-org-new]'));
      fireEvent.change(screen.getByLabelText('org_create_name'), { target: { value: 'Globex' } });
      fireEvent.click(screen.getByText('org_create'));
      await waitFor(() => expect(calls.some((c) => c.what === 'createTenant')).toBe(true));
      await waitFor(() => expect(document.querySelector('[data-org-create]')).toBeNull());
      expect(calls.some((c) => c.what === 'setVendor')).toBe(false);
    });

    it('says the organization was created when marking it a vendor fails', async () => {
      asPlatformAdmin([], {
        createTenant: { fetch: () => Promise.resolve({ id: 'o9', name: 'Vendorco' }) },
        setVendor: () => ({ fetch: () => Promise.reject(new Error('boom')) }),
      });
      render(<OrganizationsSection />);
      fireEvent.click(await shown('[data-org-new]'));
      fireEvent.change(screen.getByLabelText('org_create_name'), { target: { value: 'Vendorco' } });
      fireEvent.click(await shown('[data-org-create-vendor]'));
      fireEvent.click(screen.getByText('org_create'));
      expect(await screen.findByText('org_create_vendor_failed')).toBeTruthy();
      expect(document.querySelector('[data-org-create]')).toBeTruthy();
    });

    it('shows an organization administrator whether it is a vendor, with nothing to change it', async () => {
      serve({
        myMemberships: read('myMemberships', { items: [{ org_id: 'o1', role: 'owner', status: 'active' }] }),
        vendor: read('vendor', { vendor: true }),
      });
      render(<OrganizationsSection />);
      const card = await shown('[data-org-card="o1"]');
      await waitFor(() => expect(within(card).getByText('org_vendor_is')).toBeTruthy());
      expect(document.querySelector('[data-org-vendor]')).toBeNull();
    });
  });

  describe("a company's organization, with its first owner's address", () => {
    const PLATFORM = '00000000-0000-0000-0000-000000000001';
    const ORG = '0b5c9a8e-1f2d-4c3b-9a7e-6d5f4e3c2b1a';
    const MADE = {
      organization: { id: ORG, name: 'Globex' },
      access_model: 'roles',
      invitation: { id: 'i1', email: 'owner@globex.example', role: 'owner', expires_at_epoch_ms: 0, token: 'tok-once' },
    };
    /** A platform administrator; `onboard` answers each onboarding in turn. */
    const asPlatformAdmin = (onboard: Array<unknown>, over: Record<string, unknown> = {}) =>
      serve({
        getMe: read('getMe', { subject_id: 's', subject_tenant_id: PLATFORM }),
        getTenant: read('getTenant', tenant(PLATFORM, 'Platform', { tenant_type: 'root' })),
        getOrganizations: read('getOrganizations', { items: [tenant('o1', 'Acme')] }),
        onboardOrganization: {
          fetch: (body: unknown) => {
            calls.push({ what: 'onboardOrganization', body });
            const answer = onboard.shift();
            return answer instanceof Error ? Promise.reject(answer) : Promise.resolve(answer);
          },
        },
        ...over,
      });
    const submit = async (name: string, owner: string, vendor = false) => {
      fireEvent.click(await shown('[data-org-new]'));
      fireEvent.change(screen.getByLabelText('org_create_name'), { target: { value: name } });
      fireEvent.change(screen.getByLabelText('org_create_owner'), { target: { value: owner } });
      if (vendor) fireEvent.click(await shown('[data-org-create-vendor]'));
      fireEvent.click(screen.getByText('org_create'));
    };
    const listReads = () => calls.filter((c) => c.what === 'getOrganizations').length;

    it('onboards through studio-organizations with the trimmed values, and shows the token until Done', async () => {
      asPlatformAdmin([MADE]);
      render(<OrganizationsSection />);
      await submit('  Globex  ', '  owner@globex.example ');
      await waitFor(() =>
        expect(calls.find((c) => c.what === 'onboardOrganization')?.body).toEqual({
          name: 'Globex',
          first_owner_email: 'owner@globex.example',
        })
      );
      expect(calls.some((c) => c.what === 'createTenant')).toBe(false);
      expect((await shown('[data-org-onboarded-token]')).textContent).toBe('tok-once');
      // Nothing closes the card but Done: the token is not shown again.
      expect(document.querySelector(`[data-org-onboarded="${ORG}"]`)).toBeTruthy();
      fireEvent.click(screen.getByText('org_onboarded_done'));
      await waitFor(() => expect(document.querySelector('[data-org-onboarded-token]')).toBeNull());
      expect(document.querySelector('[data-org-create]')).toBeNull();
    });

    it('finishes the organization a failed onboarding created, instead of creating another', async () => {
      const unfinished = Object.assign(new Error('400'), {
        response: {
          status: 400,
          data: {
            detail: `the organization was created as ${ORG} but its first owner could not be invited: bad address. Repeat this request with its organization_id to finish it (organization_id=${ORG}), with a good address.`,
          },
        },
      });
      asPlatformAdmin([unfinished, MADE]);
      render(<OrganizationsSection />);
      await shown('[data-org-new]');
      await waitFor(() => expect(listReads()).toBeGreaterThan(0));
      const before = listReads();
      await submit('Globex', 'owner@globex');
      expect(await screen.findByText('org_onboard_unfinished')).toBeTruthy();
      // The list is read again, so it shows the organization just created.
      await waitFor(() => expect(listReads()).toBeGreaterThan(before));

      fireEvent.change(screen.getByLabelText('org_create_owner'), { target: { value: 'owner@globex.example' } });
      fireEvent.click(screen.getByText('org_create'));
      await waitFor(() =>
        expect(calls.filter((c) => c.what === 'onboardOrganization').map((c) => c.body)).toEqual([
          { name: 'Globex', first_owner_email: 'owner@globex' },
          { name: 'Globex', first_owner_email: 'owner@globex.example', organization_id: ORG },
        ])
      );
      expect((await shown('[data-org-onboarded-token]')).textContent).toBe('tok-once');
      expect(calls.some((c) => c.what === 'createTenant')).toBe(false);
    });

    it('keeps the token when marking the organization a vendor fails after onboarding', async () => {
      asPlatformAdmin([MADE], { setVendor: () => ({ fetch: () => Promise.reject(new Error('boom')) }) });
      render(<OrganizationsSection />);
      await submit('Globex', 'owner@globex.example', true);
      expect((await shown('[data-org-onboarded-token]')).textContent).toBe('tok-once');
      expect(await screen.findByText('org_onboarded_vendor_failed')).toBeTruthy();
      expect(calls.filter((c) => c.what === 'onboardOrganization')).toHaveLength(1);
    });
  });

  it('flags same-named organizations for a platform administrator', async () => {
    serve({
      getMe: read('getMe', { subject_id: 's', subject_tenant_id: '00000000-0000-0000-0000-000000000001' }),
      getTenant: read('getTenant', tenant('00000000-0000-0000-0000-000000000001', 'Platform', { tenant_type: 'root' })),
      getOrganizations: read('getOrganizations', { items: [tenant('o1', 'Acme'), tenant('o2', 'acme')] }),
    });
    render(<OrganizationsSection />);
    await waitFor(() => expect(screen.getAllByText('org_same_name')).toHaveLength(2));
  });
});

// ADR-0087 Amendment 1: Git spaces are Admin's own tab (GitSpacesSection),
// no longer a card on Admin › Organizations.
describe('Organizations without Git spaces', () => {
  it('shows no Git space card, even to a platform administrator', async () => {
    const PLATFORM = '00000000-0000-0000-0000-000000000001';
    serve({
      getMe: read('getMe', { subject_id: 's', subject_tenant_id: PLATFORM }),
      getTenant: read('getTenant', tenant(PLATFORM, 'Platform', { tenant_type: 'root' })),
      getOrganizations: read('getOrganizations', { items: [tenant('o1', 'Acme')] }),
    });
    render(<OrganizationsSection />);
    await shown('[data-org-table]');
    expect(document.querySelector('[data-git-spaces]')).toBeNull();
    expect(calls.some((c) => c.what === 'gitSpaceRequests')).toBe(false);
  });
});
