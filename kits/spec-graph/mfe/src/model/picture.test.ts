import { describe, expect, it } from 'vitest';
import type { Picture } from '../api/types';
import {
  apart,
  labelPlace,
  areaOf,
  clusters,
  ontologyPicture,
  familyColour,
  familyOf,
  findingsPicture,
  focusLabel,
  focusOf,
  ruleOf,
  colourBy,
  layoutAround,
  layoutIslands,
  layoutWhole,
  leaders,
  toGraph,
  CLUSTER_COLOURS,
} from './picture';

describe('concepts on the whole graph', () => {
  it('puts them amid their documents and moves nothing else', () => {
    const p = twoAreas();
    const [a, b] = [p.nodes[0].key, p.nodes[p.nodes.length - 1].key];
    const about = (from: string, to: string) => ({ from, to, type: 'about', kind: 'static' as const });
    const names = ['concept:x:one', 'concept:x:two'];
    const more: Picture = {
      ...p,
      nodes: [...p.nodes, ...names.map((key) => ({ key, type: 'concept' }))],
      edges: [...p.edges, ...names.flatMap((n) => [about(n, a), about(n, b)])],
    };
    const before = layoutWhole(p).g;
    const { g } = layoutWhole(more);
    for (const n of p.nodes)
      for (const what of ['x', 'y', 'size'] as const) expect(g.getNodeAttribute(n.key, what)).toBe(before.getNodeAttribute(n.key, what));
    const x = (k: string) => g.getNodeAttribute(k, 'x');
    expect(x(names[0])).toBeCloseTo((x(a) + x(b)) / 2);
    // its facts around the documents, the concept between them
    const facts = [a, b].map((to, i) => ({ key: `fact:${i}`, to }));
    const drawn = layoutWhole({
      ...p,
      nodes: [...p.nodes, { key: names[0], type: 'concept' }, ...facts.map(({ key }) => ({ key, type: 'fact' }))],
      edges: [...p.edges, ...facts.flatMap(({ key, to }) => [{ ...about(key, to), type: 'stated_in' }, about(key, names[0])])],
    }).g;
    expect(drawn.neighbors(names[0]).sort()).toEqual(['fact:0', 'fact:1']);
    expect(drawn.getNodeAttribute(names[0], 'x')).toBeCloseTo((drawn.getNodeAttribute('fact:0', 'x') + drawn.getNodeAttribute('fact:1', 'x')) / 2);
    // one of the same documents beside it, not on it
    expect(x(names[1])).not.toBeCloseTo(x(names[0]));
  });
});

/** Two components of four documents each, linked once. */
function twoAreas(): Picture {
  const nodes = [];
  const edges = [];
  for (const area of ['auth', 'billing']) {
    for (let i = 0; i < 5; i += 1)
      nodes.push({
        key: `doc:docs/components/${area}/d${i}.md`,
        type: 'document',
        name: `${area} ${i}`,
        path: `docs/components/${area}/d${i}.md`,
      });
    for (let i = 1; i < 5; i += 1) {
      edges.push({
        from: `doc:docs/components/${area}/d0.md`,
        to: `doc:docs/components/${area}/d${i}.md`,
        type: 'links_to',
        kind: 'static' as const,
      });
      edges.push({
        from: `doc:docs/components/${area}/d${i}.md`,
        to: `doc:docs/components/${area}/d${(i % 4) + 1}.md`,
        type: 'links_to',
        kind: 'static' as const,
      });
    }
  }
  edges.push({
    from: 'doc:docs/components/auth/d0.md',
    to: 'doc:docs/components/billing/d0.md',
    type: 'links_to',
    kind: 'analysis' as const,
  });
  return { nodes, edges };
}

