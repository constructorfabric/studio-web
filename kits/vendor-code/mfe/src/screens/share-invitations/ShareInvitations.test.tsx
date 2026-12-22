import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AcceptShareBody, ProjectShare, ShareWorkspacePlan } from '../../api/types';

const { service, accounts, cache, bridge, openPlace, live, invitations, scope } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  accounts: {
    getProjects: (p: { parentId: string }) => ({ key: ['projects', p.parentId] }),
    getWorkspaces: (p: { organizationId: string }) => ({ key: ['workspaces', p.organizationId] }),
  },
  cache: { invalidate: vi.fn(() => Promise.resolve()) },
  bridge: { id: 'bridge', executeActionsChain: vi.fn() },
  openPlace: vi.fn(),
  live: { matches: null as null | ((event: unknown) => boolean), refresh: null as null | (() => void) },
  invitations: { value: [] as unknown[] | Error },
  /** The workspace the block is told of: a workspace's project list, or none (the Inbox, Organization › Workspaces). */
  scope: { workspace: { id: 'ws-1', name: 'Main' } as { id: string; name: string } | null },
}));

vi.mock('../../i18n', () => {
  const t = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
  t.count = (key: string, count: number) => `${key} ${count}`;
  return { useVendorSnapshotsTranslations: () => ({ t, loading: false }) };
});
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: { id: 'company', name: 'Northwind' }, loading: false, failed: false }),
  useWorkspace: () => ({ workspace: scope.workspace, loading: false }),
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
  useScreenLanguage: () => 'en',
  openPlace,
  useStudioEventRefresh: (matches: (event: unknown) => boolean, refresh: () => void) => {
    live.matches = matches;
    live.refresh = refresh;
  },
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: {
    has: () => true,
    register: vi.fn(),
    getService: (cls: { name?: string }) => (cls?.name === 'AccountsApiService' ? accounts : service),
  },
  useQueryCache: () => cache,
  useMfeBridge: () => bridge,
}));

import { ShareInvitations } from './ShareInvitations';

const invited: ProjectShare = {
  id: 's1',
  side: 'company',
  vendor_organization_id: 'vendor',
  vendor_name: 'Acme',
  project_name: 'Shop',
  company_organization_id: 'company',
  company_name: 'Northwind',
  state: 'invited',
  parts: [{ kind: 'repository' }, { kind: 'repository' }, { kind: 'specifications' }],
  latest_version: 1,
  invited_by: 'someone',
  invited_at: '2026-12-01T10:00:00Z',
  updated_at: '2026-12-01T10:00:00Z',
  whole_project: true,
  private: true,
};

const refusal = (status: number, data: unknown) =>
  Object.assign(new Error('Request failed'), { response: { status, data } });

const vendorsWorkspace = { id: 'ws-acme', name: 'Acme — projects', found_by: 'marker' as const, created: false };
const withVendors: ShareWorkspacePlan = {
  workspace: vendorsWorkspace,
  default_name: 'Acme — projects',
  workspaces: [{ id: 'ws-1', name: 'Main', created: false }, vendorsWorkspace],
};
const withoutVendors: ShareWorkspacePlan = {
  workspace: null,
  default_name: 'Acme — projects',
  workspaces: [{ id: 'ws-1', name: 'Main', created: false }],
};

const answered: Array<{ shareId: string; organizationId: string; answer: string }> = [];
const bodies: Array<AcceptShareBody | undefined> = [];
let answerWith: (answer: string, body?: AcceptShareBody) => Promise<unknown>;
let plan: ShareWorkspacePlan | Error;

