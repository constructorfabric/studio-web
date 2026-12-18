import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import en from './i18n/en.json';
import type { CatalogPage, InstalledKits } from '../../../../api/ProjectSettingsApiService';

// Base UI's switch builds a PointerEvent, which jsdom does not have.
globalThis.PointerEvent ??= MouseEvent as unknown as typeof PointerEvent;

const { reads, install, remove, invalidate } = vi.hoisted(() => ({
  reads: {
    installed: { data: undefined as InstalledKits | undefined, isLoading: false, isError: false },
    catalog: { data: undefined as CatalogPage | undefined, isLoading: false, isError: false },
  },
  install: vi.fn(),
  remove: vi.fn(),
  invalidate: vi.fn(),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useMfeBridge: () => null,
  useQueryCache: () => ({ invalidate }),
  apiRegistry: {
    getService: () => ({
      installedKits: () => 'installed',
      kitCatalog: 'catalog',
      installKit: (slug: string, projectId: string) => ({ fetch: () => install(slug, projectId) }),
      removeKit: (slug: string, projectId: string) => ({ fetch: () => remove(slug, projectId) }),
    }),
  },
  useApiQuery: (key: 'installed' | 'catalog') => ({ ...reads[key], error: null, refetch: vi.fn() }),
}));
vi.mock('../../../../i18n', async () => {
  const { dictionaryText } = await import('@frontx-test-utils/dictionaryText');
  return { useSettingsSectionTranslations: () => ({ t: dictionaryText(en), loading: false }) };
});

import { KitsSettings } from './KitsSettings';

const own = (kit_slug: string, kind: 'base' | 'organization' | 'project') => ({ kit_slug, version: '1.0.0', kind });

beforeEach(() => {
  reads.installed.data = {
    base: [],
    organization: [own('sample-org', 'organization')],
    project: [own('sample-own', 'project')],
    effective: [own('sample-org', 'organization'), own('sample-own', 'project')],
  };
  reads.catalog.data = {
    items: [
      { slug: 'sample-org', name: 'Sample org kit', levels: ['organization', 'project'] },
      { slug: 'sample-own', name: 'Sample own kit', levels: ['project'] },
      { slug: 'sample-more', name: 'Sample more', levels: ['project'] },
    ],
    details: [{ kit: { slug: 'sample-own', name: 'Sample own kit' }, contents: { screens: [{ kind: 'tab', level: 'project', label: 'Board' }] } }],
  };
  install.mockReset();
  remove.mockReset();
  invalidate.mockReset();
});

const switchFor = (name: string) => screen.getByRole('switch', { name });

describe('KitsSettings', () => {
  it('lists the kits that apply, where each comes from and the tabs it adds', () => {
    render(<KitsSettings projectId="p-1" />);
    expect(document.querySelectorAll('[data-settings-kit]')).toHaveLength(3);
    expect(screen.getByText('Adds: Board')).toBeTruthy();
    expect(screen.getByText(en.kits_locked_organization)).toBeTruthy();
    fireEvent.click(switchFor('Turn Sample org kit off for this project'));
    expect(remove).not.toHaveBeenCalled();
  });

  it("turns the project's own kit off and another on", async () => {
    remove.mockResolvedValue(undefined);
    install.mockResolvedValue({});
    render(<KitsSettings projectId="p-1" />);

    fireEvent.click(switchFor('Turn Sample own kit off for this project'));
    await waitFor(() => expect(remove).toHaveBeenCalledWith('sample-own', 'p-1'));
    fireEvent.click(switchFor('Turn Sample more on for this project'));
    await waitFor(() => expect(install).toHaveBeenCalledWith('sample-more', 'p-1'));
    expect(invalidate).toHaveBeenCalledTimes(2);
  });

  it("shows the gear's refusal", async () => {
    install.mockRejectedValue(new Error('only an administrator may'));
    render(<KitsSettings projectId="p-1" />);
    fireEvent.click(switchFor('Turn Sample more on for this project'));
    expect((await screen.findByRole('alert')).textContent).toContain('only an administrator may');
  });
});
