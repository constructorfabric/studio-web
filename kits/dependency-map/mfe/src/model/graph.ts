/**
 * The dependency map as an architecture diagram: one lane per repository,
 * then a lane for the shared CI definitions and one for the infrastructure;
 * in a repository's lane what runs (services and apps), its libraries
 * (collapsed into one box by default) and what builds and deploys them.
 * Pure: the filters in, boxes with their places and edges with their paths
 * out, so the layout is tested without a browser.
 */

import type { DependencyMap, EdgeKind, MapNode, NodeKind } from '../api/types';

/** The links the diagram draws (a repository containing its parts is its lane). */
export const DIAGRAM_EDGE_KINDS: readonly EdgeKind[] = ['calls', 'depends-on', 'deployed-by', 'uses', 'includes'];

/** The kinds of box, for the legend, in its order. */
export const DIAGRAM_NODE_KINDS: readonly DiagramNodeKind[] = [
  'service',
  'app',
  'library',
  'libraries',
  'chart',
  'pipeline',
  'compose',
  'ci-definition',
  'infrastructure',
];

/** A box: one of the map's nodes, or a repository's libraries collapsed into one. */
export type DiagramNodeKind = Exclude<NodeKind, 'repository'> | 'libraries';

export type LibrariesMode = 'collapsed' | 'shown' | 'hidden';

export interface DiagramFilters {
  libraries: LibrariesMode;
  /** Charts, pipelines and compose files. */
  deployers: boolean;
  ci: boolean;
  infrastructure: boolean;
  edges: Record<EdgeKind, boolean>;
}

/** Over this many links the map is large: the defaults draw fewer kinds. */
export const LARGE_EDGES = 250;

/**
 * What the diagram shows first: libraries collapsed; on a large map only the
 * calls and dependencies (a selected part still shows all its links).
 */
export function defaultFilters(map: DependencyMap): DiagramFilters {
  const links = map.edges.filter((e) => e.kind !== 'contains').length;
  const large = links > LARGE_EDGES;
  return {
    libraries: 'collapsed',
    deployers: true,
    ci: true,
    infrastructure: true,
    edges: { contains: false, calls: true, 'depends-on': true, 'deployed-by': !large, uses: !large, includes: !large },
  };
}