beforeEach(() => {
  scope.workspace = { id: 'ws-1', name: 'Main' };
  answered.length = 0;
  bodies.length = 0;
  plan = withVendors;
  cache.invalidate.mockClear();
  openPlace.mockClear();
  bridge.executeActionsChain.mockClear();
  invitations.value = [invited];
  service.invitations = () => ({
    fetch: () => (invitations.value instanceof Error ? Promise.reject(invitations.value) : Promise.resolve({ items: invitations.value, total: 1 })),
  });
  answerWith = (answer, body) => {
    const state = answer === 'accept' ? 'accepted' : 'declined';
    const linked = answer === 'accept' ? { linked_project_id: 'cp1', linked_version: 1 } : {};
    invitations.value = [{ ...invited, state, ...linked }];
    const workspace =
      answer !== 'accept'
        ? null
        : body?.workspace_name
          ? { id: 'ws-new', name: body.workspace_name, created: true }
          : body?.workspace_id
            ? { id: body.workspace_id, name: 'Main', found_by: 'choice', created: false }
            : vendorsWorkspace;
    return Promise.resolve({ ...invited, state, ...linked, workspace, project_error: null });
  };
  service.answerShare = (p: { shareId: string; organizationId: string; answer: string }) => ({
    fetch: (body?: AcceptShareBody) => {
      answered.push(p);
      bodies.push(body);
      return answerWith(p.answer, body);
    },
  });
  service.shareWorkspace = () => ({
    fetch: () => (plan instanceof Error ? Promise.reject(plan) : Promise.resolve(plan)),
  });
  service.tenant = ({ tenantId }: { tenantId: string }) => ({
    fetch: () => Promise.resolve({ id: tenantId, name: 'Shop', parent_id: 'ws-1' }),
  });
});

afterEach(cleanup);

const row = () => document.querySelector('[data-invitation="s1"]') as HTMLElement;
const acceptButton = () => row().querySelector('[data-invitation-accept]') as HTMLButtonElement;

/** The row is drawn and its plan read: Accept waits for where the project goes. */
async function ready() {
  await waitFor(() => expect(row()).not.toBeNull());
  await waitFor(() => expect(acceptButton().disabled).toBe(false));
}

