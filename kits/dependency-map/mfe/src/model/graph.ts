/**
 * The dependency map as an architecture diagram: one lane per repository,
 * then a lane for the shared CI definitions and one for the infrastructure;
 * in a repository's lane what runs (services and apps), its utilities and
 * libraries (each collapsed into one box by default) and what builds and
 * deploys them (its compose files collapsed too). In the shared CI lane the
 * definitions that build, release or deploy stand alone and the checks
 * (scanners, linters, tests, review bots) share one box. A part shows how
 * much infrastructure it uses, an infrastructure box how many parts use
 * it, so neither floats when the `uses` links are not drawn. Links are routed square
 * through the gutters between boxes, never across one. Pure: the filters in,
 * boxes with their places and links with their paths out, so the layout is
 * tested without a browser.
 */

import type { DependencyMap, EdgeKind, MapNode, NodeKind } from '../api/types';

/** The links the diagram draws (a repository containing its parts is its lane). */
export const DIAGRAM_EDGE_KINDS: readonly EdgeKind[] = ['calls', 'depends-on', 'deployed-by', 'uses', 'includes'];

/** The kinds of box, for the legend, in its order. */
export const DIAGRAM_NODE_KINDS: readonly DiagramNodeKind[] = [
  'service',
  'app',
  'utilities',
  'library',
  'libraries',
  'chart',
  'pipeline',
  'compose',
  'composes',
  'ci-definition',
  'checks',
  'infrastructure',
];

/** The boxes that stand for several parts of a repository. */
export type GroupKind = 'libraries' | 'utilities' | 'composes' | 'checks';

/** A box: one of the map's nodes, or several of a repository's parts collapsed into one. */
export type DiagramNodeKind = Exclude<NodeKind, 'repository'> | GroupKind;

export type LibrariesMode = 'collapsed' | 'shown' | 'hidden';

export interface DiagramFilters {
  libraries: LibrariesMode;
  /** One-off programs (no image, no deployer, nothing calls them) in one box a repository. */
  collapseUtilities: boolean;
  /** A repository's compose files in one box. */
  collapseComposes: boolean;
  /** The shared CI definitions that only check (scan, lint, test, review) in one box. */
  collapseChecks: boolean;
  /** Charts, pipelines and compose files. */
  deployers: boolean;
  ci: boolean;
  infrastructure: boolean;
  edges: Record<EdgeKind, boolean>;
}

/** Over this many links the map is large: the defaults draw fewer kinds. */
export const LARGE_EDGES = 250;

/**
 * What the diagram shows first: libraries, utilities and compose files
 * collapsed; on a large map only the calls and dependencies (a selected part
 * still shows all its links).
 */
export function defaultFilters(map: DependencyMap): DiagramFilters {
  const links = map.edges.filter((e) => e.kind !== 'contains').length;
  const large = links > LARGE_EDGES;
  return {
    libraries: 'collapsed',
    collapseUtilities: true,
    collapseComposes: true,
    collapseChecks: true,
    deployers: true,
    ci: true,
    infrastructure: true,
    edges: { contains: false, calls: true, 'depends-on': true, 'deployed-by': !large, uses: !large, includes: !large },
  };
}

