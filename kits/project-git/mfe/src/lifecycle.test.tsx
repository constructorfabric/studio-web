import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'activity-mfe-app' } }));
vi.mock('./artifactsInit', () => ({ mfeApp: { id: 'activity-mfe-artifacts-app' } }));
vi.mock('./ActivityRoot', () => ({ ActivityRoot: () => null }));
vi.mock('./ArtifactsRoot', () => ({ ArtifactsRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { ActivityRoot } from './ActivityRoot';
import { ArtifactsRoot } from './ArtifactsRoot';
import activity from './lifecycle';
import artifacts from './artifactsLifecycle';

describe('activity-mfe lifecycles', () => {
  it('bind the kit app to the Activity entry and the Artifacts entry’s own app to its entry', () => {
    expectLifecycleApp(activity, 'activity-mfe-app');
    expectLifecycleApp(artifacts, 'activity-mfe-artifacts-app');
    expect(activity).not.toBe(artifacts);
  });

  it('draw their own screen', () => {
    expect(lifecycleContent(activity).types).toEqual([ActivityRoot]);
    expect(lifecycleContent(artifacts).types).toEqual([ArtifactsRoot]);
  });
});
