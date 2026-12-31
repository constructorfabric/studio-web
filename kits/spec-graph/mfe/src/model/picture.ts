/**
 * A graph picture as graphology lays it out for sigma.js (GraphCanvas):
 * - **Depth** (a node's surroundings): ForceAtlas2 from a deterministic start,
 *   the centre fixed in the middle;
 * - **Whole graph**: Louvain communities, each packed in its own circle
 *   (circlepack). ForceAtlas2 alone drew insight's graph as one disc: a few hub
 *   documents link nearly everything, so the communities never separated; packed
 *   by community, the islands match the repository's components.
 *
 * Everything here is pure graphology, no WebGL, so it runs under tests. Node
 * size follows the number of links; colour follows the type or the community.
 */

import Graph from 'graphology';
import louvain from 'graphology-communities-louvain';
import { circlepack } from 'graphology-layout';
import forceAtlas2 from 'graphology-layout-forceatlas2';
import type { Picture, PictureEdge } from '../api/types';
import { colourOf } from './look';

export interface NodeAttrs {
  label: string;
  /** The node type. Not `type`: sigma reads `type` as the program that draws it. */
  kind: string;
  path: string;
  line?: number;
  x: number;
  y: number;
  size: number;
  color: string;
  cluster?: number;
  /** On the whole graph with facts: the node its facts are packed around, theirs and its own. */
  hub?: string;
  /** What the legend filters by: the node type, or a finding's rule family. */
  cat?: string;
}

export interface EdgeAttrs {
  kind: 'static' | 'analysis';
  /** The edge type (`links_to`, …). Not `type`: sigma reads `type` as the program that draws it. */
  relation: string;
  /** Shown on the edge where edge labels are drawn (the ontology). */
  label: string;
  color: string;
  size: number;
}

export type PictureGraph = Graph<NodeAttrs, EdgeAttrs>;

export interface Cluster {
  id: number;
  /** Its best-linked document (or node): the one labelled when the whole graph is shown. */
  lead: string;
  /** The commonest document directory among its nodes, and its best-linked document. */
  name: string;
  size: number;
  colour: string;
}

/**
 * Eight hues for the eight largest communities, validated together (dataviz
 * validate_palette, light and dark: CVD separation, normal-vision floor, lightness,
 * chroma), in this fixed order; smaller communities share one grey, never a
 * generated ninth hue.
 */
export const CLUSTER_COLOURS = ['#2563eb', '#d97706', '#db2777', '#7c3aed', '#0891b2', '#a16207', '#be185d', '#4f46e5', '#16a34a'];
export const SMALL = '#94a3b8';

/** A fact among thousands: small. */
const FACT = 2;
const sizeFor = (degree: number) => Math.min(16, 3 + Math.sqrt(degree) * 1.5);

/** The picture as an undirected graph, one edge per pair (a judge's edge wins over a stated one). */
export function toGraph(p: Picture): PictureGraph {
  const g = new Graph<NodeAttrs, EdgeAttrs>({ type: 'undirected', multi: false, allowSelfLoops: false });
  for (const n of p.nodes) {
    if (g.hasNode(n.key)) continue;
    g.addNode(n.key, {
      label: n.name ?? n.key,
      kind: n.type,
      path: n.path ?? '',
      line: n.line,
      x: 0,
      y: 0,
      size: 4,
      color: colourOf(n.type),
    });
  }
  for (const e of p.edges) {
    if (e.from === e.to || !g.hasNode(e.from) || !g.hasNode(e.to)) continue;
    const analysis = e.kind === 'analysis';
    const attrs: EdgeAttrs = {
      kind: e.kind,
      relation: e.type,
      label: e.type,
      color: analysis ? '#7c3aed' : '#cbd5e1',
      size: analysis ? 1.2 : 0.6,
    };
    const at = g.edge(e.from, e.to);
    if (at === undefined) {
      g.addEdge(e.from, e.to, attrs);
      continue;
    }
    // one edge per pair: its relations listed, a judge's edge drawn as one
    const had = g.getEdgeAttributes(at);
    const relation = had.relation.split(', ').includes(e.type) ? had.relation : `${had.relation}, ${e.type}`;
    g.replaceEdgeAttributes(
      at,
      analysis || had.kind === 'analysis'
        ? { ...attrs, kind: 'analysis', color: '#7c3aed', size: 1.2, relation, label: relation }
        : { ...had, relation, label: relation },
    );
  }
  const weights = new Map(p.nodes.filter((n) => n.weight != null).map((n) => [n.key, n.weight as number]));
  g.forEachNode((k) =>
    g.setNodeAttribute(
      k,
      'size',
      weights.has(k) ? Math.min(24, 4 + Math.sqrt(weights.get(k) ?? 0) * 0.45) : sizeFor(g.degree(k)),
    ),
  );
  return g;
}

