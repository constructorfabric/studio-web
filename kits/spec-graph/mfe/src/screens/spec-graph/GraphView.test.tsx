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
  camera: { animate: ReturnType<typeof vi.fn> };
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
    camera = { on() {}, animate: vi.fn(), animatedReset() {}, getState: () => ({ ratio: 1 }) };
    getCamera() {
      return this.camera;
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

const REQ = 'cpt-x-fr-stop';
const SVC = 'cpt-x-component-a';
const node = (key: string, type: string, name: string, path?: string) => ({ key, type, name, path });
const edge = (from: string, to: string, type: string) => ({ from, to, type, kind: 'static' });
const overview = {
  nodes: [
    node('doc:docs/PRD.md', 'document', 'PRD', 'docs/PRD.md'),
    node('doc:docs/faq.md', 'document', 'FAQ', 'docs/faq.md'),
    node('doc:docs/far.md', 'document', 'Far', 'docs/far.md'),
    node('sec:docs/PRD.md#keep', 'section', 'Retention', 'docs/PRD.md'),
    node('sec:docs/PRD.md#other', 'section', 'Other', 'docs/PRD.md'),
    node('sec:docs/faq.md#how-long', 'section', 'How long', 'docs/faq.md'),
    node(REQ, 'requirement', 'Stop', 'docs/PRD.md'),
    node(SVC, 'design_element', 'Service', 'docs/DESIGN.md'),
    node('finding:c1:run1', 'finding', 'contradiction.value: retention'),
    node('finding:l1:run1', 'finding', 'link.resolves: docs/faq.md'),
    node('finding:d1:run1', 'finding', 'link.resolves: docs/far.md'),
  ],
  edges: [
    edge('doc:docs/PRD.md', 'sec:docs/PRD.md#keep', 'has_section'),
    edge('doc:docs/PRD.md', 'sec:docs/PRD.md#other', 'has_section'),
    edge('doc:docs/faq.md', 'sec:docs/faq.md#how-long', 'has_section'),
    edge('doc:docs/PRD.md', REQ, 'defines'),
    edge(SVC, REQ, 'realizes'),
    edge('doc:docs/far.md', SVC, 'references'),
    edge('finding:c1:run1', 'sec:docs/PRD.md#keep', 'finding_cites'),
    edge('finding:c1:run1', 'sec:docs/faq.md#how-long', 'finding_cites'),
    edge('finding:l1:run1', 'doc:docs/faq.md', 'finding_cites'),
    edge('finding:d1:run1', 'doc:docs/far.md', 'finding_cites'),
  ],
};
const counts = { document: 3, section: 3, requirement: 1, design_element: 1, finding: 3, fact: 90, concept: 9 };
const at = (section: string | null, line: number, quote: string) => ({ section, line_start: line, line_end: line, quote });
const finding = (id: string, rule: string, gate: string, source: string, more: object = {}) => ({
  id, rule, gate, source, detector: 'spec_graph', severity: 'high', title: `${id} title`, message: `${id} message`,
  anchor: at(null, 3, `${id} words`), related: [], evidence: [], suggestion: null, ...more,
});
const contradiction = finding('c1', 'contradiction.value', 'advise', 'llm:m', {
  anchor: at('keep', 9, 'kept for 30 days'),
  related: [{ path: 'docs/faq.md', anchor: at('how-long', 5, 'kept for 90 days') }],
});

const gone = [
  { path: 'docs/far.md', detector: 'spec_graph', findings: [
    finding('d1', 'link.resolves', 'block', 'deterministic', { decision: { decision: 'dismissed', reason: 'meant', from: 'service' } }),
  ] },
];

const last = () => drawn[drawn.length - 1];
/** How a node reads on the drawn graph now: hidden, in shade, or seen. */
const seen = (key: string) => {
  const a = last().settings.nodeReducer(key, { kind: '', color: '#123456', label: 'x' });
  return a.hidden ? 'hidden' : a.color === '#e2e8f0' ? 'shade' : 'seen';
};
const click = (key: string) => act(() => last().handlers.clickNode({ node: key }));
const button = (name: RegExp) => screen.getByRole('button', { name });

describe('GraphView', () => {
  beforeEach(() => {
    for (const k of Object.keys(service)) delete service[k];
    drawn.length = 0;
    service.overview = vi.fn(() => ({ fetch: () => Promise.resolve({ answer: overview }) }));
    service.findings = ({ dismissed }: { dismissed?: boolean }) => ({
      fetch: () =>
        Promise.resolve({
          dismissed: 1,
          items: dismissed ? gone : [
            { path: 'docs/PRD.md', detector: 'spec_graph', findings: [contradiction] },
            { path: 'docs/faq.md', detector: 'spec_graph', findings: [finding('l1', 'link.resolves', 'block', 'deterministic')] },
          ],
        }),
    });
    service.node = ({ key }: { key: string }) => ({ fetch: () => Promise.resolve({ answer: { key, name: `${key} name`, payload: { text: `text of ${key}` } } }) });
    service.neighbors = ({ key }: { key: string }) => ({
      fetch: () =>
        Promise.resolve({
          answer: key === REQ
            ? { key, in: { defines: ['doc:docs/PRD.md'], realizes: [SVC] }, out: {}, judged: [] }
            : { key, in: {}, out: {}, judged: [] },
        }),
    });
  });

  const drawnView = async (start: string | null = null, startAt: string | null = null) => {
    render(<GraphView projectId="p1" start={start} startAt={startAt} counts={counts} t={t} />);
    await waitFor(() => expect(drawn.length).toBeGreaterThan(0));
    await screen.findByText('filter_by_model');
  };

  it('draws one picture: documents, items, every finding and the sections they cite, without the facts', async () => {
    await drawnView();
    expect(service.overview).toHaveBeenCalledWith({ projectId: 'p1', types: 'document,section,requirement,design_element,finding' });
    expect(last().graph.nodes().sort()).toEqual(
      [REQ, SVC, 'doc:docs/PRD.md', 'doc:docs/faq.md', 'doc:docs/far.md', 'finding:c1', 'finding:d1', 'finding:l1',
       'sec:docs/PRD.md#keep', 'sec:docs/faq.md#how-long'].sort(),
    );
    expect(seen('finding:d1')).toBe('hidden'); // dismissed
    // beside it, the findings shown, the blocking first
    expect(screen.getByText('graph_problems {"count":2}')).toBeTruthy();
    const lines = screen.getAllByTitle('health_finding_open').map((b) => b.textContent);
    expect(lines[0]).toContain('l1 title');
    expect(lines[1]).toContain('c1 title');
    fireEvent.click(screen.getByLabelText('graph_all_sections'));
    await waitFor(() => expect(last().graph.nodes()).toContain('sec:docs/PRD.md#other'));
  });

  it('lights a finding with what it cites, the rest in shade, and decides on it there', async () => {
    const decide = vi.fn((..._a: unknown[]) => Promise.resolve({}));
    const undecide = vi.fn((..._a: unknown[]) => Promise.resolve({}));
    service.decide = (_p: string, id: string) => ({ fetch: (b: unknown) => decide(id, b) });
    service.undecide = (_p: string, id: string) => ({ fetch: () => undecide(id) });
    // Show in graph on a finding opens on the finding itself, and the camera goes to it
    await drawnView('finding:c1');
    const lit = ['finding:c1', 'sec:docs/PRD.md#keep', 'sec:docs/faq.md#how-long', 'doc:docs/PRD.md', 'doc:docs/faq.md'];
    for (const k of lit) expect(seen(k)).toBe('seen');
    for (const k of [REQ, SVC, 'doc:docs/far.md', 'finding:l1']) expect(seen(k)).toBe('shade');
    expect(last().camera.animate).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/kept for 30 days/)).toBeTruthy();
    expect(screen.getByText(/kept for 90 days/)).toBeTruthy();
    expect(screen.getByText('Family_contradiction')).toBeTruthy(); // what it is, on its card
    // dismissed: it stays in hand to be taken back, and the graph is not laid out again
    const pictures = drawn.length;
    fireEvent.click(screen.getByText('dismiss'));
    fireEvent.click(screen.getByText('dismiss'));
    fireEvent.click(await screen.findByText('restore'));
    await waitFor(() => expect(undecide).toHaveBeenCalledWith('c1'));
    fireEvent.click(await screen.findByText('confirm'));
    expect(await screen.findByText('decided_confirmed')).toBeTruthy();
    expect(decide.mock.calls).toEqual([
      ['c1', { decision: 'dismissed', rule: 'contradiction.value' }],
      ['c1', { decision: 'confirmed', rule: 'contradiction.value' }],
    ]);
    expect(drawn.length).toBe(pictures);
    // a click beside every node lets go
    act(() => last().handlers.clickStage({ node: '' }));
    expect(seen(REQ)).toBe('seen');
    expect(screen.getByText('graph_problems {"count":2}')).toBeTruthy();
  });

  it('filters by node type, and findings by who found them, their kind and gate', async () => {
    await drawnView();
    fireEvent.click(button(/^node_requirement/));
    expect(seen(REQ)).toBe('hidden');
    fireEvent.click(button(/^family_links/));
    expect(seen('finding:l1')).toBe('hidden');
    expect(seen('finding:c1')).toBe('seen');
    expect(screen.getByText('graph_problems {"count":1}')).toBeTruthy(); // the list follows the filters
    fireEvent.click(button(/^family_links/));
    fireEvent.click(button(/^filter_by_model/));
    expect(seen('finding:c1')).toBe('hidden');
    expect(seen('finding:l1')).toBe('seen');
    fireEvent.click(screen.getByText('graph_filter_all'));
    expect([seen(REQ), seen('finding:c1'), seen('finding:d1')]).toEqual(['seen', 'seen', 'hidden']);
    fireEvent.click(button(/^✓?gate_block ?\(/));
    expect(seen('finding:l1')).toBe('hidden');
    fireEvent.click(screen.getByText('graph_filter_all'));
    fireEvent.click(screen.getByLabelText('filter_problems_only'));
    expect([seen(REQ), seen(SVC), seen('doc:docs/far.md'), seen('doc:docs/PRD.md')]).toEqual(['hidden', 'hidden', 'hidden', 'seen']);
    fireEvent.click(button(/^filter_dismissed/));
    expect([seen('finding:d1'), seen('doc:docs/far.md')]).toEqual(['seen', 'seen']);
  });

  it('counts the depth from the chosen node, and walks back', async () => {
    await drawnView();
    const depth = (n: number) => fireEvent.change(screen.getByRole('slider'), { target: { value: String(n) } });
    click(REQ);
    expect(await screen.findByText(`text of ${REQ}`)).toBeTruthy();
    expect(screen.getByText('type_requirement')).toBeTruthy();
    expect(screen.getByText('graph_links_in {"count":2}')).toBeTruthy();
    depth(1);
    await waitFor(() => expect(last().graph.nodes().sort()).toEqual([REQ, SVC, 'doc:docs/PRD.md'].sort()));
    depth(2);
    await waitFor(() => expect(last().graph.nodes()).toContain('doc:docs/far.md'));
    // a neighbour in the panel is chosen on the graph, which is drawn around it
    fireEvent.click(screen.getByTitle(SVC));
    expect(await screen.findByText(`text of ${SVC}`)).toBeTruthy();
    fireEvent.click(screen.getByText('graph_back'));
    expect(await screen.findByText(`text of ${REQ}`)).toBeTruthy();
    fireEvent.click(screen.getByText(/graph_all_problems/));
    await waitFor(() => expect(last().graph.nodes()).toContain('finding:l1'));
  });

  it('counts the depth from the findings shown while nothing is chosen, the graph kept in place', async () => {
    await drawnView();
    const pictures = drawn.length;
    const slider = screen.getByRole('slider') as HTMLInputElement;
    expect(slider.getAttribute('aria-valuetext')).toBe('graph_depth_whole');
    fireEvent.change(slider, { target: { value: '1' } });
    expect(screen.getByText('graph_depth_findings {"depth":1}')).toBeTruthy();
    expect(['sec:docs/PRD.md#keep', 'doc:docs/faq.md', 'doc:docs/PRD.md', REQ].map(seen)).toEqual(['seen', 'seen', 'hidden', 'hidden']);
    fireEvent.change(slider, { target: { value: '3' } });
    expect([REQ, SVC].map(seen)).toEqual(['seen', 'hidden']);
    act(() => last().handlers.clickStage({ node: '' })); // nothing to let go: the depth stays
    expect(slider.value).toBe('3');
    fireEvent.change(slider, { target: { value: '5' } });
    expect(seen(SVC)).toBe('seen');
    expect(drawn.length).toBe(pictures);
  });

  it("reads a document with the findings on it, one citing it from elsewhere told apart", async () => {
    await drawnView();
    click('doc:docs/faq.md');
    expect(await screen.findByText('health_findings {"count":2,"block":1,"advise":1}')).toBeTruthy();
    const cited = screen.getByText(/c1 title/).closest('button') as HTMLButtonElement;
    expect(cited.textContent).toContain('health_cited_here · health_problem_in PRD.md:9');
    fireEvent.click(cited);
    expect(await screen.findByText(/c1 message/)).toBeTruthy();
    expect(seen('finding:c1')).toBe('seen');
  });

  it('lights the document of a finding the graph does not hold yet, and says so', async () => {
    await drawnView('finding:new', 'sec:docs/PRD.md#other');
    expect(screen.getByText('graph_finding_absent')).toBeTruthy();
    expect([seen('doc:docs/PRD.md'), seen('doc:docs/far.md')]).toEqual(['seen', 'shade']);
  });

  it('finds a node by search and lights it', async () => {
    service.search = () => ({
      fetch: () => Promise.resolve({ answer: { hits: [{ key: 'sec:docs/PRD.md#other', type: 'section', name: 'Other', path: 'docs/PRD.md' }] } }),
    });
    await drawnView();
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'other' } });
    fireEvent.click(screen.getByText('graph_find'));
    expect(await screen.findByText('docs/PRD.md')).toBeTruthy(); // the document of the section found
    fireEvent.click(screen.getByTitle('sec:docs/PRD.md#other'));
    expect(await screen.findByText('text of sec:docs/PRD.md#other')).toBeTruthy();
    expect([seen('doc:docs/PRD.md'), seen('doc:docs/far.md')]).toEqual(['seen', 'shade']); // folded into its document
  });

  it('lights where the documents speak of a concept, and draws those of several documents when asked to', async () => {
    const key = 'concept:x:retention';
    const said = (path: string, section: string, line: number) => ({
      key: `fact:${path}`, concept: key, subject: 'retention', aspect: 'length', value: '30 days', status: 'active', quote: 'kept', path, line, line_end: line, section,
    });
    service.search = vi.fn(() => ({ fetch: (q: { types: string[] }) => {
      expect(q.types).not.toContain('fact');
      return Promise.resolve({ answer: { hits: [{ key, type: 'concept', name: 'retention' }] } });
    } }));
    service.facts = () => ({
      fetch: () => Promise.resolve({ answer: { key, name: 'retention', named_in: [], facts: [said('docs/PRD.md', 'sec:docs/PRD.md#keep', 9), said('docs/faq.md', 'sec:docs/faq.md#how-long', 5)] } }),
    });
    service.sharedConcepts = vi.fn(() => ({
      fetch: () => Promise.resolve({ answer: { concepts: [{ key, name: 'retention', facts: 2, documents: ['docs/PRD.md', 'docs/faq.md'] }] } }),
    }));
    await drawnView();
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'retention' } });
    fireEvent.click(screen.getByText('graph_find'));
    fireEvent.click(await screen.findByTitle(key));
    await waitFor(() => expect(seen('doc:docs/far.md')).toBe('shade'));
    // its documents, the sections with its facts and the contradiction about it
    for (const k of ['doc:docs/PRD.md', 'sec:docs/PRD.md#keep', 'doc:docs/faq.md', 'finding:c1']) expect(seen(k)).toBe('seen');
    expect(service.sharedConcepts).not.toHaveBeenCalled();
    const before = drawn.length;
    fireEvent.click(screen.getByLabelText(/filter_concepts/));
    await waitFor(() => expect(drawn.length).toBeGreaterThan(before));
    expect(last().settings.nodeReducer(key, { kind: 'concept', label: 'retention' }).highlighted).toBe(true);
  });

  it('draws the facts when asked to, and reads one chosen', async () => {
    const f = { key: 'fact:1', concept: 'concept:x:a', subject: 'a', aspect: 'size', value: '5', status: 'active', path: 'docs/PRD.md', line: 9, section: 'sec:docs/PRD.md#keep' };
    service.factMap = vi.fn(() => ({ fetch: () => Promise.resolve({ answer: { facts: [f] } }) }));
    await drawnView();
    expect(service.factMap).not.toHaveBeenCalled(); // off at first
    const before = drawn.length;
    fireEvent.click(screen.getByLabelText(/filter_facts/));
    await waitFor(() => expect(drawn.length).toBeGreaterThan(before));
    click('fact:1');
    expect(await screen.findByText('text of fact:1')).toBeTruthy();
    expect([seen('sec:docs/PRD.md#keep'), seen('doc:docs/far.md')]).toEqual(['seen', 'shade']);
  });

  it('opens the drawn nodes from a list with the keyboard, the focused one lit as by a hover', async () => {
    await drawnView();
    fireEvent.click(screen.getByText('graph_list'));
    const far = screen.getByText('Far').closest('button') as HTMLButtonElement;
    act(() => far.focus());
    expect(last().settings.nodeReducer('doc:docs/far.md', { label: 'Far', kind: 'document' }).highlighted).toBe(true);
    fireEvent.click(far);
    expect(await screen.findByText('text of doc:docs/far.md')).toBeTruthy();
  });

  it('leaves the wheel to the page, and zooms with Ctrl', async () => {
    await drawnView();
    const canvas = screen.getByRole('img');
    const zoomed = vi.fn();
    const layer = canvas.appendChild(document.createElement('canvas'));
    layer.addEventListener('wheel', zoomed); // as sigma listens
    const page = new WheelEvent('wheel', { deltaY: -100, bubbles: true, cancelable: true });
    layer.dispatchEvent(page);
    expect([zoomed.mock.calls.length, page.defaultPrevented]).toEqual([0, false]);
    layer.dispatchEvent(new WheelEvent('wheel', { deltaY: -100, bubbles: true, cancelable: true, ctrlKey: true }));
    expect(zoomed).toHaveBeenCalledTimes(1);
  });

  it('says the graph is not built yet, or why its types could not be read', async () => {
    const { rerender } = render(<GraphView projectId="p1" start={null} counts={{}} t={t} />);
    expect(screen.getByText('graph_empty')).toBeTruthy();
    const retry = vi.fn();
    rerender(<GraphView projectId="p1" start={null} counts={null} countsError="ontology down" onRetryCounts={retry} t={t} />);
    expect(screen.getByText('ontology down')).toBeTruthy();
    fireEvent.click(screen.getByText('refresh'));
    expect(retry).toHaveBeenCalled();
    // only the counts name the types: without them the fact layer would come too
    expect(service.overview).not.toHaveBeenCalled();
  });

  it('says a node is not in the graph when the gear answers 404', async () => {
    service.neighbors = () => ({ fetch: () => Promise.reject(new Error('404 not found')) });
    await drawnView('doc:missing.md');
    expect(await screen.findByText('graph_not_in_graph')).toBeTruthy();
    expect(screen.getByText('graph_off_picture')).toBeTruthy();
  });
});
