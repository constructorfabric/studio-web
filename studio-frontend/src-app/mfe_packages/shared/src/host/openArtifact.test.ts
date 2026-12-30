// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import type { ChildMfeBridge } from '@gears-frontx/react';
import { STUDIO_ACTION_ARTIFACT_OPEN } from './hostActions';
import { requestOpenArtifact, type OpenableArtifact } from './openArtifact';

const FILE: OpenableArtifact = {
  id: 'node-1',
  kind: 'file',
  repository: 'group/repo',
  path: 'docs/README.md',
};

const opened = (row: OpenableArtifact) => {
  const executeActionsChain = vi.fn();
  requestOpenArtifact({ executeActionsChain } as unknown as ChildMfeBridge, 'proj-1', row);
  return executeActionsChain.mock.calls.map(([chain]) => chain.action);
};

describe('requestOpenArtifact', () => {
  it('tells the shell which artifact was asked for, and nothing else', () => {
    const actions = opened({ ...FILE, url: 'https://forge.example' } as OpenableArtifact);

    expect(actions).toHaveLength(1);
    expect(actions[0].type).toBe(STUDIO_ACTION_ARTIFACT_OPEN);
    // Exactly the five fields the schema names: no row-only data like the
    // forge url, which the shell does not need and the address must not carry.
    expect(actions[0].payload).toEqual({
      projectId: 'proj-1',
      artifactId: 'node-1',
      repository: 'group/repo',
      path: 'docs/README.md',
      kind: 'file',
    });
  });

  it('asks for nothing without a kind', () => {
    expect(opened({ ...FILE, kind: null })).toEqual([]);
  });

  it('publishes nothing without a bridge', () => {
    expect(() => requestOpenArtifact(null, 'proj-1', FILE)).not.toThrow();
  });
});
