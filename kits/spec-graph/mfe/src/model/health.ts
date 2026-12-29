/**
 * A node's health on Spec graph › Graph › Neighbours: the stored findings that sit on it, what its
 * links say about it (nothing points here, a decision addresses no requirement, a requirement
 * nothing realizes), and which of its edges carry meaning, so those come first and the table of
 * contents (a document's sections) folds away.
 */

import type { DocumentFindings, Finding, Neighbors, Picture, Stated } from '../api/types';
import { familyOf } from './picture';

export interface Placed {
  path: string | null;
  finding: Finding;
  /** The finding's own passage is on the node; false when the node is only cited (the problem is elsewhere). */
  own: boolean;
  /** The sections the finding cites, as graph keys (its own passage first). */
  sections: string[];
}

/** Each place a finding cites: its own passage and the related ones, as (file, section anchor). */
const placesOf = (path: string | null, f: Finding) => [
  { path, section: f.anchor.section },
  ...f.related.map((r) => ({ path: r.path, section: r.anchor.section })),
];

const sectionOf = (key: string) => {
  const [path, section] = key.slice(4).split('#');
  return { path, section: section ?? null };
};

/**
 * The stored findings on a node: a document's on any passage of it, a section's citing it, a spec
 * item's on the sections it is defined in. Each finding once.
 */
export function findingsOn(key: string, neighbors: Neighbors | null, stored: DocumentFindings[]): Placed[] {
  let hits: (p: { path: string | null; section: string | null }) => boolean;
  if (key.startsWith('doc:')) {
    const file = key.slice(4);
    hits = (p) => p.path === file;
  } else if (key.startsWith('code:')) {
    const file = key.slice(5);
    hits = (p) => p.path === file;
  } else {
    const sections = (key.startsWith('sec:') ? [key] : (neighbors?.out.defined_in ?? [])).map(sectionOf);
    if (!sections.length) return [];
    hits = (p) => sections.some((s) => s.path === p.path && s.section === p.section);
  }
  const out: Placed[] = [];
  const seen = new Set<string>();
  for (const d of stored)
    for (const f of d.findings)
      if (!seen.has(f.id) && placesOf(d.path, f).some(hits)) {
        seen.add(f.id);
        const places = placesOf(d.path, f);
        const sections = places.filter((x) => x.path && x.section).map((x) => `sec:${x.path}#${x.section}`);
        out.push({ path: d.path, finding: f, own: hits(places[0]), sections: [...new Set(sections)] });
      }
  // its own problems first, blocking first, then by place
  return out.sort(
    (a, b) =>
      Number(b.own) - Number(a.own) ||
      (a.finding.gate === 'block' ? 0 : 1) - (b.finding.gate === 'block' ? 0 : 1) ||
      (a.finding.anchor.line_start ?? 0) - (b.finding.anchor.line_start ?? 0),
  );
}

/**
 * The contradictions that cite a passage one of these facts is quoted from. Other findings on the
 * same lines (a broken link, a missing heading) say nothing of what the facts are about.
 */
export function contradictionsOf(facts: Stated[], stored: DocumentFindings[]): Placed[] {
  const quoted = (path: string | null, from: number | null, to: number | null) =>
    from !== null &&
    facts.some((f) => f.path === path && f.line != null && f.line <= (to ?? from) && from <= (f.line_end ?? f.line));
  return stored.flatMap((d) =>
    d.findings
      .filter((f) => familyOf(f.rule) === 'contradiction')
      .filter((f) => [{ path: d.path, anchor: f.anchor }, ...f.related].some((p) => quoted(p.path, p.anchor.line_start, p.anchor.line_end)))
      .map((finding) => ({ path: d.path, finding, own: true, sections: [] })),
  );
}

/** Facts by the document that states them, in the order they come. */
export function byDocument(facts: Stated[]): [string, Stated[]][] {
  const out = new Map<string, Stated[]>();
  for (const f of facts) out.set(f.path, [...(out.get(f.path) ?? []), f]);
  return [...out];
}

/** The edges that say what a node means, drawn first and stronger; the rest are structure. */
export const MEANING = [
  'judged_realizes',
  'defines',
  'realizes',
  'addresses',
  'materialized_by',
  'supersedes',
  'covers',
  'specifies',
  'implemented_by',
  'references',
  'relates_to',
  'involves',
  'depends_on',
];
const STRUCTURE = ['links_to', 'defined_in', 'mentions', 'has_step', 'stated_in', 'names', 'about', 'finding_cites'];

