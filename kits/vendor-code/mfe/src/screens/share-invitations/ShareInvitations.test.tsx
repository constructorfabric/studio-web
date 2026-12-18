import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectShare } from '../../api/types';

const { service, accounts, cache, bridge, openPlace, live, invitations } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  accounts: { getProjects: (p: { parentId: string }) => ({ key: ['projects', p.parentId] }) },
  cache: { invalidate: vi.fn(() => Promise.resolve()) },
  bridge: { id: 'bridge' },
  openPlace: vi.fn(),
  live: { matches: null as null | ((event: unknown) => boolean), refresh: null as null | (() => void) },
  invitations: { value: [] as unknown[] | Error },
}));

vi.mock('../../i18n', () => {
  const t = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
  t.count = (key: string, count: number) => `${key} ${count}`;
  return { useVendorSnapshotsTranslations: () => ({ t, loading: false }) };
});
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: { id: 'company', name: 'Northwind' }, loading: false, failed: false }),
  useWorkspace: () => ({ workspace: { id: 'ws-1', name: 'Main' }, loading: false }),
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

const answered: Array<{ shareId: string; organizationId: string; answer: string }> = [];
let answerWith: (answer: string) => Promise<unknown>;

beforeEach(() => {
  answered.length = 0;
  cache.invalidate.mockClear();
  openPlace.mockClear();
  invitations.value = [invited];
  service.invitations = () => ({
    fetch: () => (invitations.value instanceof Error ? Promise.reject(invitations.value) : Promise.resolve({ items: invitations.value, total: 1 })),
  });
  answerWith = (answer) => {
    const state = answer === 'accept' ? 'accepted' : 'declined';
    const linked = answer === 'accept' ? { linked_project_id: 'cp1', linked_version: 1 } : {};
    invitations.value = [{ ...invited, state, ...linked }];
    return Promise.resolve({ ...invited, state });
  };
  service.answerShare = (p: { shareId: string; organizationId: string; answer: string }) => ({
    fetch: () => {
      answered.push(p);
      return answerWith(p.answer);
    },
  });
  service.tenant = ({ tenantId }: { tenantId: string }) => ({
    fetch: () => Promise.resolve({ id: tenantId, name: 'Shop', parent_id: 'ws-1' }),
  });
});

afterEach(cleanup);

const row = () => document.querySelector('[data-invitation="s1"]') as HTMLElement;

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
    await waitFor(() => expect(row()).not.toBeNull());

    fireEvent.click(row().querySelector('[data-invitation-accept]') as HTMLElement);

    await waitFor(() => expect(row().querySelector('[data-invitation-badge="accepted"]')).not.toBeNull());
    expect(answered).toEqual([{ shareId: 's1', organizationId: 'company', answer: 'accept' }]);
    // The workspace's project list is read again: the company's project joins it.
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['projects', 'ws-1'] });
    await waitFor(() => expect(row().querySelector('[data-invitation-open]')).not.toBeNull());
    expect(row().querySelector('[data-invitation-accept]')).toBeNull();

    fireEvent.click(row().querySelector('[data-invitation-open]') as HTMLElement);
    await waitFor(() =>
      expect(openPlace).toHaveBeenCalledWith(bridge, { organizationId: 'company', workspaceId: 'ws-1', projectId: 'cp1' })
    );
  });

  it('reads the list and the projects again when a run ends while the company project is being made', async () => {
    render(<ShareInvitations />);
    await waitFor(() => expect(row()).not.toBeNull());
    const runEnding = { seq: 1, kind: 'task.succeeded', subject_type: 'task_run', subject_id: 'r1', payload: { state: 'succeeded', task_type: 'organizations.project_create' } };
    expect(live.matches?.(runEnding)).toBe(false);

    fireEvent.click(row().querySelector('[data-invitation-accept]') as HTMLElement);
    await waitFor(() => expect(row().querySelector('[data-invitation-open]')).not.toBeNull());
    expect(live.matches?.(runEnding)).toBe(true);

    cache.invalidate.mockClear();
    act(() => live.refresh?.());
    expect(cache.invalidate).toHaveBeenCalledWith({ key: ['projects', 'ws-1'] });
  });

  it('says when the company project asked to open is not there yet', async () => {
    // Its creation run has not made the project's tenant yet.
    service.tenant = () => ({ fetch: () => Promise.reject(refusal(404, {})) });
    render(<ShareInvitations />);
    await waitFor(() => expect(row()).not.toBeNull());
    fireEvent.click(row().querySelector('[data-invitation-accept]') as HTMLElement);
    await waitFor(() => expect(row().querySelector('[data-invitation-open]')).not.toBeNull());

    fireEvent.click(row().querySelector('[data-invitation-open]') as HTMLElement);
    await waitFor(() => expect(row().textContent).toContain('invitation_project_not_yet'));
    expect(openPlace).not.toHaveBeenCalled();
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
    await waitFor(() => expect(row()).not.toBeNull());

    fireEvent.click(row().querySelector('[data-invitation-accept]') as HTMLElement);

    await waitFor(() => expect(row().querySelector('[data-invitation-refused="SHARE_REVOKED"]')).not.toBeNull());
    expect(row().querySelector('[data-invitation-refused]')?.textContent).toContain('invitation_refused_revoked');
    await waitFor(() => expect(row().querySelector('[data-invitation-badge="revoked"]')).not.toBeNull());
    expect(row().querySelector('[data-invitation-accept]')).toBeNull();
  });

  it("shows the gear's own words for a refusal it does not know, and lets the person try again", async () => {
    answerWith = () => Promise.reject(refusal(503, { detail: 'AUDIT_UNAVAILABLE: nothing changed' }));
    render(<ShareInvitations />);
    await waitFor(() => expect(row()).not.toBeNull());

    fireEvent.click(row().querySelector('[data-invitation-accept]') as HTMLElement);

    await waitFor(() => expect(row().querySelector('[data-invitation-refused]')?.textContent).toBe('AUDIT_UNAVAILABLE: nothing changed'));
    expect(row().querySelector('[data-invitation-accept]')).not.toBeNull();
  });
});