describe('Invitations from vendors', () => {
  it('lists an invitation waiting for an answer: the vendor, the project, what it offers and when', async () => {
    render(<ShareInvitations />);

    await waitFor(() => expect(row()).not.toBeNull());
    expect(screen.getByText('invitations_title')).toBeTruthy();
    expect(row().textContent).toContain('invitation_title {"vendor":"Acme","project":"Shop"}');
    expect(row().querySelector('[data-invitation-part="repository"]')?.textContent).toBe('invitation_part_repositories 2');
    expect(row().querySelector('[data-invitation-part="specifications"]')).not.toBeNull();
    expect(row().textContent).toContain('2026');
    expect(row().querySelector('[data-invitation-accept]')).not.toBeNull();
    expect(row().querySelector('[data-invitation-decline]')).not.toBeNull();
  });

  it('draws nothing for anybody but an owner of the organization', async () => {
    invitations.value = refusal(403, { context: { reason: 'NOT_AN_OWNER' } });
    render(<ShareInvitations />);

    await act(async () => {});
    expect(document.querySelector('[data-share-invitations]')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('draws nothing when no invitation waits', async () => {
    invitations.value = [{ ...invited, state: 'accepted' }, { ...invited, id: 's2', state: 'declined' }];
    render(<ShareInvitations />);

    await act(async () => {});
    expect(document.querySelector('[data-share-invitations]')).toBeNull();
  });

  it('accepts: the answer goes to the gear, the list is read again, and the company project shows with a way to open it', async () => {
    render(<ShareInvitations />);
    await ready();

    fireEvent.click(acceptButton());

    await waitFor(() => expect(row().querySelector('[data-invitation-badge="accepted"]')).not.toBeNull());
    expect(answered).toEqual([{ shareId: 's1', organizationId: 'company', answer: 'accept' }]);
    // Into the vendor's workspace the gear named: no choice sent.
    expect(bodies).toEqual([undefined]);
    // The project lists are read again: the one on screen, and the one the company's project joins.
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['projects', 'ws-1'] });
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['projects', 'ws-acme'] });
    await waitFor(() => expect(row().querySelector('[data-invitation-open]')).not.toBeNull());
    expect(row().querySelector('[data-invitation-accept]')).toBeNull();

    fireEvent.click(row().querySelector('[data-invitation-open]') as HTMLElement);
    await waitFor(() =>
      expect(openPlace).toHaveBeenCalledWith(bridge, { organizationId: 'company', workspaceId: 'ws-1', projectId: 'cp1' })
    );
  });

  it('reads the list and the projects again when a run ends while the company project is being made', async () => {
    render(<ShareInvitations />);
    await ready();
    const runEnding = { seq: 1, kind: 'task.succeeded', subject_type: 'task_run', subject_id: 'r1', payload: { state: 'succeeded', task_type: 'organizations.project_create' } };
    expect(live.matches?.(runEnding)).toBe(false);

    fireEvent.click(acceptButton());
    await waitFor(() => expect(row().querySelector('[data-invitation-open]')).not.toBeNull());
    expect(live.matches?.(runEnding)).toBe(true);

    cache.invalidate.mockClear();
    act(() => live.refresh?.());
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['projects', 'ws-1'] });
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['projects', 'ws-acme'] });
    // The workspace it went to counts one project more on Organization › Workspaces.
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['workspaces', 'company'] });
  });

  it('says when the company project asked to open is not there yet', async () => {
    // Its creation run has not made the project's tenant yet.
    service.tenant = () => ({ fetch: () => Promise.reject(refusal(404, {})) });
    render(<ShareInvitations />);
    await ready();
    fireEvent.click(acceptButton());
    await waitFor(() => expect(row().querySelector('[data-invitation-open]')).not.toBeNull());

    fireEvent.click(row().querySelector('[data-invitation-open]') as HTMLElement);
    await waitFor(() => expect(row().textContent).toContain('invitation_project_not_yet'));
    expect(openPlace).not.toHaveBeenCalled();
  });

  it('says why the company project could not be opened when its read fails, and lets the person try again', async () => {
    let read = (): Promise<unknown> => Promise.reject(refusal(503, { detail: 'accounts are down' }));
    service.tenant = () => ({ fetch: () => read() });
    render(<ShareInvitations />);
    await ready();
    fireEvent.click(acceptButton());
    await waitFor(() => expect(row().querySelector('[data-invitation-open]')).not.toBeNull());

    fireEvent.click(row().querySelector('[data-invitation-open]') as HTMLElement);
    await waitFor(() => expect(row().querySelector('[data-invitation-open-failed]')).not.toBeNull());
    expect(row().querySelector('[data-invitation-open-failed]')?.textContent).toContain('accounts are down');
    expect(row().textContent).not.toContain('invitation_project_not_yet');

    read = () => Promise.resolve({ id: 'cp1', name: 'Shop', parent_id: 'ws-acme' });
    fireEvent.click(row().querySelector('[data-invitation-open]') as HTMLElement);
    await waitFor(() =>
      expect(openPlace).toHaveBeenCalledWith(bridge, { organizationId: 'company', workspaceId: 'ws-acme', projectId: 'cp1' })
    );
    expect(row().querySelector('[data-invitation-open-failed]')).toBeNull();
  });

  it('asks before declining, and sends nothing when the person keeps the invitation', async () => {
    render(<ShareInvitations />);
    await waitFor(() => expect(row()).not.toBeNull());

    fireEvent.click(row().querySelector('[data-invitation-decline]') as HTMLElement);
    await waitFor(() => expect(screen.getByRole('alertdialog')).toBeTruthy());
    expect(screen.getByRole('alertdialog').textContent).toContain('invitation_decline_title {"vendor":"Acme","project":"Shop"}');
    fireEvent.click(screen.getByRole('button', { name: 'cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(answered).toEqual([]);

    fireEvent.click(row().querySelector('[data-invitation-decline]') as HTMLElement);
    await waitFor(() => expect(screen.getByRole('alertdialog')).toBeTruthy());
    fireEvent.click(document.querySelector('[data-invitation-decline-confirm]') as HTMLElement);

    await waitFor(() => expect(row().querySelector('[data-invitation-badge="declined"]')).not.toBeNull());
    expect(answered).toEqual([{ shareId: 's1', organizationId: 'company', answer: 'decline' }]);
    expect(row().textContent).toContain('invitation_declined_note');
    expect(cache.invalidate).not.toHaveBeenCalled();
  });

  it("shows why an answer was refused, in the person's language when the gear names a reason it knows", async () => {
    answerWith = () => {
      invitations.value = [{ ...invited, state: 'revoked' }];
      return Promise.reject(
        refusal(400, { context: { violations: [{ type: 'SHARE_REVOKED', subject: 'share', description: 'the share was revoked' }] } })
      );
    };
    render(<ShareInvitations />);
    await ready();

    fireEvent.click(acceptButton());

    await waitFor(() => expect(row().querySelector('[data-invitation-refused="SHARE_REVOKED"]')).not.toBeNull());
    expect(row().querySelector('[data-invitation-refused]')?.textContent).toContain('invitation_refused_revoked');
    await waitFor(() => expect(row().querySelector('[data-invitation-badge="revoked"]')).not.toBeNull());
    expect(row().querySelector('[data-invitation-accept]')).toBeNull();
  });

  it("shows the gear's own words for a refusal it does not know, and lets the person try again", async () => {
    answerWith = () => Promise.reject(refusal(503, { detail: 'AUDIT_UNAVAILABLE: nothing changed' }));
    render(<ShareInvitations />);
    await ready();

    fireEvent.click(acceptButton());

    await waitFor(() => expect(row().querySelector('[data-invitation-refused]')?.textContent).toBe('AUDIT_UNAVAILABLE: nothing changed'));
    expect(row().querySelector('[data-invitation-accept]')).not.toBeNull();
  });
});

describe("where the company's project goes", () => {
  it("says the vendor's workspace when the company has one, and accepts into it at once", async () => {
    render(<ShareInvitations />);
    await ready();

    expect(row().querySelector('[data-invitation-goes-to="ws-acme"]')?.textContent).toBe(
      'invitation_goes_to {"workspace":"Acme — projects"}'
    );
    fireEvent.click(acceptButton());

    await waitFor(() => expect(row().querySelector('[data-invitation-workspace="invitation_workspace_used"]')).not.toBeNull());
    expect(bodies).toEqual([undefined]);
    expect(document.querySelector('[data-invitation-place]')).toBeNull();
    // No workspace was made: the organization's list stands, and the shell is told nothing.
    expect(cache.invalidate).not.toHaveBeenCalledWith({ key: ['workspaces', 'company'] });
    expect(bridge.executeActionsChain).not.toHaveBeenCalled();
    // It is not the workspace on screen: the entry leads there.
    fireEvent.click(row().querySelector('[data-invitation-open-workspace="ws-acme"]') as HTMLElement);
    expect(openPlace).toHaveBeenCalledWith(bridge, { organizationId: 'company', workspaceId: 'ws-acme' });
  });

  it('offers no way to the workspace on screen when the project goes there', async () => {
    scope.workspace = { id: 'ws-acme', name: 'Acme — projects' };
    render(<ShareInvitations />);
    await ready();
    fireEvent.click(acceptButton());

    await waitFor(() => expect(row().querySelector('[data-invitation-workspace="invitation_workspace_used"]')).not.toBeNull());
    expect(row().querySelector('[data-invitation-open-workspace]')).toBeNull();
  });

  it('asks first when the company has none: a new workspace named after the vendor, editable', async () => {
    plan = withoutVendors;
    render(<ShareInvitations />);
    await ready();
    expect(row().querySelector('[data-invitation-goes-to]')).toBeNull();

    fireEvent.click(acceptButton());
    await waitFor(() => expect(document.querySelector('[data-invitation-place="s1"]')).not.toBeNull());
    expect(answered).toEqual([]);
    const name = document.querySelector('[data-invitation-place-name]') as HTMLInputElement;
    // The default name in the person's language.
    expect(name.value).toBe('invitation_place_default_name {"vendor":"Acme"}');
    fireEvent.change(name, { target: { value: '  Acme work ' } });
    fireEvent.submit(document.querySelector('[data-invitation-place="s1"]') as HTMLElement);

    await waitFor(() => expect(row().querySelector('[data-invitation-workspace="invitation_workspace_made"]')).not.toBeNull());
    expect(bodies).toEqual([{ workspace_name: 'Acme work' }]);
    // The new workspace joins the organization's list, and the project the workspace's.
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['workspaces', 'company'] });
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['projects', 'ws-1'] });
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['projects', 'ws-new'] });
    // The shell's workspace menu reads its own catalog: it is told of the new workspace.
    expect(bridge.executeActionsChain).toHaveBeenCalledWith({
      action: expect.objectContaining({
        payload: { kind: 'created', workspace: { id: 'ws-new', name: 'Acme work' }, organizationId: 'company' },
      }),
    });
  });

  it('puts the project in a workspace the company has, when the person picks one', async () => {
    plan = withoutVendors;
    render(<ShareInvitations />);
    await ready();
    fireEvent.click(acceptButton());
    await waitFor(() => expect(document.querySelector('[data-invitation-place="s1"]')).not.toBeNull());

    fireEvent.change(document.querySelector('[data-invitation-place-where]') as HTMLSelectElement, {
      target: { value: 'ws-1' },
    });
    expect(document.querySelector('[data-invitation-place-name]')).toBeNull();
    fireEvent.submit(document.querySelector('[data-invitation-place="s1"]') as HTMLElement);

    await waitFor(() => expect(bodies).toEqual([{ workspace_id: 'ws-1' }]));
  });

  it('sends nothing when the person closes the question, and nothing with an empty name', async () => {
    plan = withoutVendors;
    render(<ShareInvitations />);
    await ready();
    fireEvent.click(acceptButton());
    await waitFor(() => expect(document.querySelector('[data-invitation-place="s1"]')).not.toBeNull());

    fireEvent.change(document.querySelector('[data-invitation-place-name]') as HTMLInputElement, { target: { value: '   ' } });
    expect((document.querySelector('[data-invitation-place-accept]') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.submit(document.querySelector('[data-invitation-place="s1"]') as HTMLElement);
    fireEvent.click(screen.getByRole('button', { name: 'cancel' }));

    await waitFor(() => expect(document.querySelector('[data-invitation-place]')).toBeNull());
    expect(answered).toEqual([]);
  });

  it('leaves the choice to the gear when where the project goes could not be read', async () => {
    plan = refusal(503, { detail: 'down' });
    render(<ShareInvitations />);
    await ready();
    fireEvent.click(acceptButton());

    await waitFor(() => expect(bodies).toEqual([undefined]));
    expect(document.querySelector('[data-invitation-place]')).toBeNull();
  });

  it('says why the company project was not made on accept', async () => {
    const accept = answerWith;
    answerWith = async (answer, body) => ({
      ...((await accept(answer, body)) as ProjectShare),
      linked_project_id: null,
      project_error: "the company's project: studio-tasks is not running here",
    });
    render(<ShareInvitations />);
    await ready();
    fireEvent.click(acceptButton());

    await waitFor(() => expect(row().querySelector('[data-invitation-project-error]')).not.toBeNull());
    expect(row().querySelector('[data-invitation-project-error]')?.textContent).toContain('studio-tasks is not running here');
  });
});

