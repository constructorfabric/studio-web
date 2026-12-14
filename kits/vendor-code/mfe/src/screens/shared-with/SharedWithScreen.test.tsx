import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { VendorSnapshot } from '../../api/types';

const ROOT = '00000000-0000-0000-0000-000000000001';

const { service, project } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  project: { value: 'p1' as string | null },
}));

vi.mock('../../i18n', () => {
  const t = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
  return { useVendorSnapshotsTranslations: () => ({ t, loading: false }) };
});
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: { id: 'vendor', name: 'Learn vendor' }, loading: false, failed: false }),
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
  useSharedProperty: () => project.value,
}));

import { SharedWithScreen } from './SharedWithScreen';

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

const shared: VendorSnapshot = {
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
  project_id: 'p1',
  branch: 'main',
  commit: '0123456789abcdef',
  requested_by: 'me',
  created_at: '2026-12-01T10:00:00Z',
};

let publish: ReturnType<typeof vi.fn>;
let askedObject: unknown[];

beforeEach(() => {
  project.value = 'p1';
  publish = vi.fn(() => Promise.resolve({ run_id: 'r1', status: 'queued' }));
  askedObject = [];
  Object.assign(service, {
    me: answer({ subject_id: 'me', subject_tenant_id: ROOT }),
    organizations: () => answer({ items: [tenant('vendor', 'Learn vendor'), tenant('company', 'Constructor Labs')] }),
    memberships: answer({ items: [] }),
    tenant: () => answer(null),
    projectConfig: () =>
      answer({
        value: {
          sources: [
            { connection_id: 'gh', full_path: 'frontend/learn', clone_url: '', branch: 'develop' },
            { connection_id: 'gh', full_path: 'backend/learn-api', clone_url: '' },
          ],
        },
      }),
    projectObject: () => ({
      fetch: (body: unknown) => {
        askedObject.push(body);
        return Promise.resolve({ items: [{ id: 'o', entity: 'vendor-code-vendor-product', value: {} }], total: 1, complete: true });
      },
    }),
    snapshots: () =>
      answer({
        items: [
          shared,
          // Another product's, and one from Vendor snapshots of a repository the project does not have.
          { ...shared, run_id: 'rx', project_id: 'p2', target_tenant: 'other' },
          { ...shared, run_id: 'ry', project_id: null, source_repository: 'frontend/elsewhere', target_tenant: 'other' },
        ],
        total: 3,
      }),
    connections: ({ tenantId }: { tenantId: string }) =>
      answer({
        items:
          tenantId === 'vendor'
            ? [connection('gh', 'github', 'https://api.github.com', 'vendor')]
            : [connection('gitea', 'gitea', 'https://git.glasshouse.example/', 'company')],
      }),
    connectionTest: () => answer({ connection: {}, account: 'bot' }),
    repositories: () => answer({ items: [{ id: '2', name: 'core', full_path: 'glasshouse-labs/core', clone_url: '' }] }),
    publish: { fetch: publish },
    run: () => answer({ id: 'r1', state: 'running', progress: 'publishing', result: null, last_error: null }),
  });
});

const box = (id: string) => document.querySelector(`[data-box="${id}"]`) as HTMLElement;
const submit = () => screen.getByText('publish_submit').closest('button') as HTMLButtonElement;

describe('Project › Shared with', () => {
  it("lists the companies the product is shared with, from this project's snapshots only", async () => {
    render(<SharedWithScreen />);
    const table = await screen.findByRole('table');
    const rows = within(table).getAllByRole('row').slice(1);
    expect(rows).toHaveLength(1);
    await waitFor(() => expect(within(rows[0]).getByText('Constructor Labs')).toBeTruthy());
    expect(within(rows[0]).getByText('glasshouse/learn')).toBeTruthy();
    expect(within(rows[0]).getByText('frontend/learn@v1.3')).toBeTruthy();
    expect(within(rows[0]).getByText(/0123456789ab/).textContent).toContain('(main)');
    expect(document.querySelector('[data-product-repositories]')?.textContent).toContain('backend/learn-api');
    // The project's object is asked for its default ref, in the project's scope.
    expect(askedObject[0]).toMatchObject({ type: 'project', project_id: 'p1' });
  });

  it("shares with a company from one of the project's repositories, at its branch, recording the project", async () => {
    render(<SharedWithScreen />);
    fireEvent.click(await screen.findByText('share_with_company'));
    expect(screen.getByText('share_dialog_title')).toBeTruthy();
    // Only the project's repositories are offered.
    const picker = (await screen.findByLabelText('repository')) as HTMLSelectElement;
    expect([...picker.options].map((o) => o.textContent)).toEqual(['choose', 'frontend/learn', 'backend/learn-api']);
    fireEvent.change(picker, { target: { value: 'gh|frontend/learn' } });
    expect((screen.getByLabelText('ref') as HTMLInputElement).value).toBe('develop');
    fireEvent.change(screen.getByLabelText('organization'), { target: { value: 'company' } });
    await waitFor(() => expect(box('target').dataset.tone).toBe('ready'));
    await waitFor(() => expect(submit().disabled).toBe(false));
    fireEvent.click(submit());
    await waitFor(() => expect(publish).toHaveBeenCalledTimes(1));
    expect(publish.mock.calls[0][0]).toMatchObject({
      source: { connection_id: 'gh', tenant: 'vendor', repository: 'frontend/learn' },
      git_ref: 'develop',
      target: { connection_id: 'gitea', tenant: 'company', repository: 'glasshouse-labs/learn' },
      project_id: 'p1',
    });
  });

  it('shares again into a company it is shared with, the default ref over the branch', async () => {
    service.projectObject = () => answer({ items: [{ id: 'o', entity: 'vendor-code-vendor-product', value: { default_ref: 'v1.4' } }], total: 1, complete: true });
    render(<SharedWithScreen />);
    fireEvent.click(await screen.findByText('share_again'));
    await waitFor(() => expect((screen.getByLabelText('ref') as HTMLInputElement).value).toBe('v1.4'));
    expect((screen.getByLabelText('target_repository') as HTMLInputElement).value).toBe('glasshouse/learn');
    await waitFor(() => expect(submit().disabled).toBe(false));
    fireEvent.click(submit());
    await waitFor(() => expect(publish).toHaveBeenCalledTimes(1));
    expect(publish.mock.calls[0][0]).toMatchObject({
      source: { repository: 'frontend/learn' },
      git_ref: 'v1.4',
      target: { tenant: 'company', connection_id: 'gitea', repository: 'glasshouse/learn' },
      project_id: 'p1',
    });
  });

  it('asks for repositories first when the project has none, and for a project when none is open', async () => {
    service.projectConfig = () => answer({ value: {} });
    service.snapshots = () => answer({ items: [], total: 0 });
    const { unmount } = render(<SharedWithScreen />);
    expect(await screen.findByText('shared_no_repositories')).toBeTruthy();
    expect(screen.getByText('shared_empty')).toBeTruthy();
    expect((screen.getByText('share_with_company').closest('button') as HTMLButtonElement).disabled).toBe(true);
    unmount();
    project.value = null;
    render(<SharedWithScreen />);
    expect(screen.getByText('shared_no_project')).toBeTruthy();
  });
});
