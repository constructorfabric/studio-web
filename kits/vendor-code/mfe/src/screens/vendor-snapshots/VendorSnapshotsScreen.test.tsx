import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { stubResizeObserver } from '@frontx-test-utils/stubResizeObserver';
import type { VendorSnapshot } from '../../api/types';

// The kit's DataGrid measures its table.
stubResizeObserver();

const ROOT = '00000000-0000-0000-0000-000000000001';

const { service, org } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  org: { value: { id: 'vendor', name: 'FrontX vendor' } as { id: string; name: string } | null },
}));

vi.mock('../../i18n', () => {
  const t = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
  return { useVendorSnapshotsTranslations: () => ({ t, loading: false }) };
});
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: org.value, loading: false, failed: false }),
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import { VendorSnapshotsScreen } from './VendorSnapshotsScreen';

const answer = (value: unknown) => ({
  fetch: () => (value instanceof Error ? Promise.reject(value) : Promise.resolve(value)),
});

const tenant = (id: string, name: string) => ({ id, name, status: 'active', self_managed: false, depth: 1, child_count: 0 });

const connection = (id: string, provider: string, base_url: string, owner: string) => ({
  id,
  owner_tenant_id: owner,
  provider,
  label: id,
  account: 'bot',
  base_url,
  scope: 'organization',
  secret_ref: '',
  created_at_epoch_secs: 0,
});

const published: VendorSnapshot = {
  run_id: 'r0',
  status: 'succeeded',
  source_connection_id: 'gh',
  source_repository: 'frontend/learn',
  git_ref: 'v1.3',
  target_tenant: 'company',
  target_connection_id: 'gitea',
  target_repository: 'glasshouse/learn',
  label: 'Learn',
  company: 'Constructor Labs',
  private: true,
  branch: 'main',
  commit: '0123456789abcdef',
  requested_by: 'me',
  created_at: '2026-12-01T10:00:00Z',
};

let publish: ReturnType<typeof vi.fn>;
let tested: string[];

beforeEach(() => {
  org.value = { id: 'vendor', name: 'FrontX vendor' };
  publish = vi.fn(() => Promise.resolve({ run_id: 'r1', status: 'queued' }));
  tested = [];
  Object.assign(service, {
    me: answer({ subject_id: 'me', subject_tenant_id: ROOT }),
    organizations: () => answer({ items: [tenant('vendor', 'FrontX vendor'), tenant('company', 'Constructor Labs')] }),
    memberships: answer({ items: [] }),
    tenant: () => answer(null),
    snapshots: () => answer({ items: [published], total: 1 }),
    connections: ({ tenantId }: { tenantId: string }) =>
      answer({
        items:
          tenantId === 'vendor'
            ? [connection('gh', 'github', 'https://api.github.com', 'vendor'), connection('chat', 'slack', '', 'vendor')]
            : [connection('gitea', 'gitea', 'https://git.glasshouse.example/', 'company')],
      }),
    connectionTest: ({ connectionId, tenantId }: { connectionId: string; tenantId: string }) => {
      tested.push(`${tenantId}/${connectionId}`);
      return answer({ connection: {}, account: 'bot' });
    },
    repositories: ({ connectionId }: { connectionId: string }) =>
      answer({
        items:
          connectionId === 'gh'
            ? [{ id: '1', name: 'learn', full_path: 'frontend/learn', clone_url: '', default_branch: 'develop' }]
            : [{ id: '2', name: 'core', full_path: 'glasshouse-labs/core', clone_url: '' }],
      }),
    publish: { fetch: publish },
    run: () =>
      answer({
        id: 'r1',
        state: 'succeeded',
        progress: null,
        summary: 'frontend/learn develop → glasshouse-labs/learn main',
        result: { commit: 'feedfacecafe0000', branch: 'main' },
        last_error: null,
      }),
  });
});

const box = (id: string) => document.querySelector(`[data-box="${id}"]`) as HTMLElement;
const submit = () => screen.getByText('publish_submit').closest('button') as HTMLButtonElement;

