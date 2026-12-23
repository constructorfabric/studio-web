import { renderHook } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

const { routes, openScreen, handOffSource, cache, bridge } = vi.hoisted(() => ({
  routes: { source: '/projects/specs' as string | null, uploads: null as string | null },
  openScreen: vi.fn(),
  handOffSource: vi.fn(),
  cache: { id: 'cache' },
  bridge: { id: 'bridge' },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => ({ specsPerSource: () => 'specs-read' }) },
  useApiQuery: () => ({
    data: { items: [{ repo: 'n-1', repo_full_path: 'acme/api', specs: 3 }], files_known: true, total: 1 },
    isLoading: false,
    isError: false,
    refetch: vi.fn(),
  }),
  useMfeBridge: () => bridge,
  useQueryCache: () => cache,
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  handOffSource,
  openScreen,
  useLandingRoute: (moment: 'source' | 'uploads') => routes[moment],
  useProjectConfig: () => ({
    config: { sources: [{ connection_id: 'c-1', full_path: 'acme/api', clone_url: 'https://x/acme/api.git' }] },
    loading: false,
    unset: false,
    failed: false,
  }),
  useStudioEventRefresh: vi.fn(),
}));
vi.mock('@constructor-studio/project-specs-shared/documents', () => ({ DocumentsApiService: class {} }));
vi.mock('@constructor-studio/project-specs-shared/documents/read', () => ({
  useProjectDocuments: () => ({ documents: [], own: [], loading: false, failed: false }),
}));
vi.mock('../i18n', () => ({
  useSourceFactsTranslations: () => ({ isLoaded: true, error: null }),
  useSourceFactsText: () => Object.assign((key: string) => key, { count: (key: string, n: number) => `${key}:${n}` }),
}));

import { sourceFactsOf } from '@constructor-studio/mfe-shared';
import { usePublishSpecsFacts } from './usePublishSpecsFacts';

describe("the Specs kit's column, published for the sources' list", () => {
  it('is there while mounted, hands a source to the tab that claims it, and goes after', () => {
    const { unmount } = renderHook(() => usePublishSpecsFacts('p-1', 'w-1'));
    const [column] = sourceFactsOf('p-1');
    expect(column.cells['acme/api']).toMatchObject({ value: 3 });
    expect(column.rows).toEqual([]);

    column.open?.source('acme/api');
    expect(handOffSource).toHaveBeenCalledWith(cache, 'p-1', 'acme/api');
    expect(openScreen).toHaveBeenCalledWith(bridge, '/projects/specs');

    unmount();
    expect(sourceFactsOf('p-1')).toEqual([]);
  });

  it('opens nothing where no tab claims the source', () => {
    routes.source = null;
    const { unmount } = renderHook(() => usePublishSpecsFacts('p-2', 'w-1'));
    expect(sourceFactsOf('p-2')[0].open).toBeNull();
    unmount();
  });
});
