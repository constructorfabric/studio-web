import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { stubResizeObserver } from '@frontx-test-utils/stubResizeObserver';
import { beforeEach, describe, expect, it, vi } from 'vitest';

// The kit's DataGrid measures its table.
stubResizeObserver();
// Base UI's checkbox builds a PointerEvent, which jsdom does not have.
globalThis.PointerEvent ??= MouseEvent as unknown as typeof PointerEvent;

const { service, calls } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  calls: [] as { what: string; body?: unknown }[],
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import { GitSpacesSection, actionsOf, rowsOf } from './GitSpacesSection';

const PLATFORM = '00000000-0000-0000-0000-000000000001';
const ORG_TYPE = 'gts.cf.core.am.tenant_type.v1~cf.studio.tenant.organization.v1~';

const org = (id: string, name: string) => ({
  id,
  name,
  status: 'active',
  tenant_type: ORG_TYPE,
  self_managed: false,
  depth: 1,
  child_count: 0,
});

const request = (id: string, name: string, status: string, patch: Record<string, unknown> = {}) => ({
  organization_id: id,
  organization_name: name,
  status,
  requested_by: 'u1',
  requested_at: '2026-12-15T10:00:00Z',
  progress: { member_added: false },
  updated_at: '2026-12-15T10:00:00Z',
  ...patch,
});

const read = (what: string, value: unknown) => {
  const fetch = () => {
    calls.push({ what });
    return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
  };
  return Object.assign(() => ({ fetch }), { fetch });
};

const mutation = (what: string) => ({
  fetch: (body: unknown) => {
    calls.push({ what, body });
    return Promise.resolve({});
  },
});

function serve(over: Record<string, unknown> = {}) {
  for (const key of Object.keys(service)) delete service[key];
  Object.assign(service, {
    getOrganizations: read('getOrganizations', {
      items: [
        org('o1', 'Acme'),
        org('o2', 'Globex'),
        org('o3', 'Initech'),
        org('o4', 'Umbrella'),
        org('o5', 'Hooli'),
        org('o6', 'Nobody'),
        { ...org('w1', 'A workspace'), tenant_type: 'ws' },
      ],
    }),
    gitSpaceSettings: read('gitSpaceSettings', {
      installation: {
        connection_id: 'c9',
        source: 'deployment_secret',
        label: 'Installation Git',
        base_url: 'https://git.example.test/',
        provisioner: true,
      },
      auto_approve: false,
    }),
    gitSpaceRequests: read('gitSpaceRequests', {
      items: [
        request('o1', 'Acme', 'pending', { note: 'please' }),
        request('o2', 'Globex', 'ready', { progress: { member_added: true, gitea_org: 'globex' } }),
        request('o3', 'Initech', 'failed', { last_error: 'Gitea answered 500' }),
        request('o4', 'Umbrella', 'rejected', { reason: 'not this quarter' }),
        request('o5', 'Hooli', 'provisioning'),
      ],
    }),
    createGitSpace: mutation('createGitSpace'),
    decideGitSpace: mutation('decideGitSpace'),
    setGitSpaceSettings: mutation('setGitSpaceSettings'),
    ...over,
  });
}

/** The element once it is there: `waitFor` retries only a callback that throws. */
async function shown(selector: string): Promise<HTMLElement> {
  return waitFor(() => {
    const found = document.querySelector(selector);
    if (!found) throw new Error(`no ${selector}`);
    return found as HTMLElement;
  });
}

const status = (id: string) =>
  document.querySelector(`[data-git-space-row="${id}"]`)?.closest('tr')?.querySelector('[data-git-space-status]')
    ?.getAttribute('data-git-space-status');

beforeEach(() => {
  calls.length = 0;
  serve();
});

