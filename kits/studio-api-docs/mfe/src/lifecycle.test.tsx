import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'api-docs-mfe-app' } }));
vi.mock('./screens/docs/DocsScreen', () => ({ DocsScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { DocsScreen } from './screens/docs/DocsScreen';
import lifecycle from './lifecycle';

describe('api-docs-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'api-docs-mfe-app');
  });

  it('draws its own screen with the bridge', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [DocsScreen], props: { bridge } });
  });
});
