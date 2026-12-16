import { describe, expect, it } from 'vitest';
import type { DependencyMap, MapEdge, MapNode } from '../api/types';
import { COLUMNS, LARGE_EDGES, NODE_H, around, boxOf, defaultFilters, diagram, librariesId, type DiagramFilters } from './graph';

const node = (id: string, kind: MapNode['kind'], repo: string, extra: Partial<MapNode> = {}): MapNode => ({
  id,
  kind,
  name: id.split(':').pop() || id,
  repo,
  path: '',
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
  ...extra,
});

const edge = (from: string, to: string, kind: MapEdge['kind'], extra: Partial<MapEdge> = {}): MapEdge => ({
  from,
  to,
  kind,
  via: `${from} ${kind} ${to}`,
  ...extra,
});

const map: DependencyMap = {
  project_id: 'p1',
  overview: [],
  repositories: [
    { dir: 'web', full_path: 'acme/web', commit: 'c1', synced: true, truncated: false },
    { dir: 'api', full_path: 'acme/api', commit: 'c2', synced: true, truncated: false },
    { dir: 'ops', full_path: 'acme/ops', commit: null, synced: false, truncated: false },
  ],
  nodes: [
    node('repo:web', 'repository', 'web'),
    node('unit:web:portal', 'app', 'web', { built_as: 'static web bundle (Vite: `vite build`)' }),
    node('unit:web:kit', 'library', 'web'),
    node('unit:web:icons', 'library', 'web'),
    node('pipeline:web:.gitlab-ci.yml', 'pipeline', 'web'),
    node('repo:api', 'repository', 'api'),
    node('unit:api:orders', 'service', 'api'),
    node('unit:api:billing', 'service', 'api'),
    node('chart:api:helm', 'chart', 'api'),
    node('repo:ops', 'repository', 'ops'),
    node('ci:acme/ci/deploy-web@2', 'ci-definition', ''),
    node('infra:postgresql', 'infrastructure', '', { name: 'PostgreSQL' }),
  ],
  edges: [
    edge('repo:web', 'unit:web:portal', 'contains'),
    edge('unit:web:portal', 'unit:web:kit', 'depends-on'),
    edge('unit:web:portal', 'unit:web:icons', 'depends-on'),
    edge('unit:web:portal', 'unit:api:orders', 'calls'),
    edge('unit:web:portal', 'unit:api:billing', 'calls', { inferred: true }),
    edge('unit:web:portal', 'ci:acme/ci/deploy-web@2', 'deployed-by'),
    edge('pipeline:web:.gitlab-ci.yml', 'ci:acme/ci/deploy-web@2', 'includes'),
    edge('unit:api:orders', 'chart:api:helm', 'deployed-by'),
    edge('unit:api:orders', 'infra:postgresql', 'uses'),
  ],
};

const filters = (over: Partial<DiagramFilters> = {}): DiagramFilters => ({ ...defaultFilters(map), ...over });

