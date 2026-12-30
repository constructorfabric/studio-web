import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'dependency-map-mfe-app' } }));
vi.mock('./screens/dependency-map/DependencyMapScreen', () => ({ DependencyMapScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { DependencyMapScreen } from './screens/dependency-map/DependencyMapScreen';
import lifecycle from './lifecycle';

describe('dependency-map-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'dependency-map-mfe-app');
  });

  it('draws its own screen', () => {
    expect(lifecycleContent(lifecycle).types).toEqual([DependencyMapScreen]);
  });
});
