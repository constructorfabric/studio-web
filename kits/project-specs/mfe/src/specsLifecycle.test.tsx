import { describe, expect, it, vi } from 'vitest';

vi.mock('./init', () => ({ mfeApp: { id: 'document-types-mfe-app' } }));
vi.mock('./SpecsRoot', () => ({ SpecsRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import lifecycle from './specsLifecycle';

describe('document-types-mfe specs lifecycle', () => {
  it('binds the kit app to the Specs entry the shell mounts', () => {
    expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'document-types-mfe-app' });
  });
});