export interface DiagramNode {
  /** The map node's id; `<group>:<repo>` for a collapsed box. */
  id: string;
  kind: DiagramNodeKind;
  /** What the box says: the name without its package scope, or how many a collapsed box holds. */
  label: string;
  /** A second line: what building it makes, in short. */
  sub: string | null;
  /** The whole name and what building it makes, for the tooltip. */
  title: string;
  /** The map node, when the box is one. */
  node: MapNode | null;
  /** The ids a collapsed box stands for. */
  members: string[];
  /** The infrastructure what it stands for uses, by name. */
  uses: string[];
  /** For an infrastructure box: how many parts use it. */
  usedBy: number;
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
  /** How many of the map's edges it draws (collapsed boxes join them). */
  count: number;
  vias: string[];
  /** Square, through the gutters: `M`, then `H` and `V` only. */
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
export const GAP_X = 40;
export const GAP_Y = 32;
const PAD = 24;
const HEADER = 52;
export const COLUMNS = 6;

const PART_ORDER: Record<string, number> = { service: 0, app: 1, library: 2, chart: 3, pipeline: 4, compose: 5 };

/** The id of a repository's collapsed box of a kind. */
export const groupId = (group: GroupKind, repo: string) => `${group}:${repo}`;
/** The id of a repository's collapsed libraries. */
export const librariesId = (repo: string) => groupId('libraries', repo);

/** A package's name without its scope: `shop-front` of `@acme/shop-front`. */
export function shortName(name: string): string {
  const m = /^@[^/]+\/(.+)$/.exec(name);
  return m ? m[1] : name;
}

/** At most `n` characters, cut in the middle so the end stays (an image's tag, a file's name). */
export function ellipsize(s: string, n: number): string {
  if (s.length <= n) return s;
  const tail = Math.max(4, Math.floor((n - 1) * 0.4));
  return `${s.slice(0, n - 1 - tail)}…${s.slice(s.length - tail)}`;
}

/** What building it makes, in a few words: `image orders-api`, `static web bundle · Vite`. */
export function shortBuilt(builtAs: string): string {
  const image = /^container image `([^`]+)`/.exec(builtAs);
  if (image) return `image ${image[1]}`;
  const tool = /^([^(]+?) \(([^:)]+):/.exec(builtAs);
  if (tool) return `${tool[1]} · ${tool[2]}`;
  return builtAs.split(' (')[0];
}

/** A one-off program: an app with no image, nothing deploying it and nothing calling it. */
export function isUtility(map: DependencyMap, n: MapNode): boolean {
  if (n.kind !== 'app') return false;
  if ((n.built_as ?? '').startsWith('static web bundle')) return false;
  return !map.edges.some((e) => (e.from === n.id && e.kind === 'deployed-by') || (e.to === n.id && e.kind === 'calls'));
}

const CHECK_WORDS = /scan|lint|sbom|test|review|check|validat|analy|coverage|policy|gate|audit|secret|sonar|semgrep|trivy|syft|trufflehog|mr[-_]|cache/i;
const DELIVERY_WORDS = /deploy|publish|release|promot|deliver|build|push|rollout/i;

/**
 * A shared CI definition that builds, releases or deploys something: a part
 * or chart is deployed by it, or failing that its name says so (and does not
 * say it only checks). The rest are checks.
 */
export function delivers(map: DependencyMap, n: MapNode): boolean {
  if (n.kind !== 'ci-definition') return false;
  if (map.edges.some((e) => e.to === n.id && e.kind === 'deployed-by')) return true;
  const name = n.name.split(/[/:]/).pop() ?? n.name;
  return DELIVERY_WORDS.test(name) && !CHECK_WORDS.test(name);
}

/** The boxes and links the filters leave, laid out in lanes and routed. */
export function diagram(map: DependencyMap, filters: DiagramFilters, focus: string | null = null): Diagram {
  const width = PAD * 2 + COLUMNS * NODE_W + (COLUMNS - 1) * GAP_X;
  const lanes: DiagramLane[] = [];
  // Where a map node is drawn: its own box, its repository's collapsed box, or nowhere.
  const drawnAs = new Map<string, string>();
  let y = 0;

  const place = (sections: DiagramNode[][], top: number): number => {
    let row = 0;
    for (const section of sections) {
      if (section.length === 0) continue;
      section.forEach((n, i) => {
        n.x = PAD + (i % COLUMNS) * (NODE_W + GAP_X);
        n.y = top + HEADER + (row + Math.floor(i / COLUMNS)) * (NODE_H + GAP_Y);
      });
      row += Math.ceil(section.length / COLUMNS);
    }
    return row;
  };
  const laneHeight = (rows: number) => HEADER + Math.max(rows, 1) * (NODE_H + GAP_Y) - GAP_Y + PAD;

  const box = (n: MapNode): DiagramNode => ({
    id: n.id,
    kind: n.kind as DiagramNodeKind,
    label: shortName(n.name),
    sub: n.built_as ? shortBuilt(n.built_as) : n.stack.length > 0 ? n.stack.join(' · ') : null,
    title: n.built_as ? `${n.name} · ${n.built_as}` : n.name,
    node: n,
    members: [],
    uses: [],
    usedBy: 0,
    x: 0,
    y: 0,
    w: NODE_W,
    h: NODE_H,
  });
  const group = (kind: GroupKind, repo: string, members: MapNode[]): DiagramNode => {
    const id = groupId(kind, repo);
    members.forEach((n) => drawnAs.set(n.id, id));
    return {
      id,
      kind,
      label: String(members.length),
      sub: null,
      title: members.map((n) => n.name).join(', '),
      node: null,
      members: members.map((n) => n.id),
      uses: [],
      usedBy: 0,
      x: 0,
      y: 0,
      w: NODE_W,
      h: NODE_H,
    };
  };

  for (const repository of map.repositories) {
    const inside = map.nodes
      .filter((n) => n.repo === repository.dir && n.kind !== 'repository')
      .sort((a, b) => (PART_ORDER[a.kind] ?? 9) - (PART_ORDER[b.kind] ?? 9));
    const apps = inside.filter((n) => n.kind === 'service' || n.kind === 'app');
    const utilities = filters.collapseUtilities ? apps.filter((n) => isUtility(map, n)) : [];
    const runs = (utilities.length >= 2 ? apps.filter((n) => !utilities.includes(n)) : apps).map(box);
    if (utilities.length >= 2) runs.push(group('utilities', repository.dir, utilities));
    const libs = inside.filter((n) => n.kind === 'library');
    const libraries =
      filters.libraries === 'shown'
        ? libs.map(box)
        : filters.libraries === 'collapsed' && libs.length > 0
          ? [group('libraries', repository.dir, libs)]
          : [];
    let deployers: DiagramNode[] = [];
    if (filters.deployers) {
      const composes = inside.filter((n) => n.kind === 'compose');
      const others = inside.filter((n) => n.kind === 'chart' || n.kind === 'pipeline').map(box);
      deployers =
        filters.collapseComposes && composes.length >= 2
          ? [...others, group('composes', repository.dir, composes)]
          : [...others, ...composes.map(box)];
    }
    const nodes = [...runs, ...libraries, ...deployers];
    nodes.filter((n) => n.node).forEach((n) => drawnAs.set(n.id, n.id));
    const rows = place([runs, libraries, deployers], y);
    const h = laneHeight(rows);
    lanes.push({ id: `lane:${repository.dir}`, kind: 'repository', title: repository.full_path, synced: repository.synced, y, h, nodes });
    y += h + GAP_Y;
  }
  const shared = (kind: 'ci-definition' | 'infrastructure', laneKind: LaneKind, on: boolean) => {
    if (!on) return;
    const all = map.nodes.filter((n) => n.kind === kind);
    if (all.length === 0) return;
    const checks = kind === 'ci-definition' && filters.collapseChecks ? all.filter((n) => !delivers(map, n)) : [];
    const nodes = (checks.length >= 2 ? all.filter((n) => !checks.includes(n)) : all).map(box);
    nodes.forEach((n) => drawnAs.set(n.id, n.id));
    if (checks.length >= 2) nodes.push(group('checks', laneKind, checks));
    const rows = place([nodes], y);
    const h = laneHeight(rows);
    lanes.push({ id: `lane:${laneKind}`, kind: laneKind, title: null, synced: true, y, h, nodes });
    y += h + GAP_Y;
  };
  shared('ci-definition', 'ci', filters.ci);
  shared('infrastructure', 'infrastructure', filters.infrastructure);

  const nodes = lanes.flatMap((l) => l.nodes);
  const byId = new Map(nodes.map((n) => [n.id, n]));
  // What each box uses, and how many parts use each piece of infrastructure, links drawn or not.
  const infraName = new Map(map.nodes.filter((n) => n.kind === 'infrastructure').map((n) => [n.id, n.name]));
  const users = new Map<string, Set<string>>();
  for (const e of map.edges) {
    const name = e.kind === 'uses' ? infraName.get(e.to) : undefined;
    if (!name) continue;
    const at = byId.get(drawnAs.get(e.from) ?? '');
    if (at && !at.uses.includes(name)) at.uses.push(name);
    users.set(e.to, (users.get(e.to) ?? new Set()).add(e.from));
  }
  for (const n of nodes) {
    n.uses.sort();
    if (n.kind === 'infrastructure') n.usedBy = users.get(n.id)?.size ?? 0;
  }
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
    // Inside a repository, what depends on what is drawn for the selected part only.
    const a = repoOf.get(e.from) ?? '';
    if (!focused && e.kind === 'depends-on' && a !== '' && a === repoOf.get(e.to)) continue;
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
  route(edges, byId);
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

/** A spread of `i` within a gutter: 0, then ±step, ±2·step, ... */
const spread = (i: number, step: number, max: number) => {
  const k = Math.ceil(i / 2) * (i % 2 === 0 ? 1 : -1);
  return Math.max(-max, Math.min(max, k * step));
};

/**
 * Each link square, through the gutters: out of the side of its box facing
 * the other (bottom or top), along the row's gutter to the column gutter
 * beside the other box, along it to the other's row gutter, and in. Ports
 * are spread along a box's side, and links sharing a gutter are offset.
 */
function route(edges: DiagramEdge[], byId: Map<string, DiagramNode>) {
  type End = { edge: DiagramEdge; at: 'from' | 'to'; other: DiagramNode };
  const sides = new Map<string, End[]>();
  // Below: out of the bottom; above or on the same row: out of the top.
  const sideOf = (n: DiagramNode, other: DiagramNode) => `${n.id}|${other.y > n.y + 1 ? 'bottom' : 'top'}`;
  for (const e of edges) {
    const a = byId.get(e.from);
    const b = byId.get(e.to);
    if (!a || !b) continue;
    for (const [n, other, at] of [
      [a, b, 'from'],
      [b, a, 'to'],
    ] as const) {
      const key = sideOf(n, other);
      const list = sides.get(key) ?? [];
      list.push({ edge: e, at, other });
      sides.set(key, list);
    }
  }
  const port = new Map<string, number>();
  for (const [key, list] of sides) {
    const n = byId.get(key.split('|')[0]);
    if (!n) continue;
    list.sort((p, q) => p.other.x - q.other.x || p.other.y - q.other.y);
    list.forEach((end, i) => port.set(`${end.edge.id}|${end.at}`, n.x + (n.w * (i + 1)) / (list.length + 1)));
  }
  edges.forEach((e, i) => {
    const a = byId.get(e.from);
    const b = byId.get(e.to);
    if (!a || !b) return;
    const ax = Math.round(port.get(`${e.id}|from`) ?? a.x + a.w / 2);
    const bx = Math.round(port.get(`${e.id}|to`) ?? b.x + b.w / 2);
    const lane = spread(i % 9, 3, (GAP_Y - 8) / 2);
    const chan = spread(i % 11, 3, (GAP_X - 8) / 2);
    if (Math.abs(a.y - b.y) <= 1) {
      // The same row: up into the gutter above it, across, and down.
      const gy = a.y - GAP_Y / 2 + lane / 2;
      e.path = `M ${ax} ${a.y} V ${gy} H ${bx} V ${b.y}`;
      return;
    }
    const down = b.y > a.y;
    const sy = down ? a.y + a.h : a.y;
    const ty = down ? b.y : b.y + b.h;
    const g1 = (down ? sy + GAP_Y / 2 : sy - GAP_Y / 2) + lane;
    const g2 = (down ? ty - GAP_Y / 2 : ty + GAP_Y / 2) + lane;
    if (Math.abs(g1 - g2) < GAP_Y) {
      // Next rows: one gutter between them.
      e.path = `M ${ax} ${sy} V ${g1} H ${bx} V ${ty}`;
      return;
    }
    // The column gutter beside the other box, on the side the link comes from.
    // The first column's left gutter is the lane's margin: take the right one there.
    const left = b.x - GAP_X / 2;
    const right = b.x + b.w + GAP_X / 2;
    const side = a.x + a.w / 2 <= b.x + b.w / 2 && b.x > PAD ? left : right;
    const cx = Math.round(side + chan);
    e.path = `M ${ax} ${sy} V ${g1} H ${cx} V ${g2} H ${bx} V ${ty}`;
  });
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

/** The box a map node is drawn in: its own, or its repository's collapsed box. */
export function boxOf(d: Diagram, id: string | null): string | null {
  if (!id) return null;
  if (d.nodes.some((n) => n.id === id)) return id;
  return d.nodes.find((n) => n.members.includes(id))?.id ?? null;
}

/** The segments of a square path: `[x1, y1, x2, y2]` each. */
export function segments(path: string): [number, number, number, number][] {
  const tokens = path.trim().split(/\s+/);
  const out: [number, number, number, number][] = [];
  let x = 0;
  let y = 0;
  for (let i = 0; i < tokens.length; ) {
    const c = tokens[i];
    if (c === 'M') {
      x = Number(tokens[i + 1]);
      y = Number(tokens[i + 2]);
      i += 3;
    } else if (c === 'H') {
      const nx = Number(tokens[i + 1]);
      out.push([x, y, nx, y]);
      x = nx;
      i += 2;
    } else if (c === 'V') {
      const ny = Number(tokens[i + 1]);
      out.push([x, y, x, ny]);
      y = ny;
      i += 2;
    } else {
      i += 1;
    }
  }
  return out;
}
