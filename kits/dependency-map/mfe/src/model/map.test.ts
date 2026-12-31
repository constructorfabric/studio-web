// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { DependencyMap, MapNode } from '../api/types';
import { counts, fileText, neighbours, placeText, relations, sections, shared, unsynced } from './map';

const node = (id: string, kind: MapNode['kind'], repo: string, path = ''): MapNode => ({
  id,
  kind,
  name: id,
  repo,
  path,
  stack: [],
  how: [],
  infrastructure: [],
  build: [],
  deploy: [],
  environments: [],
  files: [],
  facts: [],
  external: [],
  external_count: 0,
});

const map: DependencyMap = {
  project_id: 'p1',
  overview: [],
  repositories: [
    { dir: 'shop', full_path: 'acme/shop', commit: 'c1', synced: true, truncated: false },
    { dir: 'infra', full_path: 'acme/infra', commit: null, synced: false, truncated: false },
  ],
  nodes: [
    node('repo:shop', 'repository', 'shop'),
    node('unit:shop:web', 'service', 'shop', 'web'),
    node('unit:shop:admin', 'app', 'shop', 'admin'),
    node('unit:shop:ui', 'library', 'shop', 'ui'),
    node('chart:shop:deploy/web', 'chart', 'shop', 'deploy/web'),
    node('pipeline:shop:.gitlab-ci.yml', 'pipeline', 'shop', '.gitlab-ci.yml'),
    node('repo:infra', 'repository', 'infra'),
    node('ci:acme/ci/deploy-web@2', 'ci-definition', '', 'acme/ci/deploy-web@2'),
    node('infra:postgresql', 'infrastructure', '', 'postgresql'),
  ],
  edges: [
    { from: 'repo:shop', to: 'unit:shop:web', kind: 'contains', via: 'found in the repository' },
    { from: 'unit:shop:web', to: 'unit:shop:ui', kind: 'depends-on', via: 'package.json: @acme/ui' },
    { from: 'unit:shop:admin', to: 'unit:shop:ui', kind: 'depends-on', via: 'package.json: @acme/ui' },
    { from: 'unit:shop:web', to: 'chart:shop:deploy/web', kind: 'deployed-by', via: 'values image web' },
    { from: 'unit:shop:web', to: 'infra:postgresql', kind: 'uses', via: 'package.json: pg' },
    { from: 'pipeline:shop:.gitlab-ci.yml', to: 'ci:acme/ci/deploy-web@2', kind: 'includes', via: 'include component' },
  ],
};

describe('the dependency map, arranged', () => {
  it('groups each repository into what runs, its libraries and its deployers', () => {
    const [shop, infra] = sections(map);
    expect(shop.node?.id).toBe('repo:shop');
    expect(shop.runs.map((n) => n.id)).toEqual(['unit:shop:web', 'unit:shop:admin']);
    expect(shop.libraries.map((n) => n.id)).toEqual(['unit:shop:ui']);
    expect(shop.deployers.map((n) => n.id)).toEqual(['chart:shop:deploy/web', 'pipeline:shop:.gitlab-ci.yml']);
    expect(infra.runs).toEqual([]);
    expect(unsynced(map).map((r) => r.dir)).toEqual(['infra']);
  });

  it("names a node's relations both ways, with what each was read from", () => {
    const web = relations(map, 'unit:shop:web');
    expect(web.dependsOn.map((r) => [r.node.id, r.via])).toEqual([['unit:shop:ui', 'package.json: @acme/ui']]);
    expect(web.deployedBy.map((r) => r.node.id)).toEqual(['chart:shop:deploy/web']);
    expect(relations(map, 'unit:shop:ui').usedBy.map((r) => r.node.id)).toEqual(['unit:shop:web', 'unit:shop:admin']);
    expect(relations(map, 'chart:shop:deploy/web').deploys.map((r) => r.node.id)).toEqual(['unit:shop:web']);
  });

  it('keeps the shared CI definitions and the infrastructure apart from the repositories', () => {
    const { ci, infrastructure } = shared(map);
    expect(ci.map((n) => n.id)).toEqual(['ci:acme/ci/deploy-web@2']);
    expect(infrastructure.map((n) => n.id)).toEqual(['infra:postgresql']);
    expect(relations(map, 'unit:shop:web').uses.map((r) => [r.node.id, r.via])).toEqual([
      ['infra:postgresql', 'package.json: pg'],
    ]);
    expect(relations(map, 'infra:postgresql').neededBy.map((r) => r.node.id)).toEqual(['unit:shop:web']);
    expect(relations(map, 'pipeline:shop:.gitlab-ci.yml').includes.map((r) => r.node.id)).toEqual([
      'ci:acme/ci/deploy-web@2',
    ]);
    expect(relations(map, 'ci:acme/ci/deploy-web@2').includedBy.map((r) => r.node.id)).toEqual([
      'pipeline:shop:.gitlab-ci.yml',
    ]);
    expect(placeText(infrastructure[0])).toBe('postgresql');
  });

  it('highlights the neighbours of a selection, not its repository', () => {
    expect([...neighbours(map, 'unit:shop:web')].sort()).toEqual([
      'chart:shop:deploy/web',
      'infra:postgresql',
      'unit:shop:ui',
    ]);
    expect(neighbours(map, null).size).toBe(0);
  });

  it('counts the kinds and writes files and places as one line', () => {
    expect(counts(map)).toEqual({
      repository: 2,
      service: 1,
      app: 1,
      library: 1,
      chart: 1,
      pipeline: 1,
      'ci-definition': 1,
      infrastructure: 1,
    });
    expect(fileText({ repo: 'shop', path: 'web/Dockerfile', role: 'dockerfile' })).toBe('shop › web/Dockerfile');
    expect(placeText(map.nodes[1])).toBe('shop/web');
    expect(placeText(map.nodes[0])).toBe('shop');
  });
});
