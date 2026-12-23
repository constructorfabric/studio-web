import { describe, expect, it, vi } from 'vitest';

vi.mock('./init', () => ({ mfeApp: { id: 'components-mfe-app' } }));
vi.mock('./screens/object-types/ObjectTypes', () => ({ ObjectTypes: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import lifecycle from './objectTypesLifecycle';

describe('the Objects slot entry', () => {
  it('binds the kit app to the lifecycle the shell mounts into the Objects screen’s slot', () => {
    expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'components-mfe-app' });
  });
});
