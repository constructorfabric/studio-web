import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { BuildSetupView, ProjectArchiveState } from './api/types';

type Query<T> = { data?: T; error: unknown; isLoading: boolean; isError: boolean };

const { reads, configure, invalidate, openScreen, bridge, refetch } = vi.hoisted(() => ({
  reads: {
    setup: { data: undefined, error: null, isLoading: false, isError: false } as Query<Partial<BuildSetupView>>,
    settings: { data: undefined, error: null, isLoading: false, isError: false } as Query<ProjectArchiveState>,
  },
  configure: vi.fn(),
  invalidate: vi.fn(),
  openScreen: vi.fn(),
  bridge: { id: 'bridge' },
  refetch: vi.fn(),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useMfeBridge: () => bridge,
  useQueryCache: () => ({ invalidate }),
  apiRegistry: {
    getService: () => ({
      buildSetup: () => 'setup',
      projectArchiveState: () => 'settings',
      saveBuildConfiguration: (projectId: string) => ({ fetch: (body: unknown) => configure(projectId, body) }),
    }),
  },
  useApiQuery: (key: 'setup' | 'settings') => ({ ...reads[key], refetch }),
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  openScreen,
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
}));
vi.mock('./i18n', () => {
  const t = Object.assign(
    (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
    { count: (key: string, n: number) => `${key} ${n}` }
  );
  return { useReleasesTranslations: () => ({ t, loading: false }) };
});
vi.mock('./init', () => ({ mfeApp: {} }));

import { KIT_CONTENT_CHANGED_EVENT } from '@constructor-studio/mfe-shared';
import { SettingsBuild } from './settingsBuild';

beforeEach(() => {
  reads.setup = {
    data: { parts: [], configuration: { parts: [{ id: 'api' }] }, build_on_default: 'environment' },
    error: null,
    isLoading: false,
    isError: false,
  };
  reads.setup.data!.parts = [{ id: 'api' }, { id: 'web' }] as BuildSetupView['parts'];
  reads.settings = { data: { archived: false }, error: null, isLoading: false, isError: false };
  configure.mockReset();
  invalidate.mockReset();
  openScreen.mockReset();
  refetch.mockReset();
});

describe('SettingsBuild', () => {
  it('shows the build place in force and the plan', () => {
    render(<SettingsBuild projectId="p-1" />);
    expect(document.querySelector('[data-settings-build-on]')?.textContent).toBe('settings_build_on_environment');
    expect(document.querySelector('[data-settings-build-parts]')?.textContent).toBe('settings_build_parts_count 2');
  });

  it("chooses the repository's CI with the whole configuration sent back", async () => {
    configure.mockResolvedValue({});
    render(<SettingsBuild projectId="p-1" />);
    fireEvent.change(document.querySelector('[data-settings-build-on-choice]')!, { target: { value: 'ci' } });
    await waitFor(() =>
      expect(configure).toHaveBeenCalledWith('p-1', { parts: [{ id: 'api' }], build_on: { kind: 'ci' } })
    );
    expect(invalidate).toHaveBeenCalled();
  });

  it('offers no change in an archived project, and reads again when the screen says it changed', () => {
    reads.settings = { ...reads.settings, data: { archived: true } };
    render(<SettingsBuild projectId="p-1" />);
    expect((document.querySelector('[data-settings-build-on-choice]') as HTMLSelectElement).disabled).toBe(true);
    expect(refetch).not.toHaveBeenCalled();
    act(() => {
      window.dispatchEvent(new CustomEvent(KIT_CONTENT_CHANGED_EVENT, { detail: { name: 'project.settings.build' } }));
    });
    expect(refetch).toHaveBeenCalledTimes(1);
  });

  it('says when the build configuration could not be read', () => {
    reads.setup = { data: undefined, error: new Error('down'), isLoading: false, isError: true };
    render(<SettingsBuild projectId="p-1" />);
    expect(screen.getByText('settings_build_read_failed')).toBeTruthy();
  });

  it('opens the Build tab', () => {
    render(<SettingsBuild projectId="p-1" />);
    fireEvent.click(screen.getByRole('button', { name: 'settings_build_open' }));
    expect(openScreen).toHaveBeenCalledWith(bridge, '/releases');
  });
});
