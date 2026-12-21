import { describe, expect, it } from 'vitest';
import { createMfeBridgeFixture } from '@constructor-studio/shell-sdk/testing';
import { STUDIO_ACTION_ARTIFACT_OPEN } from '@constructor-studio/mfe-shared';
import { requestOpenArtifact, requestOpenDocument, type OpenableArtifact } from './openArtifact';

const FILE: OpenableArtifact = {
  id: 'node-1',
  kind: 'file',
  repository: 'group/repo',
  path: 'docs/README.md',
};

const opened = (open: (bridge: ReturnType<typeof createMfeBridgeFixture>['bridge']) => void) => {
  const { bridge, executeActionsChain } = createMfeBridgeFixture({ domainId: 'screen', instanceId: 'inst' });
  open(bridge);
  return executeActionsChain.mock.calls.map(([chain]) => chain.action);
};

describe('requestOpenArtifact', () => {
  it('tells the shell which artifact was asked for, and nothing else', () => {
    const actions = opened((bridge) => requestOpenArtifact(bridge, 'proj-1', { ...FILE, url: 'https://forge.example' } as OpenableArtifact));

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
    expect(opened((bridge) => requestOpenArtifact(bridge, 'proj-1', { ...FILE, kind: null }))).toEqual([]);
  });

  it('publishes nothing without a bridge', () => {
    expect(() => requestOpenArtifact(null, 'proj-1', FILE)).not.toThrow();
  });
});

describe('requestOpenDocument', () => {
  it('opens a Studio document by its id, its title where a file has its path', () => {
    const actions = opened((bridge) => requestOpenDocument(bridge, 'proj-1', { id: 'doc-3', title: 'Payments PRD' }));
    expect(actions.map((action) => action.payload)).toEqual([
      { projectId: 'proj-1', artifactId: 'doc-3', repository: '', path: 'Payments PRD', kind: 'document' },
    ]);
  });
});
