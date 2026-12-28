import { describe, expect, it } from 'vitest';
import type { DocumentFindings, Finding } from '../api/types';
import { decide, counts, documentsInOrder, grouped, groupKey, ordered, place, plainThread } from './findings';

const anchor = (start: number | null, end: number | null = start) => ({
  section: null,
  line_start: start,
  line_end: end,
  quote: null,
});
const f = (id: string, gate: 'block' | 'advise', rule = 'r'): Finding => ({
  id,
  rule,
  detector: 'spec_graph',
  severity: gate === 'block' ? 'high' : 'medium',
  gate,
  title: id,
  message: '',
  anchor: anchor(1),
  related: [],
  evidence: [],
  source: null,
  suggestion: null,
});

describe('spec graph findings', () => {
  it('names a place by path and lines', () => {
    expect(place('a.md', anchor(3))).toBe('a.md:3');
    expect(place('a.md', anchor(3, 9))).toBe('a.md:3–9');
    expect(place('a.md', anchor(null))).toBe('a.md');
    expect(place(null, null)).toBe('');
  });

  it('puts blocking findings and documents first', () => {
    expect(ordered([f('x', 'advise', 'a'), f('y', 'block', 'z')]).map((x) => x.id)).toEqual(['y', 'x']);
    const docs: DocumentFindings[] = [
      { path: 'b.md', detector: 'spec_graph', findings: [f('1', 'advise')] },
      { path: 'a.md', detector: 'spec_graph', findings: [] },
      { path: 'c.md', detector: 'spec_graph', findings: [f('2', 'block')] },
    ];
    expect(documentsInOrder(docs).map((d) => d.path)).toEqual(['c.md', 'b.md']);
    expect(counts(docs)).toEqual({ total: 2, blocking: 1, documents: 2 });
  });

  it('moves a dismissed finding aside, brings it back, and keeps a confirmed one in the list', () => {
    const open: DocumentFindings[] = [{ path: 'a.md', detector: 'spec_graph', findings: [f('1', 'block'), f('2', 'advise')] }];
    const ids = (docs: DocumentFindings[]) => docs.flatMap((d) => d.findings.map((x) => `${d.path} ${x.id} ${x.decision?.decision ?? '-'}`));
    const as = (decision: 'confirmed' | 'dismissed') => ({ decision, reason: 'meant', from: 'service' as const });
    const gone = decide({ open, dismissed: [] }, '1', as('dismissed'));
    expect(ids(gone.open)).toEqual(['a.md 2 -']);
    expect(ids(gone.dismissed)).toEqual(['a.md 1 dismissed']);
    const back = decide(gone, '1', null);
    expect(ids(back.open)).toEqual(['a.md 2 -', 'a.md 1 -']);
    expect(back.dismissed).toEqual([]);
    expect(ids(decide(back, '2', as('confirmed')).open)).toEqual(['a.md 2 confirmed', 'a.md 1 -']);
    expect(decide(back, 'none', null)).toEqual(back);
  });
});

describe('a review thread on the screen', () => {
  it('reads without its markers, footer, HTML and link targets', () => {
    const body = [
      '**Advisory** · model judgment · **Two passages give different values** (`contradiction.value`)',
      '',
      'These lines disagree with 1 other place:',
      '- [`a.md:3`](https://example.org/a.md#L3) — 100MB',
      '',
      '<details><summary>Why the judges think so</summary>',
      '',
      '- 100MB vs 250MB',
      '',
      '</details>',
      '',
      '```suggestion',
      'Body size hard limit: 100MB.',
      '```',
      '<sub>specq · cloud-strong · `fp1`</sub>',
      '<!-- specq:fp1 -->',
    ].join('\n');
    const text = plainThread(body);
    expect(text).toContain('Advisory · model judgment · Two passages give different values (`contradiction.value`)');
    expect(text).toContain('- `a.md:3` — 100MB');
    expect(text).toContain('Why the judges think so:');
    expect(text).toContain('Body size hard limit: 100MB.');
    expect(text).not.toMatch(/<|specq:|\*\*|https:|```/);
  });
});

describe('findings of one cause in one place are one row', () => {
  const msg = (x: Finding, message: string, group?: string): Finding => ({ ...x, message, group });
  it('groups by the service key, else by rule, document and the message without code spans and numbers', () => {
    const a = msg(f('a', 'block', 'anchor.resolves'), 'no heading or anchor `#per-valuetype` in docs/x.md');
    const b = msg(f('b', 'block', 'anchor.resolves'), 'no heading or anchor `#keep-valuehash` in docs/x.md');
    expect(groupKey('docs/x.md', a)).toBe(groupKey('docs/x.md', b));
    expect(groupKey('docs/y.md', a)).not.toBe(groupKey('docs/x.md', a));
    expect(groupKey('docs/x.md', msg(a, 'anything', 'island'))).toBe('island');
  });
  it('puts a group spanning documents in the first one, and drops a document left empty', () => {
    const docs: DocumentFindings[] = [
      { path: 'docs/a.md', detector: 'spec_graph', findings: [msg(f('1', 'advise'), 'x', 'island'), f('2', 'block')] },
      { path: 'docs/b.md', detector: 'spec_graph', findings: [msg(f('3', 'advise'), 'y', 'island')] },
    ];
    const g = grouped(docs);
    expect(g.map((d) => d.path)).toEqual(['docs/a.md']);
    expect(g[0].rows.map((r) => r.items.map((x) => x.finding.id))).toEqual([['1', '3'], ['2']]);
    expect(g[0].rows[0].items[1].path).toBe('docs/b.md');
  });
  it('lists a row by line', () => {
    const at = (x: Finding, line: number): Finding => ({ ...x, anchor: anchor(line), group: 'g' });
    const docs: DocumentFindings[] = [
      { path: 'p', detector: 'spec_graph', findings: [at(f('a', 'block'), 215), at(f('b', 'block'), 325), at(f('c', 'block'), 307)] },
    ];
    expect(grouped(docs)[0].rows[0].items.map((x) => x.finding.id)).toEqual(['a', 'c', 'b']);
  });
});