describe('graph pictures for sigma', () => {
  it("makes one undirected edge per pair, a judge's edge winning, sized by links", () => {
    const g = toGraph({
      nodes: [
        { key: 'a', type: 'document' },
        { key: 'b', type: 'requirement' },
      ],
      edges: [
        { from: 'a', to: 'b', type: 'defines', kind: 'static' },
        { from: 'b', to: 'a', type: 'judged_realizes', kind: 'analysis' },
        { from: 'a', to: 'missing', type: 'links_to', kind: 'static' },
      ],
    });
    expect(g.size).toBe(1);
    expect(g.getEdgeAttributes(g.edge('a', 'b')!).kind).toBe('analysis');
    expect(g.getNodeAttribute('a', 'color')).toBe('#2563eb');
  });

  it('names a component by its directory', () => {
    expect(areaOf('docs/components/backend/authenticator/specs/ADR/0001.md')).toBe('components/backend/authenticator');
    expect(areaOf('README.md')).toBe('');
  });

  it('finds the two components as two clusters, named and coloured, the same every time', () => {
    const g = toGraph(twoAreas());
    const found = clusters(g);
    expect(found.map((c) => c.size)).toEqual([5, 5]);
    expect(found.map((c) => c.name.split(' · ')[0]).sort()).toEqual(['components/auth', 'components/billing']);
    expect(found.every((c) => c.name.includes(' · '))).toBe(true);
    expect(found.map((c) => c.lead).sort()).toEqual([
      'doc:docs/components/auth/d0.md',
      'doc:docs/components/billing/d0.md',
    ]);
    expect(found[0].colour).toBe(CLUSTER_COLOURS[0]);
    const again = clusters(toGraph(twoAreas()));
    expect(again.map((c) => c.name)).toEqual(found.map((c) => c.name));
    colourBy(g, 'cluster', found);
    expect(new Set(g.mapNodes((_, a) => a.color)).size).toBe(2);
    colourBy(g, 'type', found);
    expect(new Set(g.mapNodes((_, a) => a.color))).toEqual(new Set(['#2563eb']));
  });

  it('packs each cluster on its own island', () => {
    const g = toGraph(twoAreas());
    clusters(g);
    layoutIslands(g);
    const centreOf = (area: string) => {
      const ks = g.filterNodes((k) => k.includes(`/${area}/`));
      return {
        x: ks.reduce((s, k) => s + g.getNodeAttribute(k, 'x'), 0) / ks.length,
        y: ks.reduce((s, k) => s + g.getNodeAttribute(k, 'y'), 0) / ks.length,
      };
    };
    const a = centreOf('auth');
    const b = centreOf('billing');
    const spread = Math.max(
      ...g
        .filterNodes((k) => k.includes('/auth/'))
        .map((k) => Math.hypot(g.getNodeAttribute(k, 'x') - a.x, g.getNodeAttribute(k, 'y') - a.y)),
    );
    expect(Math.hypot(a.x - b.x, a.y - b.y)).toBeGreaterThan(spread);
  });

  it('lays a depth picture out around a fixed centre, the same every time', () => {
    const centre = 'doc:docs/components/auth/d0.md';
    const one = toGraph(twoAreas());
    layoutAround(one, centre, 100);
    const two = toGraph(twoAreas());
    layoutAround(two, centre, 100);
    expect(one.getNodeAttribute(centre, 'x')).toBe(0);
    expect(one.getNodeAttribute(centre, 'y')).toBe(0);
    expect(one.mapNodes((_, a) => [a.x, a.y])).toEqual(two.mapNodes((_, a) => [a.x, a.y]));
    expect(leaders(one, 1, centre).has(centre)).toBe(true);
  });

  it('draws nothing for an empty picture', () => {
    const g = toGraph({ nodes: [], edges: [] });
    expect(clusters(g)).toEqual([]);
    layoutAround(g);
    layoutIslands(g);
    expect(g.order).toBe(0);
  });

  it('lists every relation of a pair on its one edge', () => {
    const g = toGraph({
      nodes: [
        { key: 'a', type: 'document' },
        { key: 'b', type: 'section' },
      ],
      edges: [
        { from: 'a', to: 'b', type: 'has_section', kind: 'static' },
        { from: 'a', to: 'b', type: 'links_to', kind: 'static' },
        { from: 'a', to: 'b', type: 'links_to', kind: 'static' },
      ],
    });
    expect(g.getEdgeAttribute(g.edge('a', 'b')!, 'label')).toBe('has_section, links_to');
  });

  it('draws the ontology: types sized by count, edge types between the types they connect', () => {
    const p = ontologyPicture({
      nodes: { document: 'A file', requirement: 'A requirement', design_element: 'An element' },
      edges: {
        defines: { from: ['document'], to: ['requirement', 'design_element'], kind: 'static (from the documents)' },
        judged_realizes: { from: ['design_element'], to: ['requirement'], kind: "analysis (a judge's conclusion)" },
      },
      counts: { requirement: 225, document: 83, phantom_node: 49 },
    });
    expect(p.nodes.map((n) => n.name).sort()).toEqual([
      'design_element (0)',
      'document (83)',
      'phantom_node (49)',
      'requirement (225)',
    ]);
    expect(p.edges).toHaveLength(3);
    const g = toGraph(p);
    expect(g.getNodeAttribute('requirement', 'size')).toBeGreaterThan(g.getNodeAttribute('document', 'size'));
    expect(g.getEdgeAttribute(g.edge('design_element', 'requirement')!, 'kind')).toBe('analysis');
  });

  it('sorts rules into families, each with its own validated colour', () => {
    expect(
      [
        'contradiction.value',
        'coverage.requirement-realized',
        'anchor.resolves',
        'document.reachable',
        'stale.superseded-link',
        'decision.status-superseded',
        'reference.misattributed',
        'bloat.near-duplicate',
        'orphan.code-marker',
        'marker.malformed',
      ].map(familyOf),
    ).toEqual(['contradiction', 'coverage', 'links', 'reach', 'stale', 'status', 'reference', 'other', 'marker', 'marker']);
    expect(
      new Set(
        ['contradiction', 'coverage', 'links', 'reach', 'stale', 'status', 'reference', 'marker', 'other'].map(familyColour),
      ).size,
    ).toBe(9);
    expect(ruleOf('link.resolves: docs/a.md -> docs/b.md')).toBe('link.resolves');
  });

  const cited: Picture = {
    nodes: [
      { key: 'finding:1', type: 'finding', name: 'link.resolves: a' },
      { key: 'finding:2', type: 'finding', name: 'contradiction.value: b' },
      { key: 'sec:docs/a.md#x', type: 'section', name: 'X', path: 'docs/a.md', line: 7 },
      { key: 'sec:docs/a.md#unused', type: 'section', name: 'Unused', path: 'docs/a.md', line: 20 },
      { key: 'doc:docs/a.md', type: 'document', name: 'A', path: 'docs/a.md' },
      { key: 'doc:docs/b.md', type: 'document', name: 'B', path: 'docs/b.md' },
    ],
    edges: [
      { from: 'finding:1', to: 'sec:docs/a.md#x', type: 'finding_cites', kind: 'analysis' },
      { from: 'finding:2', to: 'sec:docs/a.md#x', type: 'finding_cites', kind: 'analysis' },
      { from: 'finding:2', to: 'sec:docs/c.md#y', type: 'finding_cites', kind: 'analysis' },
      { from: 'finding:2', to: 'doc:docs/b.md', type: 'finding_cites', kind: 'analysis' },
      { from: 'doc:docs/a.md', to: 'doc:docs/b.md', type: 'links_to', kind: 'static' },
    ],
  };

  it('draws each finding to the sections it cites and each section to its document, one rule when asked', () => {
    const p = findingsPicture(cited);
    expect(p.nodes.map((n) => n.key).sort()).toEqual([
      'doc:docs/a.md',
      'doc:docs/b.md',
      'doc:docs/c.md',
      'finding:1',
      'finding:2',
      'sec:docs/a.md#x',
      'sec:docs/c.md#y',
    ]);
    expect(p.edges.map((e) => `${e.from}>${e.to}`).sort()).toEqual([
      'finding:1>sec:docs/a.md#x',
      'finding:2>doc:docs/b.md',
      'finding:2>sec:docs/a.md#x',
      'finding:2>sec:docs/c.md#y',
      'sec:docs/a.md#x>doc:docs/a.md',
      'sec:docs/c.md#y>doc:docs/c.md',
    ]);
    const byKey = new Map(p.nodes.map((n) => [n.key, n]));
    // a document keeps its title; the focus adds its file (focusLabel)
    expect(byKey.get('doc:docs/a.md')?.name).toBe('A');
    expect(byKey.get('sec:docs/a.md#x')).toMatchObject({ name: 'X', line: 7 });
    // a section or document missing from the overview is still drawn, from its key
    expect(byKey.get('sec:docs/c.md#y')).toMatchObject({ type: 'section', name: 'y', path: 'docs/c.md' });
    expect(byKey.get('doc:docs/c.md')).toMatchObject({ type: 'document', name: 'c.md', path: 'docs/c.md' });
    const one = findingsPicture(cited, 'link.resolves');
    expect(one.nodes.map((n) => n.key).sort()).toEqual(['doc:docs/a.md', 'finding:1', 'sec:docs/a.md#x']);
    const g = toGraph(p);
    colourBy(g, 'finding', []);
    expect(g.getNodeAttribute('finding:1', 'cat')).toBe('links');
    expect(g.getNodeAttribute('finding:1', 'color')).toBe(familyColour('links'));
    expect(g.getNodeAttribute('doc:docs/a.md', 'cat')).toBe('document');
    expect(g.getNodeAttribute('sec:docs/a.md#x', 'cat')).toBe('section');
  });

  it('keeps the labels that cover no more important one', () => {
    const at = (key: string, x: number, y: number, width = 100) => ({ key, x, y, r: 4, width });
    // b overlaps a (kept first); c is below a, clear of it; d overlaps c only
    const kept = apart([at('a', 0, 0), at('b', 50, 6), at('c', 0, 30), at('d', 90, 34)]);
    expect([...kept]).toEqual(['a', 'c']);
    expect([...apart([at('b', 50, 6), at('a', 0, 0)])]).toEqual(['b']);
  });

  it('puts a label on the side of its node with room for it', () => {
    expect(labelPlace(100, 5, 80, 400)).toEqual({ at: 108, width: 80 }); // right of the node
    expect(labelPlace(350, 5, 80, 400)).toEqual({ at: 262, width: 80 }); // the edge would cut it: left
    expect(labelPlace(150, 5, 300, 400)).toEqual({ at: 158, width: 238 }); // room on neither side: cut on the wider
    expect(labelPlace(250, 5, 300, 400)).toEqual({ at: 4, width: 238 });
    expect(labelPlace(450, 5, 80, 400)).toEqual({ at: 458, width: 80 }); // out of sight: as it was
    // a label moved left covers what is there
    const at = (key: string, x: number) => ({ key, x, y: 0, r: 5, width: 80 });
    expect([...apart([at('edge', 350), at('there', 200)], 20, 400)]).toEqual(['edge']);
  });

  it("ends a document's label with its file in the focus, once", () => {
    expect(focusLabel({ kind: 'document', label: 'PRD — Identity', path: 'docs/x/PRD.md' })).toBe('PRD — Identity · PRD.md');
    expect(focusLabel({ kind: 'document', label: 'PRD.md', path: 'docs/x/PRD.md' })).toBe('PRD.md');
    expect(focusLabel({ kind: 'document', label: 'A · a.md', path: 'docs/a.md' })).toBe('A · a.md');
    expect(focusLabel({ kind: 'section', label: 'API surface', path: 'docs/x/README.md' })).toBe('API surface');
  });

  it("lights up a finding's sections and their documents, and a document's sections and their findings", () => {
    const g = toGraph(findingsPicture(cited));
    expect([...focusOf(g, 'finding:1')].sort()).toEqual(['doc:docs/a.md', 'finding:1', 'sec:docs/a.md#x']);
    expect([...focusOf(g, 'doc:docs/a.md')].sort()).toEqual([
      'doc:docs/a.md',
      'finding:1',
      'finding:2',
      'sec:docs/a.md#x',
    ]);
    expect([...focusOf(g, 'sec:docs/a.md#x')].sort()).toEqual([
      'doc:docs/a.md',
      'finding:1',
      'finding:2',
      'sec:docs/a.md#x',
    ]);
    expect(focusOf(g, 'nowhere').size).toBe(0);
  });
});