export interface DiagramNode {
  /** The map node's id; `libraries:<repo>` for a collapsed box. */
  id: string;
  kind: DiagramNodeKind;
  label: string;
  /** A second line: what building it makes, or how many it holds. */
  sub: string | null;
  /** The map node, when the box is one. */
  node: MapNode | null;
  /** The ids a collapsed box stands for. */
  members: string[];
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface DiagramEdge {
  id: string;
  from: string;
  to: string;
  kind: EdgeKind;
  inferred: boolean;
  /** How many of the map's edges it draws (collapsed libraries join them). */
  count: number;
  vias: string[];
  path: string;
}

export type LaneKind = 'repository' | 'ci' | 'infrastructure';

export interface DiagramLane {
  id: string;
  kind: LaneKind;
  /** The repository's `full_path`; `null` for the shared lanes (the screen names them). */
  title: string | null;
  synced: boolean;
  y: number;
  h: number;
  nodes: DiagramNode[];
}

export interface Diagram {
  width: number;
  height: number;
  lanes: DiagramLane[];
  nodes: DiagramNode[];
  edges: DiagramEdge[];
  /** Links the filters leave out. */
  hiddenEdges: number;
  large: boolean;
}

export const NODE_W = 200;
export const NODE_H = 48;
const GAP_X = 24;
const GAP_Y = 20;
const PAD = 16;
const HEADER = 36;
export const COLUMNS = 6;

const PART_ORDER: Record<string, number> = { service: 0, app: 1, library: 2, chart: 3, compose: 4, pipeline: 5 };

/** The id of a repository's collapsed libraries. */
export const librariesId = (repo: string) => `libraries:${repo}`;

/**
 * The boxes and links the filters leave, laid out in lanes. Every link of
 * the `focus` part (a map node's id) is drawn whatever its kind; a part's
 * links to its own repository's collapsed libraries are not (the box says
 * there are libraries; opening it shows who uses which).
 */
export function diagram(map: DependencyMap, filters: DiagramFilters, focus: string | null = null): Diagram {
  const width = PAD * 2 + COLUMNS * NODE_W + (COLUMNS - 1) * GAP_X;
  const lanes: DiagramLane[] = [];
  // Where a map node is drawn: its own box, its repository's libraries, or nowhere.
  const drawnAs = new Map<string, string>();
  let y = 0;

  const place = (sections: DiagramNode[][], top: number): number => {
    let row = 0;
    for (const section of sections) {
      if (section.length === 0) continue;
      section.forEach((n, i) => {
        const col = i % COLUMNS;
        const r = row + Math.floor(i / COLUMNS);
        n.x = PAD + col * (NODE_W + GAP_X);
        n.y = top + HEADER + r * (NODE_H + GAP_Y);
      });
      row += Math.ceil(section.length / COLUMNS);
    }
    return row;
  };
  const laneHeight = (rows: number) => HEADER + Math.max(rows, 1) * (NODE_H + GAP_Y) - GAP_Y + PAD;

  const box = (n: MapNode): DiagramNode => ({
    id: n.id,
    kind: n.kind as DiagramNodeKind,
    label: n.name,
    sub: n.built_as ?? (n.stack.length > 0 ? n.stack.join(' · ') : null),
    node: n,
    members: [],
    x: 0,
    y: 0,
    w: NODE_W,
    h: NODE_H,
  });

  for (const repository of map.repositories) {
    const inside = map.nodes
      .filter((n) => n.repo === repository.dir && n.kind !== 'repository')
      .sort((a, b) => (PART_ORDER[a.kind] ?? 9) - (PART_ORDER[b.kind] ?? 9));
    const runs = inside.filter((n) => n.kind === 'service' || n.kind === 'app').map(box);
    const libs = inside.filter((n) => n.kind === 'library');
    let libraries: DiagramNode[] = [];
    if (filters.libraries === 'shown') {
      libraries = libs.map(box);
    } else if (filters.libraries === 'collapsed' && libs.length > 0) {
      const id = librariesId(repository.dir);
      libraries = [
        {
          id,
          kind: 'libraries',
          label: String(libs.length),
          sub: null,
          node: null,
          members: libs.map((n) => n.id),
          x: 0,
          y: 0,
          w: NODE_W,
          h: NODE_H,
        },
      ];
      libs.forEach((n) => drawnAs.set(n.id, id));
    }
    const deployers = filters.deployers
      ? inside.filter((n) => n.kind === 'chart' || n.kind === 'compose' || n.kind === 'pipeline').map(box)
      : [];
    const nodes = [...runs, ...libraries, ...deployers];
    nodes.forEach((n) => drawnAs.set(n.id, n.id));
    const rows = place([runs, libraries, deployers], y);
    const h = laneHeight(rows);
    lanes.push({ id: `lane:${repository.dir}`, kind: 'repository', title: repository.full_path, synced: repository.synced, y, h, nodes });
    y += h + GAP_Y;
  }
  const shared = (kind: 'ci-definition' | 'infrastructure', laneKind: LaneKind, on: boolean) => {
    if (!on) return;
    const nodes = map.nodes.filter((n) => n.kind === kind).map(box);
    if (nodes.length === 0) return;
    nodes.forEach((n) => drawnAs.set(n.id, n.id));
    const rows = place([nodes], y);
    const h = laneHeight(rows);
    lanes.push({ id: `lane:${laneKind}`, kind: laneKind, title: null, synced: true, y, h, nodes });
    y += h + GAP_Y;
  };
  shared('ci-definition', 'ci', filters.ci);
  shared('infrastructure', 'infrastructure', filters.infrastructure);

  const nodes = lanes.flatMap((l) => l.nodes);
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const repoOf = new Map(map.nodes.map((n) => [n.id, n.repo]));
  const focusBox = focus ? (drawnAs.get(focus) ?? null) : null;
  const joined = new Map<string, DiagramEdge>();
  let hiddenEdges = 0;
  for (const e of map.edges) {
    if (e.kind === 'contains') continue;
    const from = drawnAs.get(e.from);
    const to = drawnAs.get(e.to);
    const focused = focusBox !== null && (from === focusBox || to === focusBox);
    if ((!filters.edges[e.kind] && !focused) || !from || !to) {
      hiddenEdges += 1;
      continue;
    }
    if (from === to) continue;
    const ownLibraries = (box: string, other: string) =>
      box.startsWith('libraries:') && box === librariesId(repoOf.get(other) ?? '');
    if (!focused && (ownLibraries(to, e.from) || ownLibraries(from, e.to))) continue;
    const id = `${from}|${to}|${e.kind}`;
    const seen = joined.get(id);
    if (seen) {
      seen.count += 1;
      seen.inferred &&= Boolean(e.inferred);
      if (seen.vias.length < 5) seen.vias.push(e.via);
    } else {
      joined.set(id, { id, from, to, kind: e.kind, inferred: Boolean(e.inferred), count: 1, vias: [e.via], path: '' });
    }
  }
  const edges = [...joined.values()];
  for (const e of edges) {
    const a = byId.get(e.from);
    const b = byId.get(e.to);
    if (a && b) e.path = edgePath(a, b);
  }
  return {
    width,
    height: Math.max(y - GAP_Y, 0),
    lanes,
    nodes,
    edges,
    hiddenEdges,
    large: map.edges.filter((x) => x.kind !== 'contains').length > LARGE_EDGES,
  };
}

/** A curve from box `a` to box `b`: bottom to top when one is under the other, side to side on a row. */
export function edgePath(a: DiagramNode, b: DiagramNode): string {
  const ax = a.x + a.w / 2;
  const bx = b.x + b.w / 2;
  if (Math.abs(a.y - b.y) < NODE_H) {
    // The same row: out of one side, into the other, bowed above the row.
    const right = bx > ax;
    const sx = right ? a.x + a.w : a.x;
    const tx = right ? b.x : b.x + b.w;
    const sy = a.y + a.h / 2;
    const ty = b.y + b.h / 2;
    const bow = Math.min(40, Math.abs(tx - sx) / 3 + 8);
    return `M ${sx} ${sy} C ${sx} ${sy - bow} ${tx} ${ty - bow} ${tx} ${ty}`;
  }
  const down = b.y > a.y;
  const sy = down ? a.y + a.h : a.y;
  const ty = down ? b.y : b.y + b.h;
  const mid = (ty - sy) / 2;
  return `M ${ax} ${sy} C ${ax} ${sy + mid} ${bx} ${ty - mid} ${bx} ${ty}`;
}

/** The boxes and links one link away from `id`: what to keep bright with it. */
export function around(d: Diagram, id: string | null): { nodes: Set<string>; edges: Set<string> } {
  const nodes = new Set<string>();
  const edges = new Set<string>();
  if (!id) return { nodes, edges };
  nodes.add(id);
  for (const e of d.edges) {
    if (e.from === id || e.to === id) {
      edges.add(e.id);
      nodes.add(e.from);
      nodes.add(e.to);
    }
  }
  return { nodes, edges };
}

/** The box a map node is drawn in: its own, or its repository's libraries. */
export function boxOf(d: Diagram, id: string | null): string | null {
  if (!id) return null;
  if (d.nodes.some((n) => n.id === id)) return id;
  return d.nodes.find((n) => n.members.includes(id))?.id ?? null;
}
