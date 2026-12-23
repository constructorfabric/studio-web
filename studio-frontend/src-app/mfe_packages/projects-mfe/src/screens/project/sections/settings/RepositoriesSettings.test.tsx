import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { KIT_CONTENT_SHOWN_EVENT, type ProjectSource } from '@constructor-studio/mfe-shared';
import en from './i18n/en.json';
import sourcesEn from '../sources/i18n/en.json';
import projectEn from '../../i18n/en.json';

const { config, openSourcesConnect, openScreen, bridge } = vi.hoisted(() => ({
  config: {
    current: { config: { sources: [] } as { sources: ProjectSource[] } | null, loading: false, unset: false, failed: false },
  },
  openSourcesConnect: vi.fn(),
  openScreen: vi.fn(),
  bridge: { id: 'bridge' },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useMfeBridge: () => bridge,
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useProjectConfig: () => config.current,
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
vi.mock('../../../../actions/sourcesConnectActions', () => ({ openSourcesConnect }));

import { RepositoriesSettings } from './RepositoriesSettings';

const API: ProjectSource = { connection_id: 'c', full_path: 'sample/api', clone_url: 'https://x/sample/api.git', branch: 'main' };
const WEB: ProjectSource = { connection_id: 'c', full_path: 'sample/web', clone_url: 'https://x/sample/web.git' };

const anchor = () =>
  document.querySelector('[data-kit-content-anchor="project.settings.repositories"]') as HTMLElement | null;

/** The host says how many contributions show at the card's anchor. */
const shown = (count: number) =>
  act(() => {
    anchor()?.dispatchEvent(
      new CustomEvent(KIT_CONTENT_SHOWN_EVENT, { detail: { name: 'project.settings.repositories', count } })
    );
  });

beforeEach(() => {
  config.current = { config: { sources: [] }, loading: false, unset: false, failed: false };
  openSourcesConnect.mockClear();
  openScreen.mockClear();
});

describe('RepositoriesSettings', () => {
  it("draws the anchor a kit lists the repositories at, and nothing of its own until the host says none shows", () => {
    config.current.config = { sources: [API, WEB] };
    render(<RepositoriesSettings projectId="p-1" />);

    expect(anchor()).not.toBeNull();
    expect(document.querySelector('[data-settings-repository]')).toBeNull();
  });

  it('lists each repository with its branch where no kit fills the card', () => {
    config.current.config = { sources: [API, WEB] };
    render(<RepositoriesSettings projectId="p-1" />);
    shown(0);

    expect(document.querySelectorAll('[data-settings-repository]')).toHaveLength(2);
    expect(screen.getByText('sample/api')).toBeTruthy();
    expect(screen.getByText('Branch main')).toBeTruthy();
  });

  it('draws nothing of its own where a kit fills the card', () => {
    config.current.config = { sources: [API] };
    render(<RepositoriesSettings projectId="p-1" />);
    shown(1);
    expect(document.querySelector('[data-settings-repository]')).toBeNull();
  });

  it('adds a repository through Connect source and opens the Sources tab', () => {
    render(<RepositoriesSettings projectId="p-1" />);
    shown(0);
    expect(screen.getByText(en.repositories_none)).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: sourcesEn.connect_source }));
    expect(openSourcesConnect).toHaveBeenCalledWith(bridge);
    fireEvent.click(screen.getByRole('button', { name: en.repositories_open_sources }));
    expect(openScreen).toHaveBeenCalledWith(bridge, '/projects/sources');
  });

  it('read only, lists the repositories plainly, with no anchor and no adding', () => {
    config.current.config = { sources: [API] };
    render(<RepositoriesSettings projectId="p-1" readOnly />);
    expect(anchor()).toBeNull();
    expect(document.querySelectorAll('[data-settings-repository]')).toHaveLength(1);
    expect(screen.queryByRole('button', { name: sourcesEn.connect_source })).toBeNull();
  });
});
