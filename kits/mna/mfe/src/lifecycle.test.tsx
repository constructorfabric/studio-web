import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'mna-mfe-app' } }));
vi.mock('./screens/deal/DealScreen', () => ({ DealScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { DealScreen } from './screens/deal/DealScreen';
import lifecycle from './lifecycle';

describe('mna-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'mna-mfe-app');
  });

  it('draws its own screen', () => {
    expect(lifecycleContent(lifecycle).types).toEqual([DealScreen]);
  });
});
