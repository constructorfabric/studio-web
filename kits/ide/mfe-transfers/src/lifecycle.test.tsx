import { describe, expect, it, vi } from 'vitest';
import { OrganizationProvider } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'ide-transfers-mfe-app' } }));
vi.mock('./screens/downloads/Downloads', () => ({ Downloads: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { Downloads } from './screens/downloads/Downloads';
import lifecycle from './lifecycle';

describe('ide-transfers-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'ide-transfers-mfe-app');
  });

  it('draws its own screen under the organization in scope', () => {
    expect(lifecycleContent(lifecycle).types).toEqual([OrganizationProvider, Downloads]);
  });
});
