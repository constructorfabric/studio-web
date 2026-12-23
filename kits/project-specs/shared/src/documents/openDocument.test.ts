import { describe, expect, it } from 'vitest';
import { createMfeBridgeFixture } from '@constructor-studio/shell-sdk/testing';
import { STUDIO_ACTION_ARTIFACT_OPEN } from '@constructor-studio/mfe-shared';
import { requestOpenDocument } from './openDocument';

describe('requestOpenDocument', () => {
  it('opens a Studio document by its id, its title where a file has its path', () => {
    const { bridge, executeActionsChain } = createMfeBridgeFixture({ domainId: 'screen', instanceId: 'inst' });
    requestOpenDocument(bridge, 'proj-1', { id: 'doc-3', title: 'Payments PRD' });

    const actions = executeActionsChain.mock.calls.map(([chain]) => chain.action);
    expect(actions.map((action) => action.type)).toEqual([STUDIO_ACTION_ARTIFACT_OPEN]);
    expect(actions.map((action) => action.payload)).toEqual([
      { projectId: 'proj-1', artifactId: 'doc-3', repository: '', path: 'Payments PRD', kind: 'document' },
    ]);
  });
});
