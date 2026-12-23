import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { KIT_CONTENT_SHOWN_EVENT, type ProjectSource } from '@constructor-studio/mfe-shared';
import en from './i18n/en.json';
import projectEn from '../../i18n/en.json';

/**
 * Project › Sources in the frame: two anchors a kit fills (what it adds above
 * the list, and the list itself), and the config's sources drawn plainly
 * where no kit fills the list.
 */

const { scope, translations, config, openSourcesConnect, bridge, invalidate } = vi.hoisted(() => ({
  scope: {
    current: {
      org: { id: 'org-1', name: 'Acme' } as { id: string; name: string } | null,
      orgLoading: false,
    },
  },
  translations: { current: { isLoaded: true, error: null as Error | null } },
  config: {
    current: { config: null as { sources: ProjectSource[] } | null, loading: false, unset: false, failed: false },
  },
  openSourcesConnect: vi.fn(),
  bridge: { id: 'bridge' },
  invalidate: vi.fn(),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useMfeBridge: () => bridge,
  useQueryCache: () => ({ invalidate }),
  apiRegistry: { getService: () => ({ getTenantMetadata: () => ({ key: 'config' }) }) },
}));

vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: scope.current.org, loading: scope.current.orgLoading, failed: false }),
  useProjectConfig: () => config.current,
  projectConfigQuery: () => ({ key: 'config' }),
}));

vi.mock('../../../../i18n', async () => {
  const { dictionaryText } = await import('@frontx-test-utils/dictionaryText');
  return {
    useSourcesText: () => dictionaryText(en),
    useProjectText: () => dictionaryText(projectEn),
    useSourcesSectionTranslations: () => translations.current,
  };
});
vi.mock('../../../../actions/sourcesConnectActions', () => ({ openSourcesConnect }));

import { SourcesSection } from './SourcesSection';

const API: ProjectSource = { connection_id: 'c-1', full_path: 'acme/api', clone_url: 'https://github.com/acme/api.git', branch: 'main' };
const WEB: ProjectSource = { connection_id: 'c-1', full_path: 'acme/web', clone_url: 'https://github.com/acme/web.git' };

const anchor = (container: HTMLElement, name: string) =>
  container.querySelector(`[data-kit-content-anchor="${name}"]`) as HTMLElement | null;

/** The host says how many contributions show at the list's anchor. */
const shown = (container: HTMLElement, count: number) =>
  act(() => {
    anchor(container, 'project.sources.list')?.dispatchEvent(
      new CustomEvent(KIT_CONTENT_SHOWN_EVENT, { detail: { name: 'project.sources.list', count } })
    );
  });

beforeEach(() => {
  scope.current = { org: { id: 'org-1', name: 'Acme' }, orgLoading: false };
  translations.current = { isLoaded: true, error: null };
  config.current = { config: { sources: [API, WEB] }, loading: false, unset: false, failed: false };
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe('SourcesSection', () => {
  it('shows a skeleton while its dictionary or the organization loads', () => {
    translations.current = { isLoaded: false, error: null };
    const { container } = render(<SourcesSection projectId="p-1" />);
    expect(container.querySelector('[class*="skeleton"]')).not.toBeNull();
    expect(anchor(container, 'project.sources.list')).toBeNull();
    cleanup();

    translations.current = { isLoaded: true, error: null };
    scope.current.orgLoading = true;
    const again = render(<SourcesSection projectId="p-1" />);
    expect(again.container.querySelector('[class*="skeleton"]')).not.toBeNull();
  });

  it('says so when no organization is open, and draws no anchor', () => {
    scope.current.org = null;
    const { container } = render(<SourcesSection projectId="p-1" />);
    expect(screen.getByText('Sources are read in an organization, and none is open.')).toBeTruthy();
    expect(anchor(container, 'project.sources.list')).toBeNull();
  });

  it("draws the two anchors kits fill, above the list and the list, and no kit's part itself", () => {
    const { container } = render(<SourcesSection projectId="p-1" />);
    expect(anchor(container, 'project.sources.content')).not.toBeNull();
    expect(anchor(container, 'project.sources.list')).not.toBeNull();
    // Nothing is drawn while the host has not said how many contributions show.
    expect(container.querySelector('[data-sources-plain]')).toBeNull();
    expect(screen.queryByRole('button', { name: /upload/i })).toBeNull();
  });

  it('lists the config’s sources plainly, path and branch, where no kit fills the list', () => {
    const { container } = render(<SourcesSection projectId="p-1" />);
    shown(container, 0);
    const listed = [...container.querySelectorAll('[data-source]')].map((row) => row.textContent);
    expect(listed).toEqual(['acme/apimain', 'acme/web']);
  });

  it('draws nothing of its own where a kit fills the list', () => {
    const { container } = render(<SourcesSection projectId="p-1" />);
    shown(container, 1);
    expect(container.querySelector('[data-sources-plain]')).toBeNull();
  });

  it('with no sources and no kit, offers Connect source', () => {
    config.current = { config: { sources: [] }, loading: false, unset: false, failed: false };
    const { container } = render(<SourcesSection projectId="p-1" />);
    shown(container, 0);
    expect(screen.getByText('No sources connected')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Connect source' }));
    expect(openSourcesConnect).toHaveBeenCalledWith(bridge);
  });

  it('says the config could not be read, and Try again reads it again', () => {
    config.current = { config: null, loading: false, unset: false, failed: true };
    const { container } = render(<SourcesSection projectId="p-1" />);
    shown(container, 0);
    expect(screen.getByRole('alert').textContent).toBe("The project's sources could not be read.");
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(invalidate).toHaveBeenCalledTimes(1);
  });
});
