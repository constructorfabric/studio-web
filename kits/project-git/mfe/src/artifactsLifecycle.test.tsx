import { describe, expect, it, vi } from 'vitest';

vi.mock('./artifactsInit', () => ({ mfeApp: { id: 'activity-mfe-artifacts-app' } }));
vi.mock('./ArtifactsRoot', () => ({ ArtifactsRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import lifecycle from './artifactsLifecycle';

describe('activity-mfe artifacts lifecycle', () => {
  it("binds the Artifacts entry's own app to the lifecycle the shell mounts", () => {
    expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'activity-mfe-artifacts-app' });
  });
});
