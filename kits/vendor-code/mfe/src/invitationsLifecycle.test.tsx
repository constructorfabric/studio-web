import { describe, expect, it, vi } from 'vitest';

vi.mock('./init', () => ({ mfeApp: { id: 'vendor-code-mfe-app' } }));
vi.mock('./screens/share-invitations/ShareInvitations', () => ({ ShareInvitations: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import lifecycle from './invitationsLifecycle';

describe('vendor-code-mfe Invitations from vendors lifecycle', () => {
  it('binds the same kit app to the entry the shell mounts above the project list', () => {
    expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'vendor-code-mfe-app' });
  });
});
