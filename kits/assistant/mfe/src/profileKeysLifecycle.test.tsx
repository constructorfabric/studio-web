import { describe, expect, it, vi } from 'vitest';

vi.mock('./init', () => ({ mfeApp: { id: 'assistant-mfe-app' } }));
vi.mock('./screens/profile-keys/ProfileKeys', () => ({ ProfileKeys: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import lifecycle from './profileKeysLifecycle';

describe('the profile keys slot entry', () => {
  it('binds the kit app to the lifecycle the shell mounts into the profile’s slot', () => {
    expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'assistant-mfe-app' });
  });
});