/** Opens the dialog and picks the vendor's repository; the rest is defaulted. */
async function fillDialog() {
  render(<VendorSnapshotsScreen />);
  fireEvent.click(await screen.findByText('publish'));
  fireEvent.click(await screen.findByText('frontend/learn', { selector: 'code' }));
  await waitFor(() =>
    expect((screen.getByLabelText('target_repository') as HTMLInputElement).value).toBe('glasshouse-labs/learn')
  );
}

describe('Organization › Vendor snapshots, the list', () => {
  it("lists what the organization published on the portal's grid, the repository linked into the company's Git", async () => {
    render(<VendorSnapshotsScreen />);
    const row = (await screen.findByText('frontend/learn@v1.3')).closest('tr') as HTMLElement;
    expect(document.querySelector('[data-list-grid="vendor_snapshots"]')).toBeTruthy();
    await waitFor(() => expect(within(row).getByText('Constructor Labs')).toBeTruthy());
    expect(within(row).getByText(/0123456789ab/).textContent).toContain('(main)');
    expect(within(row).getByText('you')).toBeTruthy();
    expect(within(row).getByText('status_succeeded')).toBeTruthy();
    await waitFor(() =>
      expect(within(row).getByText('glasshouse/learn').closest('a')?.getAttribute('href')).toBe(
        'https://git.glasshouse.example/glasshouse/learn'
      )
    );
  });

  it("shows a failed snapshot's error under its status", async () => {
    service.snapshots = () =>
      answer({ items: [{ ...published, status: 'failed', commit: null, error: 'push refused' }], total: 1 });
    render(<VendorSnapshotsScreen />);
    expect(await screen.findByText('push refused')).toBeTruthy();
    expect(screen.getByText('status_failed')).toBeTruthy();
  });

  it('pages through the server: offset and limit from the grid, the total from the answer', async () => {
    const asked: { offset?: number; limit?: number }[] = [];
    service.snapshots = (p: { offset?: number; limit?: number }) => {
      asked.push(p);
      const offset = p.offset ?? 0;
      const count = Math.max(0, Math.min(p.limit ?? 25, 53 - offset));
      return answer({
        items: Array.from({ length: count }, (_, i) => ({
          ...published,
          run_id: `r${offset + i}`,
          git_ref: `v${offset + i}`,
          created_at: new Date(Date.UTC(2026, 11, 1, 12) - (offset + i) * 60_000).toISOString(),
        })),
        total: 53,
      });
    };
    render(<VendorSnapshotsScreen />);
    expect(await screen.findByText('frontend/learn@v0')).toBeTruthy();
    expect(asked[0]).toMatchObject({ tenantId: 'vendor', offset: 0, limit: 25 });
    expect(document.querySelectorAll('[data-snapshot]')).toHaveLength(25);

    fireEvent.click(screen.getByLabelText(/next page/i));
    expect(await screen.findByText('frontend/learn@v25')).toBeTruthy();
    expect(asked[asked.length - 1]).toMatchObject({ offset: 25, limit: 25 });
  });

  it('says so across the width when nothing was published, and asks for an organization when none is open', async () => {
    service.snapshots = () => answer({ items: [], total: 0 });
    const { unmount } = render(<VendorSnapshotsScreen />);
    expect(await screen.findByText('empty_title')).toBeTruthy();
    expect(document.querySelector('[data-grid-empty="none"]')).toBeTruthy();
    unmount();
    org.value = null;
    render(<VendorSnapshotsScreen />);
    expect(screen.getByText('no_org')).toBeTruthy();
  });
});

