import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { service } = vi.hoisted(() => ({ service: {} as Record<string, unknown> }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

// jsdom has no WebGL: a stand-in for sigma keeps the graph it was given and its handlers
type Reducer = (key: string, a: Record<string, unknown>) => Record<string, unknown>;
type Drawn = {
  graph: { nodes: () => string[] };
  handlers: Record<string, (e: { node: string }) => void>;
  settings: { nodeReducer: Reducer };
};
const { drawn } = vi.hoisted(() => ({ drawn: [] as Drawn[] }));
vi.mock('sigma', () => ({
  default: class {
    graph: { nodes: () => string[] };
    handlers: Record<string, (e: { node: string }) => void> = {};
    settings: { nodeReducer: Reducer };
    constructor(graph: { nodes: () => string[] }, _el: unknown, settings: { nodeReducer: Reducer }) {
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

import { GraphView } from './GraphView';

const text = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
const t = Object.assign(text, { count: (key: string, count: number) => `${key} ${count}` }) as unknown as Parameters<
  typeof GraphView
>[0]['t'];

const REQ = 'cpt-cf-mini-chat-fr-streaming-cancellation';
const SVC = 'cpt-cf-mini-chat-component-chat-service';
const graph: Record<string, { node: unknown; neighbors: unknown }> = {
  [REQ]: {
    node: { key: REQ, name: 'Streaming Cancellation', payload: { path: 'gears/mini-chat/docs/PRD.md', line: 226, kind: 'fr', text: 'The system MUST cancel…' } },
    neighbors: {
      key: REQ,
      in: { defines: ['doc:gears/mini-chat/docs/PRD.md'] },
      out: { defined_in: ['sec:gears/mini-chat/docs/PRD.md#streaming-cancellation'] },
      judged: [
        {
          edge: 'judged_realizes',
          from: SVC,
          path: 'gears/mini-chat/docs/DESIGN.md',
          lines: '32',
          quote: 'Cancellation propagates end-to-end',
          realized: 'yes',
          by: { model: 'local-main+cloud-mini' },
        },
      ],
    },
  },
  [SVC]: {
    node: { key: SVC, name: 'Chat service', payload: {} },
    neighbors: { key: SVC, in: {}, out: { realizes: [REQ] }, judged: [] },
  },
};

const DOC = 'doc:docs/ADR/0002.md';
const docGraph = {
  node: { key: DOC, name: 'ADR-0002: Read From persons', type: 'document', payload: { path: 'docs/ADR/0002.md' } },
  neighbors: {
    key: DOC,
    in: { links_to: ['sec:docs/DESIGN.md#drivers'] },
    out: {
      defines: ['cpt-x-adr-0002'],
      has_section: ['sec:docs/ADR/0002.md#context', 'sec:docs/ADR/0002.md#traceability', 'sec:docs/ADR/0002.md#outcome'],
    },
    judged: [],
  },
  near: {
    nodes: [
      { key: DOC, type: 'document', name: 'ADR-0002: Read From persons' },
      { key: 'cpt-x-adr-0002', type: 'decision', name: 'Read From persons' },
      { key: 'sec:docs/ADR/0002.md#context', type: 'section', name: 'Context and Problem', line: 5 },
      { key: 'sec:docs/ADR/0002.md#traceability', type: 'section', name: 'Traceability', line: 120 },
      { key: 'sec:docs/ADR/0002.md#outcome', type: 'section', name: 'Decision Outcome', line: 60 },
    ],
    edges: [],
  },
};

describe('GraphView', () => {
  beforeEach(() => {
    for (const k of Object.keys(service)) delete service[k];
    service.node = ({ key }: { key: string }) => ({ fetch: () => Promise.resolve({ answer: graph[key].node }) });
    service.neighbors = ({ key }: { key: string }) => ({ fetch: () => Promise.resolve({ answer: graph[key].neighbors }) });
  });

  it("draws a node's neighbours and a judge's conclusion, and centres on a neighbour", async () => {
    render(<GraphView projectId="p1" start={REQ} t={t} />);
    expect(await screen.findByText('Streaming Cancellation')).toBeTruthy();
    expect(screen.getByText('PRD.md')).toBeTruthy();
    expect(screen.getByText('§ streaming-cancellation')).toBeTruthy();
    expect(screen.getAllByText('component chat-service').length).toBeGreaterThan(0);
    expect(screen.getByText(/Cancellation propagates end-to-end/)).toBeTruthy();
    expect(screen.getByText('gears/mini-chat/docs/PRD.md:226')).toBeTruthy();

    fireEvent.click(screen.getAllByText('component chat-service')[0]);
    expect(await screen.findByText('Chat service')).toBeTruthy();
    fireEvent.click(screen.getByText('graph_back'));
    expect(await screen.findByText('Streaming Cancellation')).toBeTruthy();
  });

  it("shows a document's findings and what its links say, folds its sections and puts what it defines first", async () => {
    service.node = () => ({ fetch: () => Promise.resolve({ answer: docGraph.node }) });
    service.neighbors = () => ({ fetch: () => Promise.resolve({ answer: docGraph.neighbors }) });
    service.subgraph = ({ depth }: { depth: number }) => ({
      fetch: () => Promise.resolve({ answer: depth === 1 ? docGraph.near : { nodes: [], edges: [] } }),
    });
    service.findings = () => ({
      fetch: () =>
        Promise.resolve({
          items: [
            {
              path: 'docs/ADR/0002.md',
              detector: 'specq',
              findings: [
                {
                  id: 'fp1',
                  rule: 'anchor.resolves',
                  detector: 'specq',
                  severity: 'high',
                  gate: 'block',
                  title: 'An anchor that resolves nowhere',
                  message: 'The link points at a heading that is gone.',
                  anchor: { section: 'traceability', line_start: 120, line_end: 120, quote: null },
                  related: [],
                  evidence: [],
                },
              ],
            },
            {
              path: 'docs/ADR/0007.md',
              detector: 'judge',
              findings: [
                {
                  id: 'fp2',
                  rule: 'stale.superseded',
                  detector: 'judge',
                  severity: 'medium',
                  gate: 'advise',
                  title: 'A passage states what a later decision replaced',
                  message: '0007 still describes the old collation.',
                  anchor: { section: 'context', line_start: 31, line_end: 32, quote: null },
                  related: [{ path: 'docs/ADR/0002.md', anchor: { section: 'context', line_start: 39, line_end: 40, quote: null } }],
                  evidence: [],
                },
              ],
            },
          ],
        }),
    });
    render(<GraphView projectId="p1" start={DOC} t={t} />);
    expect(await screen.findByText(/health_findings/)).toBeTruthy();
    expect(screen.getByText('health_findings {"count":2,"block":1,"advise":1}')).toBeTruthy();
    // the finding from 0007 cites this document: its problem is elsewhere
    expect(screen.getByText('A passage states what a later decision replaced').closest('button')?.textContent).toContain(
      'health_cited_here · health_problem_in 0007.md:31',
    );
    expect(screen.getByText('An anchor that resolves nowhere')).toBeTruthy();
    expect(screen.getByText('0002.md:120')).toBeTruthy();
    // linked from one place only: worth a look
    expect(screen.getByText(/health_doc_linked \{"count":1\}/).closest('li')?.getAttribute('data-tone')).toBe('warn');
    // the sections fold to one row; the one a finding cites stays, named by its heading
    expect(screen.getAllByText('graph_sections_folded {"count":3}').length).toBeGreaterThan(0);
    expect(screen.getByText('§ Traceability')).toBeTruthy();
    expect(screen.getByText('§ Context and Problem')).toBeTruthy(); // kept: the 0007 finding cites it
    expect(screen.queryByText('§ Decision Outcome')).toBeNull();
    // what it defines comes first on the right, as a meaningful edge
    const right = [...document.querySelectorAll('g[data-kind]')].map((g) => g.textContent ?? '');
    expect(right.findIndex((x) => x.includes('Read From persons'))).toBeLessThan(right.findIndex((x) => x.includes('Traceability')));
    fireEvent.click(screen.getAllByText('graph_sections_folded {"count":3}')[0]);
    expect(await screen.findByText('§ Decision Outcome')).toBeTruthy();
    expect(screen.getAllByText('graph_sections_open').length).toBeGreaterThan(0);
    // shown all, the sections keep the document's order
    const order = [...document.querySelectorAll('g[data-kind="section"]')]
      .map((g) => g.querySelector('text')?.textContent)
      .filter((x) => x !== '§ drivers'); // the left side's
    expect(order).toEqual(['§ Context and Problem', '§ Decision Outcome', '§ Traceability']);
    // a finding opens to its card and lights its section on the map
    fireEvent.click(screen.getByText('An anchor that resolves nowhere'));
    expect(await screen.findByText('The link points at a heading that is gone.')).toBeTruthy();
    const box = (name: string) =>
      [...document.querySelectorAll('g[data-kind="section"]')].find((g) => g.querySelector('text')?.textContent === name);
    expect(box('§ Traceability')?.getAttribute('data-lit')).toBe('yes');
    expect(box('§ Context and Problem')?.getAttribute('data-lit')).toBeNull();
    // a section with findings, chosen on the map, keeps its findings in the list
    fireEvent.click(box('§ Traceability') as Element);
    expect(screen.getByText('health_at {"section":"§ Traceability","count":1}')).toBeTruthy();
    fireEvent.click(screen.getByText('health_at_all'));
    expect(screen.queryByText(/health_at \{/)).toBeNull();
  });

  it('finds a node by search and opens it', async () => {
    service.search = () => ({ fetch: () => Promise.resolve({ answer: [{ key: SVC, name: 'Chat service' }] }) });
    render(<GraphView projectId="p1" start={null} t={t} />);
    expect(screen.getByText('graph_hint')).toBeTruthy();
    // each mode says what it shows
    expect(screen.getByText('graph_hint_neighbours')).toBeTruthy();
    fireEvent.change(screen.getAllByRole('textbox')[0], { target: { value: 'chat service' } });
    fireEvent.click(screen.getByText('graph_find'));
    fireEvent.click(await screen.findByTitle(SVC));
    // the hits give way to the node's map
    await waitFor(() => expect(screen.queryByTitle(SVC)).toBeNull());
    expect(await screen.findByText('Chat service')).toBeTruthy();
  });

  it('says the graph is not built yet instead of opening on nothing', () => {
    render(<GraphView projectId="p1" start={REQ} counts={{}} t={t} />);
    expect(screen.getByText('graph_empty')).toBeTruthy();
  });

  it('says a node is not in the graph when the gear answers 404', async () => {
    service.node = () => ({ fetch: () => Promise.reject(new Error('404 not found')) });
    service.neighbors = () => ({ fetch: () => Promise.reject(new Error('404 not found')) });
    render(<GraphView projectId="p1" start="doc:missing.md" counts={{ document: 3 }} t={t} />);
    expect(await screen.findByText('graph_not_in_graph')).toBeTruthy();
  });

  it('draws the graph to a depth, 2 by default and up to 4, and the whole graph', async () => {
    const subgraph = vi.fn(({ depth }: { depth: number }) => ({
      fetch: () =>
        Promise.resolve({
          answer: {
            key: REQ,
            depth,
            nodes: [
              { key: REQ, type: 'requirement', name: 'Streaming Cancellation' },
              { key: SVC, type: 'design_element', name: 'Chat service' },
              { key: 'sec:gears/mini-chat/docs/PRD.md#x', type: 'section', name: 'X' },
            ],
            edges: [{ from: SVC, to: REQ, type: 'realizes', kind: 'static' }],
          },
        }),
    }));
    const overview = vi.fn(() => ({
      fetch: () =>
        Promise.resolve({
          answer: { nodes: [{ key: 'doc:a.md', type: 'document', name: 'A' }], edges: [], counts: { document: 1 } },
        }),
    }));
    Object.assign(service, { subgraph, overview });
    drawn.length = 0;
    render(<GraphView projectId="p1" start={REQ} counts={{ requirement: 1, section: 1, fact: 9, concept: 5 }} t={t} />);
    fireEvent.click(screen.getByText('graph_mode_depth'));
    await waitFor(() => expect(subgraph).toHaveBeenCalledWith(expect.objectContaining({ key: REQ, depth: 2 })));
    await waitFor(() => expect(drawn.length).toBeGreaterThan(0));
    // sections fold into their documents: the section became its document's node
    expect(drawn[drawn.length - 1].graph.nodes().sort()).toEqual([SVC, REQ, 'doc:gears/mini-chat/docs/PRD.md'].sort());
    expect(screen.getByText(/graph_size/)).toBeTruthy();
    fireEvent.change(screen.getByRole('slider'), { target: { value: '4' } });
    await waitFor(() => expect(subgraph).toHaveBeenCalledWith(expect.objectContaining({ depth: 4 })));
    fireEvent.click(screen.getByText('graph_mode_whole'));
    await waitFor(() => expect(overview).toHaveBeenCalledWith({ projectId: 'p1', types: 'requirement,section' }));
    await waitFor(() => expect(drawn[drawn.length - 1].graph.nodes()).toEqual(['doc:a.md']));
    expect(screen.getByRole('combobox')).toBeTruthy();   // colour by cluster or by type
    // a click on a node of the whole graph opens it to a depth
    act(() => drawn[drawn.length - 1].handlers.clickNode({ node: 'doc:a.md' }));
    await waitFor(() => expect(subgraph).toHaveBeenCalledWith(expect.objectContaining({ key: 'doc:a.md' })));
  });

  it('opens the drawn nodes from a list with the keyboard, the focused one lit as by a hover', async () => {
    const overview = vi.fn(() => ({
      fetch: () =>
        Promise.resolve({
          answer: {
            nodes: [
              { key: 'doc:a.md', type: 'document', name: 'Alpha' },
              { key: 'doc:b.md', type: 'document', name: 'Beta' },
            ],
            edges: [{ from: 'doc:a.md', to: 'doc:b.md', type: 'links_to', kind: 'static' }],
            counts: { document: 2 },
          },
        }),
    }));
    const subgraph = vi.fn(() => ({ fetch: () => new Promise(() => undefined) }));
    Object.assign(service, { overview, subgraph });
    drawn.length = 0;
    render(<GraphView projectId="p1" start={null} counts={{ document: 2 }} t={t} />);
    fireEvent.click(screen.getByText('graph_mode_whole'));
    await waitFor(() => expect(drawn.length).toBeGreaterThan(0));
    fireEvent.click(screen.getByText('graph_list'));
    const beta = screen.getByText('Beta').closest('button') as HTMLButtonElement;
    act(() => beta.focus());
    // the focused node is lit: its reducer marks it highlighted
    const reduce = drawn[drawn.length - 1].settings.nodeReducer;
    expect(reduce('doc:b.md', { label: 'Beta', kind: 'document' }).highlighted).toBe(true);
    fireEvent.click(beta);
    await waitFor(() => expect(subgraph).toHaveBeenCalledWith(expect.objectContaining({ key: 'doc:b.md' })));
  });

  it('asks for the whole graph only once the counts name the types, so the fact layer stays out', async () => {
    const overview = vi.fn(() => ({
      fetch: () => Promise.resolve({ answer: { nodes: [{ key: 'doc:a.md', type: 'document', name: 'A' }], edges: [] } }),
    }));
    Object.assign(service, { overview });
    const { rerender } = render(<GraphView projectId="p1" start={null} counts={null} t={t} />);
    fireEvent.click(screen.getByText('graph_mode_whole'));
    await act(async () => Promise.resolve());
    expect(overview).not.toHaveBeenCalled();
    rerender(<GraphView projectId="p1" start={null} counts={{ document: 1, concept: 5, fact: 9 }} t={t} />);
    await waitFor(() => expect(overview).toHaveBeenCalledWith({ projectId: 'p1', types: 'document' }));
  });

  it('says why Whole cannot draw when the counts could not be read, and reads them again', async () => {
    const overview = vi.fn();
    Object.assign(service, { overview });
    const retry = vi.fn();
    render(<GraphView projectId="p1" start={null} counts={null} countsError="ontology down" onRetryCounts={retry} t={t} />);
    fireEvent.click(screen.getByText('graph_mode_whole'));
    expect(await screen.findByText('ontology down')).toBeTruthy();
    fireEvent.click(screen.getByText('refresh'));
    expect(retry).toHaveBeenCalled();
    expect(overview).not.toHaveBeenCalled();
  });

  it('names the document of each section it finds', async () => {
    service.search = () => ({
      fetch: () =>
        Promise.resolve({ answer: { hits: [{ key: 'sec:docs/auth/PRD.md#11-purpose', type: 'section', name: '1.1 Purpose', path: 'docs/auth/PRD.md' }] } }),
    });
    render(<GraphView projectId="p1" start={null} counts={{ section: 1 }} t={t} />);
    fireEvent.change(screen.getAllByRole('textbox')[0], { target: { value: 'purpose' } });
    fireEvent.click(screen.getByText('graph_find'));
    expect(await screen.findByText('docs/auth/PRD.md')).toBeTruthy();
  });

  it('hides a node type from its legend switch, and shows every type again', async () => {
    drawn.length = 0;
    service.overview = () => ({
      fetch: () =>
        Promise.resolve({
          answer: {
            nodes: [
              { key: 'doc:a.md', type: 'document', name: 'A' },
              { key: REQ, type: 'requirement', name: 'R' },
            ],
            edges: [{ from: 'doc:a.md', to: REQ, type: 'defines', kind: 'static' }],
            counts: { document: 1, requirement: 1 },
          },
        }),
    });
    render(<GraphView projectId="p1" start={null} counts={{ document: 1, requirement: 1 }} t={t} />);
    fireEvent.click(screen.getByText('graph_mode_whole'));
    await waitFor(() => expect(drawn.length).toBeGreaterThan(0));
    const reduce = (key: string, kind: string) => drawn[drawn.length - 1].settings.nodeReducer(key, { kind });
    const doc = screen.getByRole('button', { name: /^document/ });
    expect(doc.getAttribute('aria-pressed')).toBe('true');                 // every type shows at first
    expect(reduce('doc:a.md', 'document').hidden).toBeUndefined();
    fireEvent.click(doc);
    expect(doc.getAttribute('aria-pressed')).toBe('false');
    expect(reduce('doc:a.md', 'document').hidden).toBe(true);
    expect(reduce(REQ, 'requirement').hidden).toBeUndefined();
    expect(screen.getByText(/graph_showing/).textContent).toContain('"shown":1');
    fireEvent.click(screen.getByText('graph_filter_all'));
    expect(reduce('doc:a.md', 'document').hidden).toBeUndefined();
  });
});

