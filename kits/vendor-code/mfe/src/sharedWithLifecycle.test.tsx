import { describe, expect, it, vi } from 'vitest';

vi.mock('./init', () => ({ mfeApp: { id: 'vendor-code-mfe-app' } }));
vi.mock('./screens/shared-with/SharedWithScreen', () => ({ SharedWithScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import lifecycle from './sharedWithLifecycle';

describe('vendor-code-mfe Shared with lifecycle', () => {
  it('binds the same kit app to the second entry the shell mounts', () => {
    expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'vendor-code-mfe-app' });
  });
});
