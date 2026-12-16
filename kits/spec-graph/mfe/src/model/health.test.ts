import { describe, expect, it } from 'vitest';
import type { DocumentFindings, Finding, Neighbors } from '../api/types';
import { edgeRank, findingsOn, linked, linksIntoSections, signals } from './health';

const finding = (
  id: string,
  gate: Finding['gate'],
  section: string | null,
  related: Finding['related'] = [],
): Finding =>
  ({
    id,
    rule: gate === 'block' ? 'anchor.resolves' : 'contradiction.value',
    detector: 'x',
    severity: 'medium',
    gate,
    title: id,
    message: '',
    anchor: { section, line_start: 10, line_end: 10, quote: null },
    related,
    evidence: [],
  }) as unknown as Finding;
const stored: DocumentFindings[] = [
  { path: 'docs/a.md', detector: 'x', findings: [finding('f1', 'advise', 'intro'), finding('f2', 'block', 'trace')] },
  {
    path: 'docs/b.md',
    detector: 'x',
    findings: [
      finding('f3', 'advise', 'x', [
        { path: 'docs/a.md', anchor: { section: 'intro', line_start: 3, line_end: 3, quote: null } },
      ]),
    ],
  },
];
const none: Neighbors = { key: 'k', in: {}, out: {}, judged: [] };

describe('node health', () => {
  it("finds a document's findings on any passage, blocking first", () => {
    const onA = findingsOn('doc:docs/a.md', none, stored);
    expect(onA.map((p) => p.finding.id)).toEqual(['f2', 'f1', 'f3']);
    // f3's problem is in b.md: a.md is only cited, and both its sections are known
    expect(onA.map((p) => p.own)).toEqual([true, true, false]);
    expect(onA[2].sections).toEqual(['sec:docs/b.md#x', 'sec:docs/a.md#intro']);
  });

  it("finds a section's findings, and a spec item's through the sections it is defined in", () => {
    expect(findingsOn('sec:docs/a.md#intro', none, stored).map((p) => [p.finding.id, p.own])).toEqual([
      ['f1', true],
      ['f3', false],
    ]);
    const item = { ...none, key: 'cpt-x', out: { defined_in: ['sec:docs/a.md#trace'] } };
    expect(findingsOn('cpt-x', item, stored).map((p) => p.finding.id)).toEqual(['f2']);
    expect(findingsOn('cpt-y', none, stored)).toEqual([]);
  });

  it('says what the links of a document, a decision and a requirement show', () => {
    const doc: Neighbors = {
      key: 'doc:a',
      in: { links_to: ['sec:b#x'] },
      out: { defines: ['cpt-1'], has_section: ['s1', 's2'] },
      judged: [],
    };
    expect(signals('document', doc)).toEqual([
      { tone: 'warn', text: 'health_doc_linked', count: 1 },
      { tone: 'info', text: 'health_defines', count: 1 },
    ]);
    expect(signals('document', doc, 2)[0]).toEqual({ tone: 'info', text: 'health_doc_linked', count: 3 });
    expect(signals('document', { ...doc, in: {} })[0]).toMatchObject({ tone: 'warn', text: 'health_doc_unlinked' });
    // replaced is not a gap by itself
    expect(signals('document', { ...doc, in: { ...doc.in, supersedes: ['doc:b'] } })[1]).toEqual({
      tone: 'info',
      text: 'health_superseded',
      count: 1,
    });
    expect(signals('decision', { ...none, in: { references: ['doc:a'] } }).map((s) => s.text)).toEqual([
      'health_decision_unaddressed',
      'health_unmaterialized',
      'health_referenced',
    ]);
    // a judge's conclusion counts as a realization
    const req: Neighbors = { key: 'r', in: {}, out: {}, judged: [{ edge: 'judged_realizes', from: 'cpt-svc' }] };
    expect(linked(req, 'in', ['realizes', 'judged_realizes'])).toBe(1);
    expect(signals('requirement', req)).toEqual([
      { tone: 'info', text: 'health_realized', count: 1 },
      { tone: 'warn', text: 'health_uncovered', count: 0 },
    ]);
  });

  it('counts the links into a document’s sections from elsewhere only', () => {
    const around = {
      nodes: [],
      edges: [
        { from: 'sec:docs/b.md#x', to: 'sec:docs/a.md#intro', type: 'links_to', kind: 'static' as const },
        { from: 'sec:docs/a.md#trace', to: 'sec:docs/a.md#intro', type: 'links_to', kind: 'static' as const },
        { from: 'doc:docs/a.md', to: 'sec:docs/a.md#trace', type: 'has_section', kind: 'static' as const },
      ],
    };
    expect([...linksIntoSections('doc:docs/a.md', around)]).toEqual([['sec:docs/a.md#intro', 1]]);
  });

  it('ranks the edges that carry meaning before structure, sections last', () => {
    const order = ['has_section', 'links_to', 'defines', 'references'].sort((a, b) => edgeRank(a) - edgeRank(b));
    expect(order).toEqual(['defines', 'references', 'links_to', 'has_section']);
  });
});