/** The directory a path names its component by: `docs/components/backend/authenticator/…` -> `components/backend/authenticator`. */
export function areaOf(path: string): string {
  const parts = path.split('/').filter(Boolean);
  if (parts.length < 2) return '';
  const dirs = parts.slice(0, -1);
  const start = dirs[0] === 'docs' || dirs[0] === 'src' ? 1 : 0;
  return dirs.slice(start, start + 3).join('/');
}

/**
 * Louvain communities, deterministic (a seeded random), each named by its commonest
 * directory and best-linked document. Communities of fewer than `minSize` nodes share
 * one grey.
 */
export function clusters(g: PictureGraph, resolution = 0.6, minSize = 4): Cluster[] {
  if (g.order === 0) return [];
  let seed = 1;
  const rng = () => {
    seed = (seed * 16807) % 2147483647;
    return (seed - 1) / 2147483646;
  };
  const of = louvain(g, { resolution, rng });
  const members = new Map<number, string[]>();
  for (const [k, c] of Object.entries(of)) members.set(c, [...(members.get(c) ?? []), k]);
  const ordered = [...members.entries()].sort((a, b) => b[1].length - a[1].length);
  const out: Cluster[] = [];
  ordered.forEach(([c, keys], i) => {
    const areas = new Map<string, number>();
    let lead = keys[0];
    for (const k of keys) {
      const a = areaOf(g.getNodeAttribute(k, 'path'));
      if (a) areas.set(a, (areas.get(a) ?? 0) + 1);
      if (
        g.getNodeAttribute(k, 'kind') === 'document' &&
        (g.getNodeAttribute(lead, 'kind') !== 'document' || g.degree(k) > g.degree(lead))
      )
        lead = k;
    }
    const area = [...areas.entries()].sort((a, b) => b[1] - a[1])[0]?.[0];
    const leadLabel = g.getNodeAttribute(lead, 'label');
    const colour = keys.length >= minSize && i < CLUSTER_COLOURS.length ? CLUSTER_COLOURS[i] : SMALL;
    for (const k of keys) g.setNodeAttribute(k, 'cluster', i);
    out.push({ id: i, lead, name: area ? `${area} · ${leadLabel}` : leadLabel, size: keys.length, colour });
    void c;
  });
  return out;
}

/** Whole graph: each community packed in its own circle. */
export function layoutIslands(g: PictureGraph): void {
  circlepack.assign(g, { hierarchyAttributes: ['cluster'], scale: 1 });
}

const LAYER = ['concept', 'fact'];
const quiet = (e: PictureEdge): EdgeAttrs => ({ kind: e.kind, relation: e.type, label: e.type, color: '#cbd5e1', size: 0.6 });

/**
 * Whole graph with what a model read, when it is shown. The communities are those of the graph
 * without it. Facts are packed around the document or section that states them, which spreads the
 * graph out; concepts are then put amid what they are linked to, and move nothing.
 */