/**
 * The Inbox and Organization › Workspaces draw the block outside any
 * workspace (ADR-0086 Amendment 4): a company that has none yet answers there.
 */
describe('with no workspace at all', () => {
  /** The keys of the reads asked again, in order. */
  const invalidated = () => (cache.invalidate.mock.calls as unknown as Array<[{ key: unknown }]>).map(([d]) => d.key);
  /** The company has no workspace: none of the vendor's, none to choose. */
  const nothing: ShareWorkspacePlan = { workspace: null, default_name: 'Acme — projects', workspaces: [] };

  beforeEach(() => {
    scope.workspace = null;
    plan = nothing;
  });

  it('lists the invitation outside a workspace', async () => {
    render(<ShareInvitations />);

    await waitFor(() => expect(row()).not.toBeNull());
    expect(row().textContent).toContain('invitation_title {"vendor":"Acme","project":"Shop"}');
    expect(row().querySelector('[data-invitation-accept]')).not.toBeNull();
    expect(row().querySelector('[data-invitation-decline]')).not.toBeNull();
  });

  it('draws nothing for anybody but an owner: no block, no error', async () => {
    invitations.value = refusal(403, { context: { reason: 'NOT_AN_OWNER' } });
    render(<ShareInvitations />);

    await act(async () => {});
    expect(document.querySelector('[data-share-invitations]')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('accepts into a new workspace named after the vendor, assuming none on screen, and leads to it and the project', async () => {
    service.tenant = ({ tenantId }: { tenantId: string }) => ({
      fetch: () => Promise.resolve({ id: tenantId, name: 'Shop', parent_id: 'ws-new' }),
    });
    render(<ShareInvitations />);
    await ready();

    fireEvent.click(acceptButton());
    await waitFor(() => expect(document.querySelector('[data-invitation-place="s1"]')).not.toBeNull());
    // Nothing to choose but a new workspace.
    const where = document.querySelector('[data-invitation-place-where]') as HTMLSelectElement;
    expect([...where.options].map((o) => o.value)).toEqual(['']);
    fireEvent.submit(document.querySelector('[data-invitation-place="s1"]') as HTMLElement);

    await waitFor(() => expect(row().querySelector('[data-invitation-workspace="invitation_workspace_made"]')).not.toBeNull());
    expect(answered).toEqual([{ shareId: 's1', organizationId: 'company', answer: 'accept' }]);
    expect(bodies).toEqual([{ workspace_name: 'invitation_place_default_name {"vendor":"Acme"}' }]);
    // What is read again: the organization's workspaces and the new one's projects, nothing of a workspace on screen.
    expect(invalidated()).toEqual(
      expect.arrayContaining([['workspaces', 'company'], ['projects', 'ws-new']])
    );
    expect(cache.invalidate).toHaveBeenCalledTimes(2);
    // The shell's workspace menu gains the new workspace.
    expect(bridge.executeActionsChain).toHaveBeenCalledWith({
      action: expect.objectContaining({
        payload: { kind: 'created', workspace: { id: 'ws-new', name: 'invitation_place_default_name {"vendor":"Acme"}' }, organizationId: 'company' },
      }),
    });

    fireEvent.click(row().querySelector('[data-invitation-open-workspace="ws-new"]') as HTMLElement);
    expect(openPlace).toHaveBeenCalledWith(bridge, { organizationId: 'company', workspaceId: 'ws-new' });

    await waitFor(() => expect(row().querySelector('[data-invitation-open]')).not.toBeNull());
    fireEvent.click(row().querySelector('[data-invitation-open]') as HTMLElement);
    await waitFor(() =>
      expect(openPlace).toHaveBeenCalledWith(bridge, { organizationId: 'company', workspaceId: 'ws-new', projectId: 'cp1' })
    );
  });

  it("accepts at once into the vendor's workspace when the company has one, still with none on screen", async () => {
    plan = withVendors;
    render(<ShareInvitations />);
    await ready();

    fireEvent.click(acceptButton());

    await waitFor(() => expect(row().querySelector('[data-invitation-workspace="invitation_workspace_used"]')).not.toBeNull());
    expect(bodies).toEqual([undefined]);
    expect(invalidated()).toEqual([['projects', 'ws-acme']]);
    expect(row().querySelector('[data-invitation-open-workspace="ws-acme"]')).not.toBeNull();
  });

  it('reads the workspaces and the projects again when a run ends while the company project is being made', async () => {
    render(<ShareInvitations />);
    await ready();
    fireEvent.click(acceptButton());
    await waitFor(() => expect(document.querySelector('[data-invitation-place="s1"]')).not.toBeNull());
    fireEvent.submit(document.querySelector('[data-invitation-place="s1"]') as HTMLElement);
    await waitFor(() => expect(row().querySelector('[data-invitation-open]')).not.toBeNull());

    const runEnding = { seq: 1, kind: 'task.succeeded', subject_type: 'task_run', subject_id: 'r1', payload: { state: 'succeeded', task_type: 'organizations.project_create' } };
    expect(live.matches?.(runEnding)).toBe(true);
    cache.invalidate.mockClear();
    act(() => live.refresh?.());
    expect(invalidated()).toEqual(
      expect.arrayContaining([['projects', 'ws-new'], ['workspaces', 'company']])
    );
    expect(cache.invalidate).toHaveBeenCalledTimes(2);
  });
});
