import { describe, expect, it } from 'vitest';
import type { DocumentFindings, Picture } from '../api/types';
import { around, byOf, fingerprintOf, hiddenOf, known, onPicture, sceneOf, switchesOf, tagsOf, withConcepts } from './scene';

const e = (from: string, to: string, type: string) => ({ from, to, type, kind: 'static' as const });
const p: Picture = {
  nodes: [
    { key: 'doc:a.md', type: 'document' },
    { key: 'sec:a.md#x', type: 'section' },
    { key: 'sec:a.md#y', type: 'section' },
    { key: 'cpt-r', type: 'requirement' },
    // one finding two runs stored
    { key: 'finding:f1:run1', type: 'finding', name: 'link.resolves: a.md' },
    { key: 'finding:f1:run2', type: 'finding', name: 'link.resolves: a.md' },
  ],
  edges: [
    e('doc:a.md', 'sec:a.md#x', 'has_section'),
    e('sec:a.md#y', 'cpt-r', 'references'),
    e('finding:f1:run1', 'sec:a.md#x', 'finding_cites'),
    e('finding:f1:run2', 'sec:a.md#x', 'finding_cites'),
  ],
};
const stored = [
  { path: 'a.md', detector: 'x', findings: [{ id: 'f1', rule: 'link.resolves', gate: 'block', source: 'deterministic' }] },
] as unknown as DocumentFindings[];

describe('what the graph draws', () => {
  it('links a concept to the documents drawn that speak of it', () => {
    const c = (key: string, documents: string[]) => ({ key, name: key, facts: 2, documents });
    const s = withConcepts(p, [c('concept:x:a', ['a.md', 'gone.md']), c('concept:x:b', ['gone.md', 'too.md'])]);
    expect(s.nodes.filter((n) => n.type === 'concept').map((n) => n.key)).toEqual(['concept:x:a']);
    expect(s.edges.filter((x) => x.type === 'about').map((x) => x.to)).toEqual(['doc:a.md']);
  });

  it('has each finding once, and of the sections those a finding cites', () => {
    const s = sceneOf(p);
    expect(s.nodes.map((n) => n.key).sort()).toEqual(['cpt-r', 'doc:a.md', 'finding:f1', 'sec:a.md#x']);
    expect(s.edges.filter((x) => x.type === 'finding_cites')).toHaveLength(1);
    expect(s.edges).toContainEqual(e('doc:a.md', 'cpt-r', 'references')); // through the folded section
    expect(sceneOf(p, true).nodes).toHaveLength(5);
    expect(onPicture(s, 'sec:a.md#y')).toBe('doc:a.md');
    expect(onPicture(s, 'finding:none')).toBeNull();
  });

  it('reaches as many steps as asked', () => {
    const s = sceneOf(p);
    const keys = (d: number) => around(s, 'finding:f1', d).nodes.map((n) => n.key).sort();
    expect(keys(1)).toEqual(['finding:f1', 'sec:a.md#x']);
    expect(keys(2)).toEqual(['doc:a.md', 'finding:f1', 'sec:a.md#x']);
    expect(keys(3)).toHaveLength(4);
  });

  it('switches findings by who finds them, a model or the rules', () => {
    const s = sceneOf(p);
    const found = known(stored);
    expect(fingerprintOf('finding:95d2:20261126T190000Z')).toBe('95d2');
    expect(fingerprintOf('doc:a.md')).toBeNull();
    expect(byOf({ ...stored[0].findings[0], source: 'llm:m' })).toBe('model');
    expect(tagsOf(s.nodes[3], found)).toEqual(['type:finding', 'kind:rules:links', 'gate:block']);
    const w = switchesOf(s, found);
    expect(w.rules).toEqual([{ tag: 'kind:rules:links', count: 1 }]);
    expect([w.model, w.dismissed]).toEqual([[], []]);
    expect([...hiddenOf(s, found, new Set(['kind:rules:links']))]).toEqual(['finding:f1']);
    expect([...hiddenOf(s, found, new Set(), true)]).toEqual(['cpt-r']);
    const gone = known(stored.map((d) => ({ ...d, findings: d.findings.map((f) => ({ ...f, decision: { decision: 'dismissed' as const, reason: '', from: 'service' as const } })) })));
    expect(tagsOf(s.nodes[3], gone)).toEqual(['dismissed']);
  });
});
