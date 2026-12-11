import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { PROJECT_SECTIONS, type ProjectSection } from '../../slices/navSlice';

/** The header's actions belong to the open section (DoD `...-sources-connect-overlay`). */

const { nav, project, openSourcesConnect, rename, refresh, remove, openPlace, context } = vi.hoisted(() => ({
  nav: { section: 'overview' as string },
  project: { current: { data: { id: 'p-1', name: 'Billing' } as unknown, isLoading: false, isError: false } },
  openSourcesConnect: vi.fn(),
  rename: vi.fn(),
  refresh: vi.fn(),
  remove: vi.fn(),
  openPlace: vi.fn(),
  context: {
    org: null as { id: string; name: string } | null,
    workspace: null as { id: string; name: string } | null,
  },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => ({
    getTenant: () => ({}),
    renameTenant: (id: string) => ({ fetch: (body: unknown) => rename(id, body) }),
    deleteProject: (id: string) => ({ fetch: () => remove(id) }),
  }) },
  useApiQuery: () => ({ ...project.current, refetch: refresh }),
  useAppSelector: () => nav.section,
  useAppDispatch: () => vi.fn(),
  useMfeBridge: () => null,
}));

vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: context.org, loading: false, failed: false }),
  useWorkspace: () => ({ workspace: context.workspace, loading: false, failed: false }),
  openPlace,
}));

vi.mock('../../i18n', () => {
  const text = () => (key: string, params?: Record<string, unknown>) =>
    params ? `${key} ${JSON.stringify(params)}` : key;
  const loaded = () => ({ isLoaded: true, error: null });
  return {
    useProjectText: text,
    useSourcesText: text,
    useProjectScreenTranslations: loaded,
    useSourcesSectionTranslations: loaded,
  };
});

vi.mock('../../shared/useArtifacts', () => ({
  useArtifactCount: () => ({ total: 0, sources: [], loading: false, failed: false }),
}));
vi.mock('../../shared/useArtifactImport', () => ({
  useArtifactImport: () => ({ isFirstImport: false, start: vi.fn() }),
}));
vi.mock('../../shared/useSourcesSync', () => ({ useSourcesSync: vi.fn() }));
vi.mock('../../actions/sourcesConnectActions', () => ({ openSourcesConnect }));
vi.mock('./sections/ArtifactsSection', () => ({ ArtifactsSection: () => null }));
vi.mock('./sections/specs/SpecsSection', () => ({ SpecsSection: () => null }));
vi.mock('./sections/specs/SpecsActions', () => ({
  SpecsActions: ({ projectId, projectName }: { projectId: string; projectName: string }) => (
    <button type="button">{`check ${projectId} ${projectName}`}</button>
  ),
}));
vi.mock('./sections/sources/SourcesSection', () => ({ SourcesSection: () => null }));
vi.mock('./sections/PlaceholderSection', () => ({ PlaceholderSection: () => null }));
vi.mock('./sections/overview/OverviewSection', () => ({ OverviewSection: () => null }));
vi.mock('./upload/UploadDocumentsButton', () => ({
  UploadDocumentsButton: ({ projectId }: { projectId: string }) => (
    <button type="button">{`upload ${projectId}`}</button>
  ),
}));

import { ProjectScreen } from './ProjectScreen';

const connectSource = () => screen.queryByRole('button', { name: 'connect_source' });

beforeEach(() => {
  openSourcesConnect.mockClear();
  rename.mockReset();
  refresh.mockClear();
  remove.mockReset();
  openPlace.mockClear();
  context.org = null;
  context.workspace = null;
  project.current = { data: { id: 'p-1', name: 'Billing' }, isLoading: false, isError: false };
});

