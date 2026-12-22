import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import en from './i18n/en.json';
import sourcesEn from '../sources/i18n/en.json';
import projectEn from '../../i18n/en.json';
import { sourceRow } from '../../../../model/sourceRows.fixture';
import type { SourceRow } from '../../../../model/sourceRows';
import type { SourcesLoad } from '../../../../shared/useSourcesLoad';

const { sources, openSourcesConnect, openScreen, bridge } = vi.hoisted(() => ({
  sources: { current: { ready: true, failed: false, rows: [] as SourceRow[] } },
  openSourcesConnect: vi.fn(),
  openScreen: vi.fn(),
  bridge: { id: 'bridge' },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useMfeBridge: () => bridge,
  useFormatters: () => ({ formatRelative: () => 'recently' }),
  useTranslation: () => ({ t: (key: string) => key, language: 'en' }),
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: { id: 'org-1', name: 'Sample org' }, loading: false, failed: false }),
  useWorkspace: () => ({ workspace: { id: 'ws-1', name: 'Sample workspace' }, loading: false }),
  openScreen,
}));
vi.mock('../../../../i18n', async () => {
  const { dictionaryText } = await import('@frontx-test-utils/dictionaryText');
  return {
    useSettingsSectionTranslations: () => ({ t: dictionaryText(en), loading: false }),
    useSourcesText: () => dictionaryText(sourcesEn),
    useProjectText: () => dictionaryText(projectEn),
    useSourcesSectionTranslations: () => ({ isLoaded: true, error: null }),
  };
});
vi.mock('../../../../shared/useSourcesLoad', () => ({
  useSourcesLoad: (): SourcesLoad => ({
    ...sources.current,
    syncAbsent: false,
    footer: { sources: 0, specs: 0, openPullRequests: 0 },
    windowDays: 7,
    retry: vi.fn(),
    load: async () => ({ results: [], total: 0 }),
    rowsBridge: <></>,
  }),
}));
vi.mock('../../../../shared/useSourceRowActions', () => ({
  useSourceRowActions: () => ({
    connectionsRead: true,
    providerName: (provider: string) => provider,
    syncNow: vi.fn(),
    cancelSync: vi.fn(),
    openSpecs: vi.fn(),
    openUploads: vi.fn(),
    changeShareMode: vi.fn(),
    changeBranch: vi.fn(),
    detach: vi.fn(),
    detaching: new Set<string>(),
    openSyncRun: vi.fn(),
  }),
}));
vi.mock('../../../../actions/sourcesConnectActions', () => ({ openSourcesConnect }));

import { RepositoriesSettings } from './RepositoriesSettings';

beforeEach(() => {
  sources.current = { ready: true, failed: false, rows: [] };
  openSourcesConnect.mockClear();
  openScreen.mockClear();
});

describe('RepositoriesSettings', () => {
  it('lists each repository with its branch, its last sync and its row menu', () => {
    sources.current.rows = [
      sourceRow({ id: 'c:sample/api', fullPath: 'sample/api', branch: 'main' }),
      sourceRow({ id: 'c:sample/web', fullPath: 'sample/web', branch: null, lastSync: { kind: 'not_synced' } }),
    ];
    render(<RepositoriesSettings projectId="p-1" />);

    expect(document.querySelectorAll('[data-settings-repository]')).toHaveLength(2);
    expect(screen.getByText('sample/api')).toBeTruthy();
    expect(screen.getByText('Branch main')).toBeTruthy();
    expect(screen.getByText(sourcesEn.last_sync_not_synced)).toBeTruthy();
    expect(screen.getAllByRole('button', { name: /Actions for/ })).toHaveLength(2);
  });

  it('adds a repository through Connect source and opens the Sources tab', () => {
    render(<RepositoriesSettings projectId="p-1" />);
    expect(screen.getByText(en.repositories_none)).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: sourcesEn.connect_source }));
    expect(openSourcesConnect).toHaveBeenCalledWith(bridge);
    fireEvent.click(screen.getByRole('button', { name: en.repositories_open_sources }));
    expect(openScreen).toHaveBeenCalledWith(bridge, '/projects/sources');
  });

  it('offers neither adding nor the row menu when read only', () => {
    sources.current.rows = [sourceRow({ id: 'c:sample/api', fullPath: 'sample/api' })];
    render(<RepositoriesSettings projectId="p-1" readOnly />);
    expect(screen.queryByRole('button', { name: sourcesEn.connect_source })).toBeNull();
    expect(screen.queryByRole('button', { name: /Actions for/ })).toBeNull();
  });
});
