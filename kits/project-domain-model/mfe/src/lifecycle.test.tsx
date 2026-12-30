import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'domain-model-mfe-app' } }));
vi.mock('./DomainModelRoot', () => ({ DomainModelRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { DomainModelRoot } from './DomainModelRoot';
import lifecycle from './lifecycle';

describe('domain-model-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'domain-model-mfe-app');
  });

  it('draws its own screen with the bridge', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [DomainModelRoot], props: { bridge } });
  });
});