export function layoutWhole(p: Picture): { g: PictureGraph; found: Cluster[] } {
  const g = toGraph({ ...p, nodes: p.nodes.filter((n) => !LAYER.includes(n.type)) });
  const found = clusters(g);
  const byKey = new Map(p.nodes.filter((n) => LAYER.includes(n.type)).map((n) => [n.key, n]));
  const add = (key: string, at: { x: number; y: number; size: number; cluster?: number; hub?: string }) => {
    const n = byKey.get(key);
    if (n) g.addNode(key, { label: n.name ?? key, kind: n.type, path: n.path ?? '', line: n.line, color: colourOf(n.type), ...at });
  };
  let facts = false;
  for (const e of p.edges) {
    if (e.type !== 'stated_in' || byKey.get(e.from)?.type !== 'fact' || g.hasNode(e.from) || !g.hasNode(e.to)) continue;
    facts = true;
    add(e.from, { x: 0, y: 0, size: FACT, cluster: g.getNodeAttribute(e.to, 'cluster'), hub: e.to });
    g.setNodeAttribute(e.to, 'hub', e.to);
    g.addEdge(e.from, e.to, quiet(e));
  }
  if (facts) circlepack.assign(g, { hierarchyAttributes: ['cluster', 'hub'], scale: 1 });
  else layoutIslands(g);
  // a concept's links: from its facts when they are drawn, else to its documents
  const links = new Map<string, [string, PictureEdge][]>();
  const link = (concept: string, other: string, e: PictureEdge) => links.set(concept, [...(links.get(concept) ?? []), [other, e]]);
  for (const e of p.edges) {
    if (e.type !== 'about') continue;
    if (byKey.get(e.from)?.type === 'concept' && g.hasNode(e.to)) link(e.from, e.to, e);
    else if (byKey.get(e.to)?.type === 'concept' && g.hasNode(e.from)) link(e.to, e.from, e);
  }
  const taken = new Map<string, number>();
  for (const [key, own] of links) {
    const mean = (axis: 'x' | 'y') => own.reduce((sum, [k]) => sum + g.getNodeAttribute(k, axis), 0) / own.length;
    const [x, y] = [mean('x'), mean('y')];
    // those of one place around each other
    const spot = `${Math.round(x / 10)}|${Math.round(y / 10)}`;
    const i = taken.get(spot) ?? 0;
    taken.set(spot, i + 1);
    const r = Math.sqrt(i) * 9;
    const turn = i * 2.399963;
    add(key, { x: x + Math.cos(turn) * r, y: y + Math.sin(turn) * r, size: sizeFor(own.length) });
  }
  for (const [key, own] of links) for (const [k, e] of own) g.mergeEdge(key, k, quiet(e));
  return { g, found };
}

/** Depth: ForceAtlas2 from a deterministic spiral, the centre fixed in the middle. */
export function layoutAround(g: PictureGraph, centre?: string, iterations = 400): void {
  let i = 0;
  g.forEachNode((k, a) => {
    i += 1;
    const t = i * 2.399963;
    const r = Math.sqrt(i) * 10;
    g.mergeNodeAttributes(k, k === centre ? { x: 0, y: 0 } : { x: Math.cos(t) * r, y: Math.sin(t) * r });
    void a;
  });
  if (centre && g.hasNode(centre)) {
    g.setNodeAttribute(centre, 'size', g.getNodeAttribute(centre, 'size') * 1.6);
    g.mergeNodeAttributes(centre, { fixed: true } as Partial<NodeAttrs>);
  }
  if (g.order < 2) return;
  const inferred = forceAtlas2.inferSettings(g);
  // thousands of nodes settle well enough in fewer steps, and nobody waits for them
  if (g.order > 1500) iterations = Math.min(iterations, 100);
  forceAtlas2.assign(g, {
    iterations,
    settings: {
      ...inferred,
      linLogMode: true,
      outboundAttractionDistribution: true,
      gravity: 1,
      scalingRatio: 4,
      barnesHutOptimize: g.order > 300,
    },
  });
}

/**
 * Finding rules in eight families, coloured with the validated eight hues in this order; a rule
 * no family names is `other`.
 */