/** Where an edge type sorts on the map: meaning first, in MEANING's order; a document's sections last. */
export function edgeRank(edge: string): number {
  const m = MEANING.indexOf(edge);
  if (m >= 0) return m;
  const s = STRUCTURE.indexOf(edge);
  if (s >= 0) return MEANING.length + s;
  return edge === 'has_section' ? 1000 : 900;
}

export const meaningful = (edge: string) => MEANING.includes(edge);

/** The distinct neighbours over some edge types in one direction, judges' conclusions included. */
export function linked(n: Neighbors, direction: 'in' | 'out', edges: string[]): number {
  const keys = new Set<string>();
  const side = direction === 'in' ? n.in : n.out;
  for (const e of edges) for (const k of side[e] ?? []) keys.add(k);
  for (const j of n.judged) {
    if (!edges.includes(j.edge)) continue;
    // a judged edge names its far end; the near one is this node (or left out)
    const other = direction === 'in' ? j.from : j.to;
    if (other === n.key) continue;
    if (other) keys.add(other);
  }
  return keys.size;
}

export interface Signal {
  /** `warn`: a gap worth a look; `info`: a fact about the node's links. */
  tone: 'warn' | 'info';
  /** The i18n key of the sentence. */
  text: string;
  count?: number;
}

/**
 * What a node's links say about it, by its type. `inbound` is how many places outside a document
 * link into its sections (a document only: its own links_to count is added); null when unknown,
 * and then a document none links to directly is not said to be unlinked.
 */
export function signals(type: string | null | undefined, n: Neighbors, inbound: number | null = 0): Signal[] {
  const out: Signal[] = [];
  const count = (direction: 'in' | 'out', ...edges: string[]) => linked(n, direction, edges);
  const say = (tone: Signal['tone'], text: string, c?: number) => out.push({ tone, text, count: c });
  switch (type) {
    case 'document': {
      const refs = count('in', 'links_to') + (inbound ?? 0);
      if (refs === 0) {
        if (inbound !== null) say('warn', 'health_doc_unlinked');
      } else say(refs === 1 ? 'warn' : 'info', 'health_doc_linked', refs);
      // being replaced is an ADR's normal life; a record that does not say so is a finding's business
      const superseded = count('in', 'supersedes');
      if (superseded) say('info', 'health_superseded', superseded);
      const supersedes = count('out', 'supersedes');
      if (supersedes) say('info', 'health_supersedes', supersedes);
      const defines = count('out', 'defines');
      if (defines) say('info', 'health_defines', defines);
      break;
    }
    case 'decision': {
      const addresses = count('out', 'addresses');
      if (addresses === 0) say('warn', 'health_decision_unaddressed');
      else say('info', 'health_decision_addresses', addresses);
      const materialized = count('out', 'materialized_by');
      say(materialized ? 'info' : 'warn', materialized ? 'health_materialized' : 'health_unmaterialized', materialized);
      const referenced = count('in', 'references');
      if (referenced) say('info', 'health_referenced', referenced);
      break;
    }
    case 'requirement': {
      const realized = count('in', 'realizes', 'judged_realizes');
      say(realized ? 'info' : 'warn', realized ? 'health_realized' : 'health_unrealized', realized);
      const covered = count('in', 'covers');
      say(covered ? 'info' : 'warn', covered ? 'health_covered' : 'health_uncovered', covered);
      const addressed = count('in', 'addresses');
      if (addressed) say('info', 'health_addressed', addressed);
      break;
    }
    case 'design_element': {
      const realizes = count('out', 'realizes', 'judged_realizes');
      say(realizes ? 'info' : 'warn', realizes ? 'health_realizes' : 'health_realizes_nothing', realizes);
      break;
    }
    case 'section': {
      const refs = count('in', 'links_to');
      if (refs) say('info', 'health_section_linked', refs);
      break;
    }
    default:
      break;
  }
  return out;
}

/**
 * From a document's surroundings two hops out (sections and documents): for each of its sections,
 * how many places outside the document link to it.
 */
export function linksIntoSections(doc: string, around: Picture | null): Map<string, number> {
  const out = new Map<string, number>();
  if (!around || !doc.startsWith('doc:')) return out;
  const own = `sec:${doc.slice(4)}#`;
  for (const e of around.edges) {
    if (e.type !== 'links_to' || !e.to.startsWith(own) || e.from === doc || e.from.startsWith(own)) continue;
    out.set(e.to, (out.get(e.to) ?? 0) + 1);
  }
  return out;
}
