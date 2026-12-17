import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import en from './i18n/en.json';
import type { BuildSetup, OrganizationCi } from '../../../../api/ProjectSettingsApiService';

type Query<T> = { data?: T; error: unknown; isLoading: boolean; isError: boolean };

const { reads, configure, invalidate, openScreen, bridge } = vi.hoisted(() => ({
  reads: {
    ci: { data: undefined, error: null, isLoading: false, isError: false } as Query<OrganizationCi>,
    setup: { data: undefined, error: null, isLoading: false, isError: false } as Query<BuildSetup>,
  },
  configure: vi.fn(),
  invalidate: vi.fn(),
  openScreen: vi.fn(),
  bridge: { id: 'bridge' },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useMfeBridge: () => bridge,
  useQueryCache: () => ({ invalidate }),
  apiRegistry: {
    getService: () => ({
      organizationCi: () => 'ci',
      buildSetup: () => 'setup',
      configureBuild: (projectId: string) => ({ fetch: (body: unknown) => configure(projectId, body) }),
    }),
  },
  useApiQuery: (key: 'ci' | 'setup') => ({ ...reads[key], refetch: vi.fn() }),
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: { id: 'org-1', name: 'Sample org' }, loading: false, failed: false }),
  openScreen,
}));
vi.mock('@constructor-studio/mfe-shared/page', () => ({
  KitAbsentState: ({ absence }: { absence: { kit: string | null } }) => <p>kit absent {absence.kit}</p>,
}));
vi.mock('../../../../i18n', async () => {
  const { dictionaryText } = await import('@frontx-test-utils/dictionaryText');
  return { useSettingsSectionTranslations: () => ({ t: dictionaryText(en), loading: false }) };
});

import { CiSettings } from './CiSettings';

const ci = (over: Partial<OrganizationCi> = {}): OrganizationCi => ({
  ci: 'studio',
  effective_ci: 'studio',
  build_on: 'environment',
  options: [],
  ...over,
});

beforeEach(() => {
  reads.ci = { data: ci(), error: null, isLoading: false, isError: false };
  reads.setup = {
    data: { parts: [{ id: 'api' }, { id: 'web' }], configuration: { parts: [{ id: 'api' }] }, build_on_default: 'environment' },
    error: null,
    isLoading: false,
    isError: false,
  };
  configure.mockReset();
  invalidate.mockReset();
  openScreen.mockReset();
});

describe('CiSettings', () => {
  it("shows the organization's CI read only and the build place in force", () => {
    render(<CiSettings projectId="p-1" />);
    expect(document.querySelector('[data-settings-ci]')?.textContent).toBe(en.ci_studio);
    expect(screen.getByText(en.ci_decided_by_org)).toBeTruthy();
    expect(document.querySelector('[data-settings-build-on]')?.textContent).toBe(en.build_on_environment);
    expect(document.querySelector('[data-settings-build-parts]')?.textContent).toContain('2 parts');
  });

  it('says when the chosen CI is not in force', () => {
    reads.ci = { ...reads.ci, data: ci({ ci: 'gitea-actions', effective_ci: 'studio' }) };
    render(<CiSettings projectId="p-1" />);
    expect(document.querySelector('[data-settings-ci-not-in-force]')?.textContent).toContain('Gitea Actions');
  });

  it("chooses the repository's CI with the whole configuration sent back", async () => {
    configure.mockResolvedValue({});
    render(<CiSettings projectId="p-1" />);
    fireEvent.change(document.querySelector('[data-settings-build-on-choice]')!, { target: { value: 'ci' } });
    await waitFor(() =>
      expect(configure).toHaveBeenCalledWith('p-1', { parts: [{ id: 'api' }], build_on: { kind: 'ci' } })
    );
    expect(invalidate).toHaveBeenCalled();
  });

  it('shows the Delivery kit as absent where the build configuration is its', () => {
    reads.setup = {
      data: undefined,
      error: { response: { status: 404 } },
      isLoading: false,
      isError: true,
    };
    render(<CiSettings projectId="p-1" />);
    expect(screen.getByText('kit absent delivery')).toBeTruthy();
  });

  it('opens the Build tab', () => {
    render(<CiSettings projectId="p-1" />);
    fireEvent.click(screen.getByRole('button', { name: en.build_open }));
    expect(openScreen).toHaveBeenCalledWith(bridge, '/releases');
  });
});