describe('the project header', () => {
  it('renames the project through account management from Settings', async () => {
    nav.section = 'settings';
    render(<ProjectScreen projectId="p-1" />);

    fireEvent.change(screen.getByLabelText('field_name'), { target: { value: ' Billing Operations ' } });
    fireEvent.click(screen.getByRole('button', { name: 'settings_save' }));

    await screen.findByText('settings_saved');
    expect(rename).toHaveBeenCalledWith('p-1', { name: 'Billing Operations' });
    expect(refresh).toHaveBeenCalledOnce();
  });

  it('deletes the project from Settings only once its name is typed back, then opens its workspace', async () => {
    nav.section = 'settings';
    context.org = { id: 'org-1', name: 'Fabric' };
    context.workspace = { id: 'ws-1', name: 'Payments' };
    remove.mockResolvedValue(undefined);
    render(<ProjectScreen projectId="p-1" />);

    fireEvent.click(screen.getByRole('button', { name: 'delete_project' }));
    // What stays is said: the repositories and the cluster namespaces.
    expect(screen.getByText('delete_project_repositories')).toBeTruthy();
    expect(screen.getByText('delete_project_namespaces')).toBeTruthy();

    const go = () => document.querySelector('[data-delete-tenant-go]') as HTMLButtonElement;
    const typed = () => document.querySelector('[data-delete-tenant-name]') as HTMLInputElement;
    expect(go().disabled).toBe(true);
    fireEvent.change(typed(), { target: { value: 'Billin' } });
    expect(go().disabled).toBe(true);
    fireEvent.change(typed(), { target: { value: ' Billing ' } });
    expect(go().disabled).toBe(false);
    fireEvent.click(go());

    await screen.findByText(/delete_project_done/);
    expect(remove).toHaveBeenCalledWith('p-1');
    expect(openPlace).toHaveBeenCalledWith(null, { organizationId: 'org-1', workspaceId: 'ws-1' });
  });

  it("shows the gear's refusal and keeps the project", async () => {
    nav.section = 'settings';
    context.org = { id: 'org-1', name: 'Fabric' };
    remove.mockRejectedValue(new Error('only an administrator may'));
    render(<ProjectScreen projectId="p-1" />);

    fireEvent.click(screen.getByRole('button', { name: 'delete_project' }));
    fireEvent.change(document.querySelector('[data-delete-tenant-name]')!, { target: { value: 'Billing' } });
    fireEvent.click(document.querySelector('[data-delete-tenant-go]')!);

    expect((await screen.findByRole('alert')).textContent).toContain('only an administrator may');
    expect(openPlace).not.toHaveBeenCalled();
    expect(document.querySelector('[data-project-deleted]')).toBeNull();
  });

  it('offers Connect source in Sources, which opens the dialog', () => {
    nav.section = 'sources';
    render(<ProjectScreen projectId="p-1" />);

    fireEvent.click(connectSource()!);
    expect(openSourcesConnect).toHaveBeenCalledTimes(1);
  });

  it.each(PROJECT_SECTIONS.filter((section): section is ProjectSection => section !== 'sources'))(
    'offers no Connect source in %s',
    (section) => {
      nav.section = section;
      render(<ProjectScreen projectId="p-1" />);

      expect(connectSource()).toBeNull();
    }
  );

  it('offers Upload documents in Artifacts, for the open project', () => {
    nav.section = 'artifacts';
    render(<ProjectScreen projectId="p-1" />);

    expect(screen.getByRole('button', { name: 'upload p-1' })).toBeTruthy();
  });

  it('offers Check in Specs, for the open project', () => {
    nav.section = 'specs';
    render(<ProjectScreen projectId="p-1" />);

    expect(screen.getByRole('button', { name: 'check p-1 Billing' })).toBeTruthy();
    expect(connectSource()).toBeNull();
  });

  it('offers nothing while the project loads or when it cannot be read', () => {
    nav.section = 'sources';
    project.current = { data: undefined, isLoading: true, isError: false };
    const { unmount } = render(<ProjectScreen projectId="p-1" />);
    expect(connectSource()).toBeNull();
    unmount();

    project.current = { data: undefined, isLoading: false, isError: true };
    render(<ProjectScreen projectId="p-1" />);
    expect(connectSource()).toBeNull();
  });
});
