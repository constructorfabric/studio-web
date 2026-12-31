import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'tests-mfe-app' } }));
vi.mock('./screens/tests/TestsScreen', () => ({ TestsScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { TestsScreen } from './screens/tests/TestsScreen';
import lifecycle from './lifecycle';

describe('tests-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'tests-mfe-app');
  });

  it('draws its own screen with the bridge', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [TestsScreen], props: { bridge } });
  });
});
