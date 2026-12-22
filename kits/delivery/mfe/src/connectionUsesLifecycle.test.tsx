import { describe, expect, it, vi } from 'vitest';

vi.mock('./init', () => ({ mfeApp: { id: 'infrastructure-mfe-app' } }));
vi.mock('./screens/connection-uses/ConnectionUses', () => ({ ConnectionUses: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import lifecycle from './connectionUsesLifecycle';

describe('the connection uses slot entry', () => {
  it('binds the kit app to the lifecycle the shell mounts into the Connections screen’s slot', () => {
    expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'infrastructure-mfe-app' });
  });
});
