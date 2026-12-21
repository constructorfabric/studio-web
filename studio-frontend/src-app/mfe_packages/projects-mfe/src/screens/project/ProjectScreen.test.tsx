import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { PROJECT_SECTIONS, type ProjectSection } from '../../slices/navSlice';
import type { SettingsSectionProps } from './sections/settings/SettingsSection';

/** The header's actions belong to the open section (DoD `...-sources-connect-overlay`). */

const { nav, project, openSourcesConnect, refresh, remove, openPlace, openScreen, context, settingsProps, importing, landing } = vi.hoisted(() => ({
  settingsProps: { current: null as SettingsSectionProps | null },
  nav: { section: 'overview' as string },
  project: { current: { data: { id: 'p-1', name: 'Billing' } as unknown, isLoading: false, isError: false } },
  openSourcesConnect: vi.fn(),
  refresh: vi.fn(),
  remove: vi.fn(),
  openPlace: vi.fn(),
  openScreen: vi.fn(),
  importing: { isFirstImport: false, start: vi.fn() },
  landing: { firstImport: null as string | null },
  context: {
    org: null as { id: string; name: string } | null,
    workspace: null as { id: string; name: string } | null,
  },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => ({
    getTenant: () => ({}),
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
  openScreen,
}));
vi.mock('../../shared/useLandingRoute', () => ({
  useLandingRoute: (moment: string) => (moment === 'first-import' ? landing.firstImport : null),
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

vi.mock('@constructor-studio/mfe-shared/artifacts/read', () => ({
  useArtifactCount: () => ({ total: 0, sources: [], loading: false, failed: false }),
}));
vi.mock('@constructor-studio/mfe-shared/artifacts/sync', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared/artifacts/sync')>()),
  useArtifactImport: () => importing,
  useSyncTranslations: () => ({ isLoaded: true, error: null }),
}));
vi.mock('../../shared/useSourcesSync', () => ({ useSourcesSync: vi.fn() }));
vi.mock('../../shared/useProjectSettings', () => ({
  useProjectSettings: () => ({ settings: null, loading: false, failed: false, retry: vi.fn(), save: vi.fn(), setArchived: vi.fn() }),
}));
vi.mock('../../actions/sourcesConnectActions', () => ({ openSourcesConnect }));
vi.mock('./sections/sources/SourcesSection', () => ({ SourcesSection: () => null }));
vi.mock('./sections/settings/SettingsSection', () => ({
  SettingsSection: (props: SettingsSectionProps) => {
    settingsProps.current = props;
    return null;
  },
}));
vi.mock('./sections/PlaceholderSection', () => ({ PlaceholderSection: () => null }));
vi.mock('./sections/overview/OverviewSection', () => ({ OverviewSection: () => null }));
// Sources' header has Upload documents beside Connect source.
vi.mock('@constructor-studio/project-specs-shared/documents/upload', () => ({ UploadDocumentsButton: () => null }));

import { ProjectScreen } from './ProjectScreen';

const connectSource = () => screen.queryByRole('button', { name: 'connect_source' });

beforeEach(() => {
  openSourcesConnect.mockClear();
  refresh.mockClear();
  remove.mockReset();
  openPlace.mockClear();
  openScreen.mockClear();
  importing.isFirstImport = false;
  importing.start = vi.fn();
  landing.firstImport = null;
  context.org = null;
  context.workspace = null;
  project.current = { data: { id: 'p-1', name: 'Billing' }, isLoading: false, isError: false };
});

// DoD `...-project-artifacts-import-detect`: the frame lands where a kit claims the first import.
describe("a project's first import", () => {
  beforeEach(() => {
    context.org = { id: 'org-1', name: 'Fabric' };
    importing.isFirstImport = true;
  });

  it('starts, and opens the tab whose kit claims it, from Overview', () => {
    nav.section = 'overview';
    landing.firstImport = '/projects/artifacts';
    render(<ProjectScreen projectId="p-1" />);

    expect(importing.start).toHaveBeenCalledTimes(1);
    expect(openScreen).toHaveBeenCalledWith(null, '/projects/artifacts');
  });

  it('starts and stays where no tab claims it, as with its kit off', () => {
    nav.section = 'overview';
    render(<ProjectScreen projectId="p-1" />);

    expect(importing.start).toHaveBeenCalledTimes(1);
    expect(openScreen).not.toHaveBeenCalled();
  });

  it('leaves a section the person chose alone', () => {
    nav.section = 'sources';
    landing.firstImport = '/projects/artifacts';
    render(<ProjectScreen projectId="p-1" />);

    expect(importing.start).toHaveBeenCalledTimes(1);
    expect(openScreen).not.toHaveBeenCalled();
  });
});

describe('the project header', () => {
  it('renders Settings with the project, reading it again after a rename', async () => {
    nav.section = 'settings';
    render(<ProjectScreen projectId="p-1" />);

    expect(settingsProps.current?.projectId).toBe('p-1');
    expect(settingsProps.current?.projectName).toBe('Billing');
    settingsProps.current?.onRenamed();
    expect(refresh).toHaveBeenCalledOnce();
  });

  it('deletes through the organization gear from Settings, then opens its workspace', async () => {
    nav.section = 'settings';
    context.org = { id: 'org-1', name: 'Fabric' };
    context.workspace = { id: 'ws-1', name: 'Payments' };
    remove.mockResolvedValue(undefined);
    render(<ProjectScreen projectId="p-1" />);

    await settingsProps.current?.remove();
    expect(remove).toHaveBeenCalledWith('p-1');
    settingsProps.current?.onDeleted();
    expect(openPlace).toHaveBeenCalledWith(null, { organizationId: 'org-1', workspaceId: 'ws-1' });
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
