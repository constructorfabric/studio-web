import { describe, expect, it } from 'vitest';
import { createMfeBridgeFixture } from '../../../../__test-utils__/createMfeBridgeFixture';
import { buildSpecRows } from '../model/specRows';
import { specRowDto } from '../model/specRows.fixture';
import { requestOpenSpec } from './specActions';

describe('requestOpenSpec', () => {
  const ALL_SOURCES = { files_known: true, reviews_known: true, repos_known: true, counts: [] };
  const specRow = (overrides: Parameters<typeof specRowDto>[0]) =>
    buildSpecRows([specRowDto(overrides)], ALL_SOURCES, [])[0];
  const opened = (row: ReturnType<typeof specRow>) => {
    const { bridge, executeActionsChain } = createMfeBridgeFixture({ domainId: 'screen', instanceId: 'inst' });
    requestOpenSpec(bridge, 'proj-1', row);
    return executeActionsChain.mock.calls.map(([chain]) => chain.action.payload);
  };

  it('opens a repository file by its node, repository and path', () => {
    const row = specRow({ node_id: 'node-7', repo_full_path: 'acme/web', path: 'docs/prd.md' });
    expect(opened(row)).toEqual([
      { projectId: 'proj-1', artifactId: 'node-7', repository: 'acme/web', path: 'docs/prd.md', kind: 'file' },
    ]);
  });

  it('opens a Studio document by its id, its title where a file has its path', () => {
    const row = specRow({ id: 'doc-3', origin: 'authored', name: 'Payments PRD', node_id: null, repo_full_path: '' });
    expect(opened(row)).toEqual([
      { projectId: 'proj-1', artifactId: 'doc-3', repository: '', path: 'Payments PRD', kind: 'document' },
    ]);
  });

  it('asks for nothing when a file has no repository to open it from', () => {
    expect(opened(specRow({ repo_full_path: '' }))).toEqual([]);
  });
});
