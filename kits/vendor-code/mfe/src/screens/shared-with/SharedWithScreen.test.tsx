import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectShare, SharePlan } from '../../api/types';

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
  useOrganization: () => ({ org: { id: 'vendor', name: 'Acme' }, loading: false, failed: false }),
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

const accepted: ProjectShare = {
  id: 's1',
  side: 'vendor',
  vendor_organization_id: 'vendor',
  project_id: 'p1',
  project_name: 'Shop',
  company_organization_id: 'company',
  company_name: 'Northwind',
  state: 'accepted',
  parts: [
    { kind: 'repository', repository: 'acme/web', git_ref: 'main', name: 'web' },
    { kind: 'repository', repository: 'acme/api', git_ref: 'main', name: 'api' },
  ],
  latest_version: 1,
  invited_by: 'me',
  invited_at: '2026-12-01T10:00:00Z',
  linked_project_id: 'cp1',
  linked_version: 1,
  updated_at: '2026-12-01T11:00:00Z',
  whole_project: true,
  private: true,
  newest_version: {
    number: 1,
    state: 'published',
    created_at: '2026-12-01T10:00:00Z',
    finished_at: '2026-12-01T10:05:00Z',
    parts: [
      { kind: 'repository', state: 'copied', source_repository: 'acme/web', target_repository: 'northwind/web', commit: '0123456789abcdef', branch: 'main' },
      { kind: 'repository', state: 'failed', source_repository: 'acme/api', target_repository: 'northwind/api', error: 'TARGET_TAKEN: choose another name' },
    ],
  },
};

const plan = (company: string): SharePlan => ({
  project_id: 'p1',
  company_organization_id: company,
  company_name: company === 'company' ? 'Northwind' : 'Contoso',
  git_space_owner: company === 'company' ? 'northwind' : 'contoso',
  rows: [
    { connection_id: 'gh', full_path: 'acme/web', git_ref: 'develop', name: 'web', target_repository: null },
    { connection_id: 'gh', full_path: 'acme/api', git_ref: 'main', name: 'api', target_repository: null },
  ],
  share_id: company === 'company' ? 's1' : null,
  share_state: company === 'company' ? 'accepted' : null,
  private: true,
  product_name: null,
  offered: ['specifications'],
  selected: [],
});

let shareProject: ReturnType<typeof vi.fn>;
let plans: string[];

beforeEach(() => {
  project.value = 'p1';
  plans = [];
  shareProject = vi.fn(() =>
    Promise.resolve({ share: accepted, version: { number: 2, state: 'publishing', created_at: '', parts: [] } })
  );
  Object.assign(service, {
    me: answer({ subject_id: 'me', subject_tenant_id: ROOT }),
    organizations: () =>
      answer({ items: [tenant('vendor', 'Acme'), tenant('company', 'Northwind'), tenant('other', 'Contoso')] }),
    memberships: answer({ items: [] }),
    tenant: () => answer(null),
    projectConfig: () =>
      answer({
        value: {
          sources: [
            { connection_id: 'gh', full_path: 'acme/web', clone_url: '', branch: 'develop' },
            { connection_id: 'gh', full_path: 'acme/api', clone_url: '' },
          ],
        },
      }),
    shares: () => answer({ items: [accepted], total: 1 }),
    sharePlan: ({ companyId }: { companyId: string }) => {
      plans.push(companyId);
      return answer(plan(companyId));
    },
    shareProject: { fetch: shareProject },
  });
});

const submit = () => document.querySelector('[data-share-submit]') as HTMLButtonElement;