export const FAMILIES: { key: string; match: RegExp | null }[] = [
  { key: 'contradiction', match: /^contradiction\./ },
  { key: 'coverage', match: /^coverage\./ },
  { key: 'links', match: /^(link|anchor)\./ },
  { key: 'reach', match: /^document\./ },
  { key: 'stale', match: /^stale\./ },
  { key: 'status', match: /^(status|decision)\./ },
  { key: 'reference', match: /^reference\./ },
  { key: 'marker', match: /^(marker|orphan)\./ },
  { key: 'other', match: null },
];

/** A finding node's rule, from its name (`rule: subject`). */
export const ruleOf = (label: string) => label.split(':', 1)[0].trim();

export function familyOf(rule: string): string {
  return (FAMILIES.find((f) => f.match?.test(rule)) ?? FAMILIES[FAMILIES.length - 1]).key;
}

export const familyColour = (family: string) =>
  CLUSTER_COLOURS[
    Math.max(
      0,
      FAMILIES.findIndex((f) => f.key === family),
    )
  ];

/** A node beside the findings it is drawn with: a document dark, a concept or a fact, asked for, in its colour, the rest quiet greys. */
export const quietColour = (type: string) => (type === 'document' ? '#475569' : LAYER.includes(type) ? colourOf(type) : SMALL);

/**
 * Colour every node: by its type, by its community (`clusters` first), or, for findings, by its
 * rule family with every other node a quiet grey but documents. `cat` is what the legend filters.
 */
export function colourBy(g: PictureGraph, by: 'type' | 'cluster' | 'finding', found: Cluster[]): void {
  g.forEachNode((k, a) => {
    if (by === 'finding') {
      const family = a.kind === 'finding' ? familyOf(ruleOf(a.label)) : null;
      g.mergeNodeAttributes(k, {
        color: family ? familyColour(family) : quietColour(a.kind),
        cat: family ?? a.kind,
      });
      return;
    }
    g.mergeNodeAttributes(k, {
      color: by === 'cluster' && a.cluster != null ? (found[a.cluster]?.colour ?? SMALL) : colourOf(a.kind),
      cat: a.kind,
    });
  });
}

/**
 * The findings, the sections they cite and the documents of those sections, for the findings
 * view: finding → section → document. A finding that cites a whole document links to it directly.
 * A document's name ends with its file name, the way a finding's card names the place.
 * `rule` keeps one rule's findings.
 */
export function findingsPicture(p: Picture, rule?: string | null): Picture {
  const docOf = (k: string) => `doc:${k.slice(4).split('#')[0]}`;
  const findings = p.nodes.filter((n) => n.type === 'finding' && (!rule || ruleOf(n.name ?? '') === rule));
  const keep = new Set(findings.map((n) => n.key));
  const edges = new Map<string, PictureEdge>();
  const link = (from: string, to: string, type: string) =>
    edges.set(`${from}|${to}`, { from, to, type, kind: 'static' });
  const sections = new Set<string>();
  const docs = new Set<string>();
  for (const e of p.edges) {
    if (!keep.has(e.from) || e.type !== 'finding_cites') continue;
    link(e.from, e.to, e.type);
    if (e.to.startsWith('sec:')) {
      sections.add(e.to);
      docs.add(docOf(e.to));
      link(e.to, docOf(e.to), 'has_section');
    } else docs.add(e.to);
  }
  const byKey = new Map(p.nodes.map((n) => [n.key, n]));
  const sectionNodes = [...sections].map(
    (k) =>
      byKey.get(k) ?? { key: k, type: 'section', name: k.split('#')[1] ?? k.slice(4), path: k.slice(4).split('#')[0] },
  );
  const docNodes = [...docs].map((k) => {
    const n = byKey.get(k) ?? { key: k, type: 'document', path: k.slice(4) };
    return { ...n, path: n.path ?? k.slice(4), name: n.name || (n.path ?? k.slice(4)).split('/').pop() };
  });
  return { nodes: [...findings, ...sectionNodes, ...docNodes], edges: [...edges.values()] };
}

/**
 * What lights up with a node when it is hovered or chosen: the node, its neighbours, and one step
 * further through each neighbouring section to nodes of another kind than the node's. A finding
 * shows its sections and their documents; a document shows its sections and the findings on them.
 */