describe('Organization › Vendor snapshots, the Publish picture', () => {
  it('fills the boxes, tests each connection when picked, says main for a new repository and publishes', async () => {
    await fillDialog();
    await waitFor(() => expect(box('source').dataset.tone).toBe('ready'));
    await waitFor(() => expect(box('target').dataset.tone).toBe('ready'));
    expect(tested).toEqual(['vendor/gh', 'company/gitea']);
    expect(within(box('source')).getByText('check_ok {"account":"bot"}')).toBeTruthy();
    // glasshouse-labs/learn is not among the connection's repositories: made now, the snapshot is its main.
    await waitFor(() => expect(box('snapshot').querySelector('[data-snapshot-branch]')?.getAttribute('data-snapshot-branch')).toBe('main'));
    expect((screen.getByLabelText('company') as HTMLInputElement).value).toBe('Constructor Labs');
    expect((screen.getByLabelText('label') as HTMLInputElement).value).toBe('Learn');

    expect(submit().disabled).toBe(false);
    fireEvent.click(submit());
    await waitFor(() => expect(publish).toHaveBeenCalledTimes(1));
    expect(publish.mock.calls[0][0]).toEqual({
      source: { connection_id: 'gh', tenant: 'vendor', repository: 'frontend/learn' },
      git_ref: 'develop',
      target: { connection_id: 'gitea', tenant: 'company', repository: 'glasshouse-labs/learn' },
      label: 'Learn',
      company: 'Constructor Labs',
      private: true,
    });

    // The same picture, ended: all done, the commit and the link in the company's box.
    expect(await within(box('target')).findByText(/feedfacecafe/)).toBeTruthy();
    expect(box('source').dataset.tone).toBe('done');
    expect(box('target').dataset.tone).toBe('done');
    const link = within(box('target')).getByText('open_repository') as HTMLAnchorElement;
    expect(link.getAttribute('href')).toBe('https://git.glasshouse.example/glasshouse-labs/learn');
  });

  it('says vendor when the company repository is already there', async () => {
    service.repositories = ({ connectionId }: { connectionId: string }) =>
      answer({
        items:
          connectionId === 'gh'
            ? [{ id: '1', name: 'learn', full_path: 'frontend/learn', clone_url: '', default_branch: 'develop' }]
            : [
                { id: '2', name: 'core', full_path: 'glasshouse-labs/core', clone_url: '' },
                { id: '3', name: 'learn', full_path: 'glasshouse-labs/learn', clone_url: '' },
              ],
      });
    await fillDialog();
    await waitFor(() =>
      expect(box('snapshot').querySelector('[data-snapshot-branch]')?.getAttribute('data-snapshot-branch')).toBe('vendor')
    );
  });

  it("turns the company's box red when its connection cannot be used, with the reason, and keeps Publish closed", async () => {
    service.connectionTest = ({ connectionId }: { connectionId: string }) =>
      answer(connectionId === 'gitea' ? new Error('token revoked') : { connection: {}, account: 'bot' });
    await fillDialog();
    await waitFor(() => expect(box('target').dataset.tone).toBe('failed'));
    expect(within(box('target')).getByText(/check_failed .*token revoked/)).toBeTruthy();
    expect(box('source').dataset.tone).toBe('ready');
    expect(submit().disabled).toBe(true);
    expect(screen.getByText('publish_blocked')).toBeTruthy();
  });

  it("checks the company's repository as it is typed", async () => {
    await fillDialog();
    await waitFor(() => expect(submit().disabled).toBe(false));
    fireEvent.change(screen.getByLabelText('target_repository'), { target: { value: 'no slash' } });
    expect(document.querySelector('[data-field-error="target_repository"]')).toBeTruthy();
    expect(box('target').dataset.tone).toBe('failed');
    expect(submit().disabled).toBe(true);
    fireEvent.change(screen.getByLabelText('target_repository'), { target: { value: 'glasshouse/learn' } });
    expect(document.querySelector('[data-field-error="target_repository"]')).toBeNull();
    expect(submit().disabled).toBe(false);
  });

  it("shows a failed run's error in the box it belongs to", async () => {
    service.run = () =>
      answer({ id: 'r1', state: 'failed', progress: 'publishing', result: null, last_error: 'pushing the snapshot failed: denied' });
    await fillDialog();
    await waitFor(() => expect(submit().disabled).toBe(false));
    fireEvent.click(submit());
    expect(await within(box('target')).findByText('pushing the snapshot failed: denied')).toBeTruthy();
    expect(box('target').dataset.tone).toBe('failed');
    expect(box('source').dataset.tone).toBe('ready');
    expect(screen.getByText('back_to_form')).toBeTruthy();
  });
});