describe('the architecture diagram', () => {
  it('draws a lane per repository, then the shared CI and the infrastructure', () => {
    const d = diagram(map, filters());
    expect(d.lanes.map((l) => [l.kind, l.title, l.synced])).toEqual([
      ['repository', 'acme/web', true],
      ['repository', 'acme/api', true],
      ['repository', 'acme/ops', false],
      ['ci', null, true],
      ['infrastructure', null, true],
    ]);
    const [web, api] = d.lanes;
    // What runs first, the libraries collapsed into one box, then what builds and deploys.
    expect(web.nodes.map((n) => [n.id, n.kind])).toEqual([
      ['unit:web:portal', 'app'],
      [librariesId('web'), 'libraries'],
      ['pipeline:web:.gitlab-ci.yml', 'pipeline'],
    ]);
    expect(web.nodes[1].members).toEqual(['unit:web:kit', 'unit:web:icons']);
    expect(web.nodes[1].label).toBe('2');
    expect(web.nodes[0].sub).toBe('static web bundle (Vite: `vite build`)');
    expect(api.nodes.map((n) => n.id)).toEqual(['unit:api:orders', 'unit:api:billing', 'chart:api:helm']);
  });

  it('lays the boxes out in rows inside their lanes, one section a row, lanes one under another', () => {
    const d = diagram(map, filters());
    for (const lane of d.lanes) {
      for (const n of lane.nodes) {
        expect(n.y).toBeGreaterThanOrEqual(lane.y);
        expect(n.y + n.h).toBeLessThanOrEqual(lane.y + lane.h);
      }
    }
    for (let i = 1; i < d.lanes.length; i += 1) {
      expect(d.lanes[i].y).toBeGreaterThanOrEqual(d.lanes[i - 1].y + d.lanes[i - 1].h);
    }
    const [web] = d.lanes;
    // Three sections, three rows.
    expect(new Set(web.nodes.map((n) => n.y)).size).toBe(3);
    // Boxes of one row never overlap.
    const api = d.lanes[1];
    expect(api.nodes[1].x - api.nodes[0].x).toBeGreaterThanOrEqual(api.nodes[0].w);
    expect(d.height).toBe(d.lanes[d.lanes.length - 1].y + d.lanes[d.lanes.length - 1].h);
  });

  it('wraps a long section after a row of boxes', () => {
    const many: DependencyMap = {
      ...map,
      nodes: [
        ...map.nodes,
        ...Array.from({ length: COLUMNS + 1 }, (_, i) => node(`unit:api:s${i}`, 'service', 'api')),
      ],
    };
    const api = diagram(many, filters()).lanes[1];
    const services = api.nodes.filter((n) => n.kind === 'service');
    expect(services[COLUMNS].y).toBe(services[0].y + NODE_H + 20);
    expect(services[COLUMNS].x).toBe(services[0].x);
  });

  it('joins the links to collapsed libraries, and drops what the filters leave out', () => {
    // Another repository's links to the libraries join on their box; the repository's own are left out.
    const crossed: DependencyMap = {
      ...map,
      edges: [...map.edges, edge('unit:api:orders', 'unit:web:kit', 'depends-on'), edge('unit:api:billing', 'unit:web:icons', 'depends-on')],
    };
    const joined = diagram(crossed, filters());
    expect(joined.edges.filter((e) => e.to === librariesId('web')).map((e) => [e.from, e.count])).toEqual([
      ['unit:api:orders', 1],
      ['unit:api:billing', 1],
    ]);
    expect(joined.edges.some((e) => e.from === 'unit:web:portal' && e.to === librariesId('web'))).toBe(false);
    // Selected, a part shows them.
    const focused = diagram(crossed, filters(), 'unit:web:portal');
    const libs = focused.edges.find((e) => e.from === 'unit:web:portal' && e.to === librariesId('web'));
    expect(libs).toMatchObject({ kind: 'depends-on', count: 2 });
    expect(libs?.path.startsWith('M ')).toBe(true);
    const d = diagram(map, filters());
    expect(d.edges.find((e) => e.to === 'unit:api:billing')?.inferred).toBe(true);
    expect(d.edges.find((e) => e.to === 'unit:api:orders')?.inferred).toBe(false);
    // `contains` is the lane, never a link.
    expect(d.edges.some((e) => e.kind === 'contains')).toBe(false);

    const hidden = diagram(map, filters({ libraries: 'hidden', infrastructure: false }));
    expect(hidden.nodes.some((n) => n.kind === 'libraries' || n.kind === 'library')).toBe(false);
    expect(hidden.lanes.map((l) => l.kind)).not.toContain('infrastructure');
    expect(hidden.edges.some((e) => e.kind === 'uses')).toBe(false);
    expect(hidden.hiddenEdges).toBe(3);

    const shown = diagram(map, filters({ libraries: 'shown' }));
    expect(shown.nodes.filter((n) => n.kind === 'library').map((n) => n.id)).toEqual(['unit:web:kit', 'unit:web:icons']);
    expect(shown.edges.filter((e) => e.kind === 'depends-on')).toHaveLength(2);

    const onlyCalls = diagram(map, filters({ edges: { ...filters().edges, 'depends-on': false, 'deployed-by': false, uses: false, includes: false } }));
    expect(onlyCalls.edges.map((e) => e.kind)).toEqual(['calls', 'calls']);
    const noDeployers = diagram(map, filters({ deployers: false }));
    expect(noDeployers.nodes.some((n) => n.kind === 'chart' || n.kind === 'pipeline')).toBe(false);
  });

  it('keeps a selection bright with its neighbours, a collapsed library by its box', () => {
    const d = diagram(map, filters());
    const near = around(d, 'unit:api:orders');
    expect([...near.nodes].sort()).toEqual(['chart:api:helm', 'infra:postgresql', 'unit:api:orders', 'unit:web:portal']);
    expect(near.edges.size).toBe(3);
    expect(around(d, null).nodes.size).toBe(0);
    expect(boxOf(d, 'unit:web:kit')).toBe(librariesId('web'));
    expect(boxOf(d, 'unit:api:orders')).toBe('unit:api:orders');
    expect(boxOf(d, 'repo:web')).toBeNull();
  });

  it('starts a large map with fewer kinds of link', () => {
    expect(defaultFilters(map).edges).toMatchObject({ uses: true, includes: true, calls: true, contains: false });
    const large: DependencyMap = {
      ...map,
      edges: Array.from({ length: LARGE_EDGES + 1 }, (_, i) => edge('unit:api:orders', `infra:x${i}`, 'uses')),
    };
    expect(defaultFilters(large).edges).toMatchObject({
      uses: false,
      includes: false,
      'deployed-by': false,
      calls: true,
      'depends-on': true,
    });
    expect(diagram(large, defaultFilters(large)).large).toBe(true);
    // A selected part shows every link it has, whatever the filters.
    const quiet = { ...defaultFilters(map), edges: { ...defaultFilters(map).edges, uses: false, 'deployed-by': false } };
    expect(diagram(map, quiet).edges.some((e) => e.kind === 'uses')).toBe(false);
    const selected = diagram(map, quiet, 'unit:api:orders');
    expect(selected.edges.filter((e) => e.from === 'unit:api:orders').map((e) => e.kind).sort()).toEqual(['deployed-by', 'uses']);
  });

  it('draws nothing for an empty map', () => {
    const d = diagram({ ...map, repositories: [], nodes: [], edges: [] }, filters());
    expect(d.nodes).toEqual([]);
    expect(d.lanes).toEqual([]);
    expect(d.height).toBe(0);
  });
});