describe('Project › Shared with', () => {
  it('lists each company with its share, its project and every repository of the newest version', async () => {
    render(<SharedWithScreen />);
    const entry = await waitFor(() => {
      const e = document.querySelector('[data-shared-company="company"]') as HTMLElement;
      expect(e).toBeTruthy();
      return e;
    });
    await waitFor(() => expect(within(entry).getByText('Northwind')).toBeTruthy());
    expect(within(entry).getByText('share_state_accepted')).toBeTruthy();
    expect(entry.querySelector('[data-company-project]')?.getAttribute('data-company-project')).toBe('cp1');
    const rows = within(entry).getAllByRole('row').slice(1);
    expect(rows).toHaveLength(2);
    expect(within(rows[0]).getByText('northwind/web')).toBeTruthy();
    expect(within(rows[0]).getByText(/0123456789ab/).textContent).toContain('(main)');
    expect(within(rows[1]).getByText('part_state_failed')).toBeTruthy();
    expect(within(rows[1]).getByText(/TARGET_TAKEN/)).toBeTruthy();
    expect(document.querySelector('[data-product-repositories]')?.textContent).toContain('acme/api');
  });

  it('shares the whole project with a company chosen once, sending only the rows renamed', async () => {
    render(<SharedWithScreen />);
    fireEvent.click(await screen.findByText('share_project'));
    expect(screen.getByText('share_dialog_title')).toBeTruthy();
    const picker = (await screen.findByLabelText('company')) as HTMLSelectElement;
    await waitFor(() => expect([...picker.options].map((o) => o.textContent)).toEqual(['choose', 'Contoso', 'Northwind']));
    fireEvent.change(picker, { target: { value: 'other' } });
    // Every repository of the project, each with the company repository it goes to.
    const table = await waitFor(() => {
      const t = document.querySelector('[data-share-rows]') as HTMLElement;
      expect(t).toBeTruthy();
      return t;
    });
    expect(plans).toEqual(['other']);
    expect(within(table).getAllByRole('row').slice(1)).toHaveLength(2);
    expect(within(table).getAllByText('contoso/')).toHaveLength(2);
    const name = document.querySelector('[data-row-name="acme/api"]') as HTMLInputElement;
    fireEvent.change(name, { target: { value: 'web' } });
    // Two rows to one company repository: refused before it is sent.
    expect(document.querySelectorAll('[data-row-problem="duplicate"]')).toHaveLength(2);
    expect(submit().disabled).toBe(true);
    fireEvent.change(name, { target: { value: 'backend' } });
    expect(submit().disabled).toBe(false);
    // The artifacts the project offers are offered, off until switched on (the model's test switches them).
    expect(document.querySelector('[data-share-artifact="specifications"]')).toBeTruthy();
    fireEvent.click(submit());
    await waitFor(() => expect(shareProject).toHaveBeenCalledTimes(1));
    expect(shareProject.mock.calls[0][0]).toEqual({
      project_id: 'p1',
      company_organization_id: 'other',
      repositories: [{ full_path: 'acme/api', name: 'backend' }],
      artifacts: [],
      private: true,
    });
    expect(await screen.findByText(/shared_version/)).toBeTruthy();
  });

  it('shares again with a company it is shared with, the company fixed and its names kept', async () => {
    render(<SharedWithScreen />);
    fireEvent.click(await screen.findByText('share_again'));
    await waitFor(() => expect(document.querySelector('[data-share-again-note]')).toBeTruthy());
    expect(document.querySelector('[data-share-company-picker]')).toBeNull();
    expect(plans).toEqual(['company']);
    expect((document.querySelector('[data-row-name="acme/web"]') as HTMLInputElement).value).toBe('web');
    expect((document.querySelector('[data-row-ref="acme/web"]') as HTMLInputElement).value).toBe('develop');
    fireEvent.click(submit());
    await waitFor(() => expect(shareProject).toHaveBeenCalledTimes(1));
    expect(shareProject.mock.calls[0][0]).toEqual({
      project_id: 'p1',
      company_organization_id: 'company',
      artifacts: [],
      private: true,
    });
  });

  it('says when the company has no Git space, and the project has no repositories or none is open', async () => {
    service.sharePlan = () => answer({ ...plan('other'), git_space_owner: null });
    const first = render(<SharedWithScreen />);
    fireEvent.click(await screen.findByText('share_project'));
    fireEvent.change(await screen.findByLabelText('company'), { target: { value: 'other' } });
    expect(await screen.findByText(/plan_no_space/)).toBeTruthy();
    expect(submit().disabled).toBe(true);
    first.unmount();

    service.projectConfig = () => answer({ value: {} });
    service.shares = () => answer({ items: [], total: 0 });
    const { unmount } = render(<SharedWithScreen />);
    expect(await screen.findByText('shared_no_repositories')).toBeTruthy();
    expect(screen.getByText('shared_empty')).toBeTruthy();
    expect((screen.getByText('share_project').closest('button') as HTMLButtonElement).disabled).toBe(true);
    unmount();
    project.value = null;
    render(<SharedWithScreen />);
    expect(screen.getByText('shared_no_project')).toBeTruthy();
  });
});