describe('rowsOf and actionsOf', () => {
  it('gives every organization a row, and keeps a request of one not listed', () => {
    const rows = rowsOf([{ id: 'o1', name: 'Acme' }], [request('gone', 'Gone', 'ready') as never]);
    expect(rows.map((r) => [r.id, r.request?.status ?? null])).toEqual([
      ['o1', null],
      ['gone', 'ready'],
    ]);
  });

  it('offers Create to none or rejected, Approve and Reject to pending or failed', () => {
    expect(actionsOf(null)).toEqual({ create: true, approve: false, reject: false });
    for (const [s, want] of [
      ['pending', { create: false, approve: true, reject: true }],
      ['failed', { create: false, approve: true, reject: true }],
      ['provisioning', { create: false, approve: false, reject: false }],
      ['ready', { create: false, approve: false, reject: false }],
      ['rejected', { create: true, approve: false, reject: false }],
    ] as const) {
      expect(actionsOf(request('o', 'O', s) as never)).toEqual(want);
    }
  });
});

describe('Admin › Git spaces', () => {
  it('lists every organization with its Git space state', async () => {
    render(<GitSpacesSection />);
    await shown('[data-git-space-row="o6"]');
    expect(status('o1')).toBe('pending');
    expect(status('o2')).toBe('ready');
    expect(status('o3')).toBe('failed');
    expect(status('o4')).toBe('rejected');
    expect(status('o5')).toBe('provisioning');
    expect(status('o6')).toBe('none');
    // A workspace is not an organization.
    expect(document.querySelector('[data-git-space-row="w1"]')).toBeNull();
    // Ready: the Gitea organization, linked on the installation Git.
    const link = (await shown('[data-git-space-gitea="o2"] a')) as HTMLAnchorElement;
    expect(link.textContent).toBe('globex');
    expect(link.getAttribute('href')).toBe('https://git.example.test/globex');
    // Failed: the error; rejected: the reason.
    expect(screen.getByText('Gitea answered 500')).toBeTruthy();
    expect(screen.getByText('git_space_reason')).toBeTruthy();
    // The installation says where it came from.
    expect(screen.getByText('git_space_from_secret')).toBeTruthy();
    // What each row takes.
    expect(document.querySelector('[data-git-space-create="o6"]')).toBeTruthy();
    expect(document.querySelector('[data-git-space-create="o4"]')).toBeTruthy();
    expect(document.querySelector('[data-git-space-create="o1"]')).toBeNull();
    expect(document.querySelector('[data-git-space-approve="o2"]')).toBeNull();
    expect(document.querySelector('[data-git-space-approve="o5"]')).toBeNull();
    expect(document.querySelector('[data-git-space-approve="o3"]')?.textContent).toBe('git_space_retry');
    expect(document.querySelector('[data-git-space-approve="o1"]')?.textContent).toBe('git_space_approve');
  });

  it('creates a Git space for an organization with none, and reads again', async () => {
    render(<GitSpacesSection />);
    const before = calls.filter((c) => c.what === 'gitSpaceRequests').length;
    fireEvent.click(await shown('[data-git-space-create="o6"]'));
    await waitFor(() =>
      expect(calls.find((c) => c.what === 'createGitSpace')?.body).toEqual({ organization_id: 'o6' })
    );
    await waitFor(() => expect(calls.filter((c) => c.what === 'gitSpaceRequests').length).toBeGreaterThan(before));
  });

  it('approves a pending request and retries a failed one', async () => {
    render(<GitSpacesSection />);
    fireEvent.click(await shown('[data-git-space-approve="o1"]'));
    await waitFor(() =>
      expect(calls.filter((c) => c.what === 'decideGitSpace').map((c) => c.body)).toEqual([
        { organization_id: 'o1', decision: 'approve' },
      ])
    );
    fireEvent.click(await shown('[data-git-space-approve="o3"]:not([disabled])'));
    await waitFor(() =>
      expect(calls.filter((c) => c.what === 'decideGitSpace').map((c) => c.body)).toContainEqual({
        organization_id: 'o3',
        decision: 'approve',
      })
    );
  });

  it('rejects only with a reason', async () => {
    render(<GitSpacesSection />);
    fireEvent.click(await shown('[data-git-space-reject="o1"]'));
    const submit = (await shown('[data-git-space-reject-submit="o1"]')) as HTMLButtonElement;
    expect(submit.disabled).toBe(true);
    fireEvent.change(await shown('[data-git-space-reason="o1"]'), { target: { value: ' not this quarter ' } });
    await waitFor(() => expect(submit.disabled).toBe(false));
    fireEvent.click(submit);
    await waitFor(() =>
      expect(calls.find((c) => c.what === 'decideGitSpace')?.body).toEqual({
        organization_id: 'o1',
        decision: 'reject',
        reason: 'not this quarter',
      })
    );
  });

  it('turns automatic approval on', async () => {
    render(<GitSpacesSection />);
    fireEvent.click(await shown('[data-git-space-auto]'));
    await waitFor(() =>
      expect(calls.find((c) => c.what === 'setGitSpaceSettings')?.body).toEqual({ auto_approve: true })
    );
  });

  it('creates nothing without an installation Git', async () => {
    serve({ gitSpaceSettings: read('gitSpaceSettings', { installation: null, auto_approve: false }) });
    render(<GitSpacesSection />);
    expect(await screen.findByText('git_space_no_installation')).toBeTruthy();
    expect(((await shown('[data-git-space-create="o6"]')) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows the gear's refusal of an action", async () => {
    serve({
      decideGitSpace: {
        fetch: () =>
          Promise.reject(
            Object.assign(new Error('400'), { response: { status: 400, data: { detail: 'No installation Git' } } })
          ),
      },
    });
    render(<GitSpacesSection />);
    fireEvent.click(await shown('[data-git-space-approve="o1"]'));
    expect(await screen.findByText('No installation Git')).toBeTruthy();
  });

  it("leaves a kit's section to the kit: an anchor below the settings, told again once the list is read again", async () => {
    render(<GitSpacesSection />);
    const anchor = await shown('[data-kit-content-anchor]');
    expect(anchor.dataset.kitContentAnchor).toBe('admin.git-spaces.content');
    expect(anchor.childElementCount).toBe(0);
    const settings = document.querySelector('[data-git-spaces]') as HTMLElement;
    const table = document.querySelector('[data-git-space-table]') as HTMLElement;
    expect(settings.compareDocumentPosition(anchor) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(anchor.compareDocumentPosition(table) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    const told: unknown[] = [];
    const hear = (e: Event) => told.push((e as CustomEvent<{ name: string }>).detail.name);
    window.addEventListener('studio:kit-content-changed', hear);
    try {
      await shown('[data-git-space-row="o6"]');
      expect(told).toEqual([]);
      fireEvent.click(await shown('[data-git-space-create="o6"]'));
      await waitFor(() => expect(told).toEqual(['admin.git-spaces.content']));
    } finally {
      window.removeEventListener('studio:kit-content-changed', hear);
    }
  });

  it('shows the refusal of the reads to anybody else', async () => {
    serve({
      gitSpaceSettings: read(
        'gitSpaceSettings',
        Object.assign(new Error('403'), {
          response: { status: 403, data: { detail: 'Only a platform administrator may' } },
        })
      ),
    });
    render(<GitSpacesSection />);
    await shown('[data-git-spaces-refused]');
    expect(screen.getByText('Only a platform administrator may')).toBeTruthy();
    // Nothing of a kit's either.
    expect(document.querySelector('[data-kit-content-anchor]')).toBeNull();
  });
});

// The organization's platform is the root: what the section lists under.
it('reads the platform root organizations', async () => {
  const seen: unknown[] = [];
  serve({
    getOrganizations: Object.assign(
      (arg: unknown) => {
        seen.push(arg);
        return { fetch: () => Promise.resolve({ items: [] }) };
      },
      { fetch: () => Promise.resolve({ items: [] }) }
    ),
  });
  render(<GitSpacesSection />);
  await waitFor(() => expect(seen).toEqual([{ tenantId: PLATFORM }]));
});
