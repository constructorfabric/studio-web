import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'admin-mfe-app' } }));
vi.mock('./AdminRoot', () => ({ AdminRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { AdminRoot } from './AdminRoot';
import lifecycle from './lifecycle';

describe('admin-mfe lifecycle', () => {
  it('binds the admin app to the lifecycle the shell mounts, and draws the admin root with the bridge', () => {
    expectLifecycleApp(lifecycle, 'admin-mfe-app');
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [AdminRoot], props: { bridge } });
  });
});
