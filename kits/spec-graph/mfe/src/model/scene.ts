/**
 * What Spec graph › Graph draws: the project's graph with its findings on it. One picture for
 * everything: documents, the sections findings cite, requirements, design elements, decisions, and
 * every finding, a rule's and a model's alike. The depth and the filters then say how much of it
 * is seen; a chosen node lights up with what it is linked to.
 */

import type { DocumentFindings, FactDot, Finding, Picture, PictureEdge, PictureNode, SharedConcept } from '../api/types';
import { foldSections, foldedKey } from './collapse';
import { FAMILIES, familyOf, ruleOf } from './picture';

/** A finding's key here: `finding:<fingerprint>`, whatever run stored it. */
export const findingKey = (fingerprint: string) => `finding:${fingerprint}`;

/** The fingerprint of a finding's key (the graph's own is `finding:<fingerprint>:<run>`). */
export const fingerprintOf = (key: string) => (key.startsWith('finding:') ? (key.split(':')[1] ?? null) : null);

/** A stored finding with the document it is in, by fingerprint. */
export type Known = Map<string, { path: string | null; finding: Finding }>;

export function known(...lists: DocumentFindings[][]): Known {
  const out: Known = new Map();
  for (const d of lists.flat()) for (const f of d.findings) out.set(f.id, { path: d.path, finding: f });
  return out;
}

/**
 * The picture of a project's graph: each finding once, and the sections folded into their documents
 * but for those a finding cites (`allSections`: none is folded).
 */
export function sceneOf(p: Picture, allSections = false): Picture {
  const nodes = new Map<string, PictureNode>();
  const same = (key: string) => {
    const fp = fingerprintOf(key);
    return fp ? findingKey(fp) : key;
  };
  for (const n of p.nodes) {
    const key = same(n.key);
    if (!nodes.has(key)) nodes.set(key, { ...n, key });
  }
  const seen = new Set<string>();
  const edges: PictureEdge[] = [];
  const cited = new Set<string>();
  for (const e of p.edges) {
    const from = same(e.from);
    const id = `${from}|${e.type}|${e.to}`;
    if (seen.has(id)) continue;
    seen.add(id);
    edges.push({ ...e, from });
    if (e.type === 'finding_cites' && e.to.startsWith('sec:')) cited.add(e.to);
  }
  const whole = { ...p, nodes: [...nodes.values()], edges };
  return allSections ? whole : foldSections(whole, cited);
}

/** The picture with concepts on it, each linked to the documents that state something of it. */
export function withConcepts(p: Picture, concepts: SharedConcept[]): Picture {
  const has = new Set(p.nodes.map((n) => n.key));
  const nodes = [...p.nodes];
  const edges = [...p.edges];
  for (const c of concepts) {
    const documents = c.documents.map((path) => `doc:${path}`).filter((k) => has.has(k));
    if (!documents.length || has.has(c.key)) continue;
    nodes.push({ key: c.key, type: 'concept', name: c.name });
    for (const to of documents) edges.push({ from: c.key, to, type: 'about', kind: 'static' });
  }
  return { ...p, nodes, edges };
}

/**
 * The picture with facts on it, each linked to where it is stated (`stated_in`) and to the concept
 * it is about (`about`), when that is drawn. A concept is then linked to its documents through them.
 */
export function withFacts(p: Picture, facts: FactDot[]): Picture {
  const has = new Set(p.nodes.map((n) => n.key));
  const nodes = [...p.nodes];
  const edges = p.edges.filter((e) => !(e.type === 'about' && e.from.startsWith('concept:')));
  for (const f of facts) {
    const place = [f.section, `doc:${f.path}`].find((k) => k && has.has(k));
    if (!place || has.has(f.key)) continue;
    const says = `${f.subject} · ${f.aspect}: ${f.value}`;
    nodes.push({ key: f.key, type: 'fact', name: says.length > 90 ? `${says.slice(0, 89)}…` : says, path: f.path, line: f.line ?? undefined });
    edges.push({ from: f.key, to: place, type: 'stated_in', kind: 'static' });
    if (has.has(f.concept)) edges.push({ from: f.key, to: f.concept, type: 'about', kind: 'static' });
  }
  return { ...p, nodes, edges };
}

