import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

type Reducer = (key: string, a: Record<string, unknown>) => Record<string, unknown>;
const { service, drawn } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  drawn: [] as {
    handlers: Record<string, (e: { node: string }) => void>;
    settings: { nodeReducer: Reducer; edgeReducer: Reducer };
    graph: { edge: (a: string, b: string) => string | undefined };
  }[],
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));
vi.mock('sigma', () => ({
  default: class {
    handlers: Record<string, (e: { node: string }) => void> = {};
    settings: { nodeReducer: Reducer; edgeReducer: Reducer };
    graph: { edge: (a: string, b: string) => string | undefined };
    constructor(
      graph: { edge: (a: string, b: string) => string | undefined },
      _el: unknown,
      settings: { nodeReducer: Reducer; edgeReducer: Reducer },
    ) {
      this.graph = graph;
      this.settings = settings;
      drawn.push(this);
    }
    on(name: string, f: (e: { node: string }) => void) {
      this.handlers[name] = f;
    }
    once(name: string, f: (e: { node: string }) => void) {
      this.handlers[name] = f;
    }
    scaleSize(size = 1) {
      return size;
    }
    refresh() {}
    kill() {}
    getCamera() {
      return { on() {}, animate() {}, animatedReset() {}, getState: () => ({ ratio: 1 }) };
    }
    // each node on its own row, so no label covers another
    rows: string[] = [];
    getNodeDisplayData(node: string) {
      if (!this.rows.includes(node)) this.rows.push(node);
      return { x: 0, y: this.rows.indexOf(node) * 40, size: 4 };
    }
    framedGraphToViewport(p: { x: number; y: number }) {
      return p;
    }
  },
}));

import { FindingsGraph, fingerprintOf } from './FindingsGraph';

const t = ((key: string, p?: Record<string, unknown>) =>
  p ? `${key} ${JSON.stringify(p)}` : key) as unknown as Parameters<typeof FindingsGraph>[0]['t'];
const anchor = (line: number, quote: string) => ({ section: null, line_start: line, line_end: line, quote });

