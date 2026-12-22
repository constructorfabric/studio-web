import { describe, expect, it, vi } from 'vitest';

vi.mock('./init', () => ({ mfeApp: { id: 'project-templates-mfe-app' } }));
vi.mock('./TimelineRoot', () => ({ TimelineRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import lifecycle from './timelineLifecycle';

describe('project-templates-mfe timeline lifecycle', () => {
  it('binds the kit app to the Timeline entry the shell mounts', () => {
    expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'project-templates-mfe-app' });
  });
});