/** Where a node is on the picture: itself, or the document its section is folded into. */
export function onPicture(p: Picture, key: string): string | null {
  const has = (k: string) => p.nodes.some((n) => n.key === k);
  if (has(key)) return key;
  const folded = foldedKey(key);
  return has(folded) ? folded : null;
}

/** The nodes up to `depth` steps from those given, themselves among them. */
export function within(p: Picture, from: string[], depth: number): Set<string> {
  const next = new Map<string, string[]>();
  const link = (a: string, b: string) => next.set(a, [...(next.get(a) ?? []), b]);
  for (const e of p.edges) {
    link(e.from, e.to);
    link(e.to, e.from);
  }
  const reached = new Set(from);
  let edge = from;
  for (let i = 0; i < depth; i += 1) {
    const further = edge.flatMap((k) => next.get(k) ?? []).filter((k) => !reached.has(k));
    edge = [...new Set(further)];
    edge.forEach((k) => reached.add(k));
  }
  return reached;
}

/** The part of the picture up to `depth` steps from a node. */
export function around(p: Picture, centre: string, depth: number): Picture {
  const reached = within(p, [centre], depth);
  return {
    ...p,
    key: centre,
    depth,
    nodes: p.nodes.filter((n) => reached.has(n.key)),
    edges: p.edges.filter((e) => reached.has(e.from) && reached.has(e.to)),
  };
}

/** Who finds it: the rules, the same each time, or a model. */
export type By = 'rules' | 'model';
export const byOf = (f: Finding): By => (!f.source || f.source === 'deterministic' ? 'rules' : 'model');

/**
 * What the filters switch a node by: its type (`type:document`), and for a finding also its kind
 * (`kind:rules:links`), who found it (`by:rules`) and its gate (`gate:block`), or `dismissed` alone.
 */
export function tagsOf(n: { key: string; type: string; name?: string | null }, found: Known): string[] {
  const fp = fingerprintOf(n.key);
  if (!fp) return [`type:${n.type}`];
  const finding = found.get(fp)?.finding;
  // one no longer stored, or not read yet: by the rule its name begins with
  if (!finding) return ['type:finding', `kind:rules:${familyOf(ruleOf(n.name ?? ''))}`, 'by:rules'];
  if (finding.decision?.decision === 'dismissed') return ['dismissed'];
  return ['type:finding', `kind:${byOf(finding)}:${familyOf(finding.rule)}`, `by:${byOf(finding)}`, `gate:${finding.gate}`];
}

export interface Switch {
  tag: string;
  count: number;
}

/** The switches a picture has: the node types, and of the findings the gates and the kinds by who finds them. */
export function switchesOf(p: Picture, found: Known) {
  const counts = new Map<string, number>();
  for (const n of p.nodes) for (const t of tagsOf(n, found)) counts.set(t, (counts.get(t) ?? 0) + 1);
  const of = (tag: string): Switch[] => (counts.has(tag) ? [{ tag, count: counts.get(tag) ?? 0 }] : []);
  const types = [...counts.keys()].filter((t) => t.startsWith('type:') && t !== 'type:finding').sort();
  const kinds = (by: By) => FAMILIES.flatMap((f) => of(`kind:${by}:${f.key}`));
  return {
    types: types.flatMap(of),
    findings: of('type:finding'),
    gates: [...of('gate:block'), ...of('gate:advise')],
    by: [...of('by:rules'), ...of('by:model')],
    rules: kinds('rules'),
    model: kinds('model'),
    dismissed: of('dismissed'),
  };
}

/** The nodes the filters hide. `problemsOnly`: also those no finding shown is linked to. */
export function hiddenOf(p: Picture, found: Known, off: ReadonlySet<string>, problemsOnly = false): Set<string> {
  const hidden = new Set(p.nodes.filter((n) => tagsOf(n, found).some((t) => off.has(t))).map((n) => n.key));
  if (!problemsOnly) return hidden;
  const touched = new Set<string>();
  for (const e of p.edges)
    if (e.type === 'finding_cites' && !hidden.has(e.from)) {
      touched.add(e.to);
      touched.add(foldedKey(e.to));
    }
  for (const n of p.nodes) if (!fingerprintOf(n.key) && !touched.has(n.key)) hidden.add(n.key);
  return hidden;
}