describe('FindingsGraph', () => {
  it("opens a finding's panel beside the graph: both passages, the judge's explanation, and a decision", async () => {
    const decide = vi.fn((..._a: unknown[]) => Promise.resolve({}));
    const open = vi.fn();
    Object.assign(service, {
      overview: () => ({
        fetch: () =>
          Promise.resolve({
            answer: {
              nodes: [
                { key: 'finding:95d2:run1', type: 'finding', name: 'contradiction.value: canonical set' },
                { key: 'finding:77aa:run1', type: 'finding', name: 'link.resolves: docs/other.md' },
                {
                  key: 'sec:docs/PRD.md#14-glossary',
                  type: 'section',
                  name: '1.4 Glossary',
                  path: 'docs/PRD.md',
                  line: 88,
                },
                { key: 'doc:docs/PRD.md', type: 'document', name: 'PRD — Identity', path: 'docs/PRD.md' },
                { key: 'doc:docs/other.md', type: 'document', name: 'Other', path: 'docs/other.md' },
              ],
              edges: [
                {
                  from: 'finding:95d2:run1',
                  to: 'sec:docs/PRD.md#14-glossary',
                  type: 'finding_cites',
                  kind: 'analysis',
                },
                { from: 'finding:77aa:run1', to: 'doc:docs/other.md', type: 'finding_cites', kind: 'analysis' },
              ],
            },
          }),
      }),
      findings: () => ({
        fetch: () =>
          Promise.resolve({
            items: [
              {
                path: 'docs/PRD.md',
                detector: 'spec_graph',
                findings: [
                  {
                    id: '95d2',
                    rule: 'contradiction.value',
                    detector: 'spec_graph',
                    severity: 'medium',
                    gate: 'advise',
                    title: 'Two passages give different values for one thing',
                    message: 'A includes employee_id; B keeps four canonical types.',
                    anchor: anchor(92, 'Canonical set: id, email, …, employee_id'),
                    related: [
                      {
                        path: 'docs/ADR/0002.md',
                        anchor: anchor(78, 'Canonical value-types are id, email, username, display_name'),
                      },
                    ],
                    evidence: [],
                    source: 'llm:cloud-strong',
                    suggestion: null,
                  },
                ],
              },
            ],
            total: 1,
            dismissed: 0,
          }),
      }),
      decide: (_p: string, fp: string) => ({ fetch: (body: unknown) => decide(fp, body) }),
    });
    drawn.length = 0;
    render(<FindingsGraph projectId="p1" onOpen={open} t={t} />);
    await waitFor(() => expect(drawn.length).toBeGreaterThan(0));
    // hovering says what it is, where, what about, and that a click opens it
    act(() => drawn[drawn.length - 1].handlers.enterNode({ node: 'finding:95d2:run1' }));
    const card = await screen.findByRole('tooltip');
    expect(card.textContent).toContain('gate_advise');
    expect(card.textContent).toContain('Two passages give different values for one thing');
    expect(card.textContent).toContain('canonical set');
    expect(card.textContent).toContain('PRD.md:92  ↔  0002.md:78');
    expect(card.textContent).toContain('«A includes employee_id;');
    expect(card.textContent).toContain('tip_open_finding');
    // the cited section names its heading and the place
    act(() => drawn[drawn.length - 1].handlers.enterNode({ node: 'sec:docs/PRD.md#14-glossary' }));
    const section = (await screen.findByRole('tooltip')).textContent;
    expect(section).toContain('1.4 Glossary');
    expect(section).toContain('docs/PRD.md:88');
    act(() => drawn[drawn.length - 1].handlers.enterNode({ node: 'doc:docs/PRD.md' }));
    const doc = (await screen.findByRole('tooltip')).textContent;
    expect(doc).toContain('PRD — Identity');
    expect(doc).toContain('docs/PRD.md');
    expect(doc).toContain('tip_document_findings {"count":1,"block":0,"advise":1}');
    act(() => drawn[drawn.length - 1].handlers.leaveNode({ node: 'doc:docs/PRD.md' }));
    act(() => drawn[drawn.length - 1].handlers.clickNode({ node: 'finding:95d2:run1' }));
    expect(await screen.findByText('A includes employee_id; B keeps four canonical types.')).toBeTruthy();
    // the chosen finding lights up its section and document, labelled; the rest is dimmed
    const { settings, graph } = drawn[drawn.length - 1];
    const { nodeReducer, edgeReducer } = settings;
    expect(nodeReducer('finding:95d2:run1', { color: '#000' })).toMatchObject({ highlighted: true, forceLabel: true });
    expect(nodeReducer('sec:docs/PRD.md#14-glossary', { color: '#000' })).toMatchObject({ forceLabel: true });
    // in the focus a document's title ends with its file, as the finding's card names the place
    expect(
      nodeReducer('doc:docs/PRD.md', { color: '#000', kind: 'document', label: 'PRD — Identity', path: 'docs/PRD.md' }),
    ).toMatchObject({ forceLabel: true, label: 'PRD — Identity · PRD.md' });
    expect(nodeReducer('doc:docs/other.md', { color: '#000' })).toMatchObject({ color: '#e2e8f0', label: '' });
    expect(nodeReducer('finding:77aa:run1', { color: '#000' })).toMatchObject({ color: '#e2e8f0', label: '' });
    const edge = (a: string, b: string) => edgeReducer(graph.edge(a, b) ?? '', {});
    expect(edge('finding:95d2:run1', 'sec:docs/PRD.md#14-glossary').hidden).toBeUndefined();
    expect(edge('sec:docs/PRD.md#14-glossary', 'doc:docs/PRD.md').hidden).toBeUndefined();
    expect(edge('finding:77aa:run1', 'doc:docs/other.md').hidden).toBe(true);
    expect(screen.getByText(/Canonical set: id, email/)).toBeTruthy();
    expect(screen.getByText(/Canonical value-types are id/)).toBeTruthy();
    fireEvent.click(screen.getByText('confirm'));
    await waitFor(() =>
      expect(decide).toHaveBeenCalledWith('95d2', { decision: 'confirmed', rule: 'contradiction.value' }),
    );
    expect(await screen.findByText('decided_confirmed')).toBeTruthy();
    // a document still opens to a depth
    act(() => drawn[drawn.length - 1].handlers.clickNode({ node: 'doc:docs/PRD.md' }));
    expect(open).toHaveBeenCalledWith('doc:docs/PRD.md');
    fireEvent.click(screen.getByLabelText('finding_panel_close'));
    expect(screen.queryByText('A includes employee_id; B keeps four canonical types.')).toBeNull();
  });

  it('reads the fingerprint from a finding key', () => {
    expect(fingerprintOf('finding:95d2e9a3aa96ca9b:20261126T190000Z')).toBe('95d2e9a3aa96ca9b');
    expect(fingerprintOf('doc:a.md')).toBeNull();
  });
});
