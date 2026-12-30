import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'search-mfe-app' } }));
vi.mock('./screens/search/SearchScreen', () => ({ SearchScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { SearchScreen } from './screens/search/SearchScreen';
import lifecycle from './lifecycle';

describe('search-mfe lifecycle', () => {
  it('binds the Search app to the lifecycle the shell mounts, and draws the Search screen with the bridge', () => {
    expectLifecycleApp(lifecycle, 'search-mfe-app');
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [SearchScreen], props: { bridge } });
  });
});