export function focusOf(g: PictureGraph, key: string): Set<string> {
  const out = new Set<string>();
  if (!g.hasNode(key)) return out;
  out.add(key);
  const kind = g.getNodeAttribute(key, 'kind');
  g.forEachNeighbor(key, (n, a) => {
    out.add(n);
    if (a.kind !== 'section' || kind === 'section') return;
    g.forEachNeighbor(n, (m, b) => {
      if (b.kind !== kind && b.kind !== 'section') out.add(m);
    });
  });
  return out;
}

/**
 * A label in the focus: a document's title ends with its file (`Identity Resolution · README.md`),
 * so it reads like a finding's `README.md:46` and look-alike titles are told apart. Zoomed out,
 * without a focus, the title alone keeps the labels short.
 */
export function focusLabel(a: Pick<NodeAttrs, 'kind' | 'label' | 'path'>): string {
  if (a.kind !== 'document' || !a.path) return a.label;
  const file = a.path.split('/').pop() ?? '';
  return !file || a.label === file || a.label.endsWith(` · ${file}`) ? a.label : `${a.label} · ${file}`;
}

/**
 * Where a label's text goes on a canvas `room` wide: right of its node; left of it where the edge
 * would cut it; and when neither side has the room, on the wider one, as much of it as fits.
 */
export function labelPlace(x: number, r: number, width: number, room: number): { at: number; width: number } {
  const right = x + r + 3;
  const onRight = room - right - 4;
  const onLeft = x - r - 3 - 4;
  if (x < 0 || x > room || width <= onRight) return { at: right, width };
  const fits = Math.min(width, Math.max(onLeft, onRight));
  return { at: fits <= onLeft ? x - r - 3 - fits : right, width: fits };
}

/**
 * Which labels to draw so none covers another: each label is a box beside its node on the screen
 * with a little margin (`x`, `y` its node's centre, `r` the node's radius, `width` the text's), taken in the given order
 * (the most important first) and kept when it overlaps no box kept before it.
 */
export function apart(
  labels: { key: string; x: number; y: number; r: number; width: number }[],
  height = 20,
  room = Infinity,
): Set<string> {
  const kept: { x0: number; x1: number; y0: number; y1: number }[] = [];
  const out = new Set<string>();
  for (const l of labels) {
    const { at, width } = labelPlace(l.x, l.r, l.width, room);
    const b = { x0: Math.min(l.x - l.r, at) - 6, x1: Math.max(l.x + l.r, at + width) + 7, y0: l.y - height / 2, y1: l.y + height / 2 };
    if (kept.some((k) => b.x0 < k.x1 && k.x0 < b.x1 && b.y0 < k.y1 && k.y0 < b.y1)) continue;
    kept.push(b);
    out.add(l.key);
  }
  return out;
}

/** The nodes whose labels always show: the centre, and the best-linked few. */
export function leaders(g: PictureGraph, count: number, centre?: string): Set<string> {
  const ranked = g.nodes().sort((a, b) => g.degree(b) - g.degree(a));
  return new Set([...(centre ? [centre] : []), ...ranked.slice(0, count)]);
}

/** The ontology as a picture: each node type a node (sized by this project's count), each edge type an edge. */
export function ontologyPicture(o: {
  nodes: Record<string, string>;
  edges: Record<string, { from: string[]; to: string[]; kind: string }>;
  counts?: Record<string, number>;
}): Picture {
  const counts = o.counts ?? {};
  const types = [...new Set([...Object.keys(o.nodes), ...Object.keys(counts)])];
  return {
    nodes: types.map((type) => ({
      key: type,
      type,
      name: `${type} (${counts[type] ?? 0})`,
      weight: counts[type] ?? 0,
    })),
    edges: Object.entries(o.edges).flatMap(([name, e]) =>
      e.from.flatMap((from) =>
        e.to.map((to) => ({
          from,
          to,
          type: name,
          kind: (e.kind.startsWith('analysis') ? 'analysis' : 'static') as 'analysis' | 'static',
        })),
      ),
    ),
  };
}
