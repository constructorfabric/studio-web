/**
 * The dependency map, arranged for the screen: per repository, its parts and
 * what deploys them; per node, what it is related to and how. Pure, so it is
 * tested without a backend.
 */

import type { DependencyMap, MapEdge, MapFile, MapNode, MapRepository, NodeKind } from '../api/types';

/** The kinds a repository's parts come in, in the order they are shown. */
export const PART_KINDS: readonly NodeKind[] = ['service', 'app', 'library'];
/** The kinds that build and deploy the parts. */
export const DEPLOYER_KINDS: readonly NodeKind[] = ['chart', 'pipeline', 'compose'];

export interface RepositorySection {
  repository: MapRepository;
  /** The repository's own node: its stack, description and facts. */
  node: MapNode | undefined;
  /** Services and apps: what runs. */
  runs: MapNode[];
  libraries: MapNode[];
  /** Charts, pipelines and compose files. */
  deployers: MapNode[];
}

/** What the project's pipelines take from elsewhere, and what its parts run on. */
export interface SharedSection {
  ci: MapNode[];
  infrastructure: MapNode[];
}

/** The project-wide nodes: shared CI definitions and infrastructure. */
export function shared(map: DependencyMap): SharedSection {
  return {
    ci: map.nodes.filter((n) => n.kind === 'ci-definition'),
    infrastructure: map.nodes.filter((n) => n.kind === 'infrastructure'),
  };
}

/** Each repository in the project's order, with what was found in it. */
export function sections(map: DependencyMap): RepositorySection[] {
  return map.repositories.map((repository) => {
    const inside = map.nodes.filter((n) => n.repo === repository.dir);
    return {
      repository,
      node: inside.find((n) => n.kind === 'repository'),
      runs: inside.filter((n) => n.kind === 'service' || n.kind === 'app'),
      libraries: inside.filter((n) => n.kind === 'library'),
      deployers: inside.filter((n) => DEPLOYER_KINDS.includes(n.kind)),
    };
  });
}

/** Another node at the end of an edge, and what the edge was read from. */
export interface Related {
  node: MapNode;
  via: string;
}

export interface Relations {
  dependsOn: Related[];
  usedBy: Related[];
  deployedBy: Related[];
  deploys: Related[];
  /** The infrastructure it needs (`uses`, from it). */
  uses: Related[];
  /** The parts that need it (`uses`, to it). */
  neededBy: Related[];
  /** The shared CI definitions a pipeline includes. */
  includes: Related[];
  /** The pipelines that include a shared CI definition. */
  includedBy: Related[];
  /** The services whose APIs it calls. */
  calls: Related[];
  /** What calls its APIs. */
  calledBy: Related[];
}

/**
 * What node `id` depends on, what depends on it, what deploys it, what it
 * deploys, the infrastructure it needs (or the parts that need it), the
 * shared CI definitions it includes (or the pipelines that include it) and
 * the services it calls (or what calls it).
 */
export function relations(map: DependencyMap, id: string): Relations {
  const byId = new Map(map.nodes.map((n) => [n.id, n]));
  const out: Relations = {
    dependsOn: [],
    usedBy: [],
    deployedBy: [],
    deploys: [],
    uses: [],
    neededBy: [],
    includes: [],
    includedBy: [],
    calls: [],
    calledBy: [],
  };
  const push = (list: Related[], otherId: string, edge: MapEdge) => {
    const node = byId.get(otherId);
    if (node) list.push({ node, via: edge.via });
  };
  for (const e of map.edges) {
    if (e.kind === 'depends-on') {
      if (e.from === id) push(out.dependsOn, e.to, e);
      if (e.to === id) push(out.usedBy, e.from, e);
    } else if (e.kind === 'deployed-by') {
      if (e.from === id) push(out.deployedBy, e.to, e);
      if (e.to === id) push(out.deploys, e.from, e);
    } else if (e.kind === 'uses') {
      if (e.from === id) push(out.uses, e.to, e);
      if (e.to === id) push(out.neededBy, e.from, e);
    } else if (e.kind === 'includes') {
      if (e.from === id) push(out.includes, e.to, e);
      if (e.to === id) push(out.includedBy, e.from, e);
    } else if (e.kind === 'calls') {
      if (e.from === id) push(out.calls, e.to, e);
      if (e.to === id) push(out.calledBy, e.from, e);
    }
  }
  return out;
}

/** The nodes one edge (other than `contains`) away from `id`: what to highlight with it. */
export function neighbours(map: DependencyMap, id: string | null): Set<string> {
  const out = new Set<string>();
  if (!id) return out;
  for (const e of map.edges) {
    if (e.kind === 'contains') continue;
    if (e.from === id) out.add(e.to);
    if (e.to === id) out.add(e.from);
  }
  return out;
}

/** How many nodes of each kind the map has. */
export function counts(map: DependencyMap): Partial<Record<NodeKind, number>> {
  const out: Partial<Record<NodeKind, number>> = {};
  for (const n of map.nodes) out[n.kind] = (out[n.kind] ?? 0) + 1;
  return out;
}

/** A file as one line: `repo › path`. */
export function fileText(file: MapFile): string {
  return `${file.repo} › ${file.path}`;
}

/** Where a node is in its repository, as a line: its directory, or the root; a project-wide node, its path. */
export function placeText(node: MapNode): string {
  if (!node.repo) return node.path;
  return node.path ? `${node.repo}/${node.path}` : node.repo;
}

/** The repositories the map could not read yet. */
export function unsynced(map: DependencyMap): MapRepository[] {
  return map.repositories.filter((r) => !r.synced);
}
