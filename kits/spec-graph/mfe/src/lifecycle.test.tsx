import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'spec-graph-mfe-app' } }));
vi.mock('./screens/spec-graph/SpecGraphScreen', () => ({ SpecGraphScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { SpecGraphScreen } from './screens/spec-graph/SpecGraphScreen';
import lifecycle from './lifecycle';

describe('spec-graph-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'spec-graph-mfe-app');
  });

  it('draws its own screen with the bridge', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [SpecGraphScreen], props: { bridge } });
  });
});
