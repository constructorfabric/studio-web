/**
 * Project › Spec graph › Graph: the project's spec graph around one node, drawn
 * as the Studio domain model's relations are (admin-mfe `DomainModelRelations`):
 * the node in the middle, what points at it on the left, what it points at on
 * the right, a judge's conclusion as a dashed line. Choosing a neighbour
 * centres on it; Back walks the way taken. A node is found by search, or opened
 * from a finding ("Show in graph"). Below the map: the node's own passage, and
 * each judge's conclusion with its quote and provenance.
 *
 * Two more pictures of the same graph, drawn by sigma.js: **Depth**, everything
 * up to 2-4 hops from the node (a slider), laid out by ForceAtlas2; and **Whole
 * graph**, every node, as one island per community, coloured by type or by
 * community. Sections fold into their documents unless asked for. Before
 * the first index run the graph is empty, and the view says so.
 */

import React, { useEffect, useMemo, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Skeleton } from '@gears-frontx/ui-kit';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { DocumentFindings, GraphNode, Neighbors, Picture, PictureNode, SearchHit } from '../../api/types';
import { foldSections } from '../../model/collapse';
import { documentOf, kindOf, label, side, type Side } from '../../model/graph';
import { findingsOn, linksIntoSections, meaningful, signals } from '../../model/health';
import { FindingsGraph } from './FindingsGraph';
import { NodeHealth } from './NodeHealth';
import { GraphCanvas, type Colouring } from './GraphCanvas';
import { useSpecGraphTranslations } from '../../i18n';
import styles from './SpecGraphScreen.module.css';
import { refusalText } from '@constructor-studio/mfe-shared';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

// The gear's own sentence (a 503 names what to configure), not the transport's status line.
const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));
const fit = (s: string, n: number) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

const ROW = 34;
const WIDTH = 1040;
const BOX_W = 300;
const CENTER_W = 300;

interface Centred {
  key: string;
  node: GraphNode | null;
  neighbors: Neighbors;
  /** The node and its neighbours by key, with their names (headings) and types: one hop of the graph. */
  names: Map<string, PictureNode>;
  /** A document's: how many places outside it link to each of its sections. */
  /** Links into a document's sections from elsewhere; null when that read failed (unknown, not none). */
  inbound: Map<string, number> | null;
}

/** An optional answer: null when the call fails or the gear lacks it. */
const attempt = <T,>(call: () => Promise<T>): Promise<T | null> => {
  try {
    return call().catch(() => null);
  } catch {
    return Promise.resolve(null);
  }
};

export type GraphMode = 'neighbours' | 'depth' | 'whole' | 'findings';
export const DEPTH = { min: 2, max: 4, start: 2 };
const FACT_LAYER = ['fact', 'concept'];

/** A 404 from the gear: the key is not in the project's graph (not built yet, or gone). */
const missing = (e: unknown) => /\b404\b|not in the project's graph|not found/i.test(message(e));

export const GraphView: React.FC<{
  projectId: string;
  start: string | null;
  t: Text;
  /** How many nodes the project's graph holds, by type (the ontology's counts); null while unknown. */
  counts?: Record<string, number> | null;
  /** Why the counts could not be read, and a way to read them again: Whole needs them. */
  countsError?: string | null;
  onRetryCounts?: () => void;
}> = ({ projectId, start, t, counts = null, countsError = null, onRetryCounts }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [trail, setTrail] = useState<string[]>(start ? [start] : []);
  const [centred, setCentred] = useState<Centred | null>(null);
  const [query, setQuery] = useState('');
  const [hits, setHits] = useState<SearchHit[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  // a failed search, said in every mode (the error above is the centred node's read, in Neighbours)
  const [searchError, setSearchError] = useState<string | null>(null);
  const [mode, setMode] = useState<GraphMode>('neighbours');
  const [depth, setDepth] = useState(DEPTH.start);
  const [fold, setFold] = useState(true);
  const [colouring, setColouring] = useState<Colouring>('cluster');
  const [picture, setPicture] = useState<{ ask: string; picture: Picture | null; error?: string } | null>(null);
  // the project's stored findings, for the findings on the centred node
  const [stored, setStored] = useState<DocumentFindings[] | null>(null);
  const current = trail.length ? trail[trail.length - 1] : null;
  const total = counts ? Object.values(counts).reduce((a, b) => a + b, 0) : null;
  const empty = total === 0;

  // Depth and Whole graph: one picture per (mode, centre, depth). Whole waits for the counts: it asks
  // for every type but the fact layer, and only the counts name the types.
  const ask = mode === 'depth' && current ? `depth|${current}|${depth}` : mode === 'whole' && counts ? 'whole' : null;
  useEffect(() => {
    if (!ask || empty) return undefined;
    let live = true;
    // the model's fact layer (facts, concepts) is thousands of nodes: the whole graph leaves it out
    const everyType = counts ? Object.keys(counts).filter((k) => !FACT_LAYER.includes(k)).join(',') : '';
    const fetching =
      mode === 'depth' && current
        ? api.subgraph({ projectId, key: current, depth, types: '' }).fetch({ staleTime: 0 })
        : api.overview({ projectId, types: everyType }).fetch({ staleTime: 0 });
    fetching
      .then((r) => live && setPicture({ ask, picture: r.answer }))
      .catch((e: unknown) =>
        live && setPicture({ ask, picture: null, error: missing(e) ? t('graph_not_in_graph') : message(e) })
      );
    return () => {
      live = false;
    };
  }, [api, projectId, ask, empty]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (mode !== 'neighbours' || empty) return undefined;
    let live = true;
    // a failed read leaves them unknown: the node then says nothing about its findings
    void attempt(() => api.findings({ projectId }).fetch({ staleTime: 0 })).then((r) => live && setStored(r?.items ?? null));
    return () => {
      live = false;
    };
  }, [api, projectId, mode, empty]);

  useEffect(() => {
    if (!current || mode !== 'neighbours' || empty) return undefined;
    let live = true;
    Promise.all([
      api
        .node({ projectId, key: current })
        .fetch({ staleTime: 0 })
        .then((r) => r.answer)
        .catch(() => null),
      api.neighbors({ projectId, key: current }).fetch({ staleTime: 0 }),
      // one hop with names: the neighbours' headings instead of their slugs
      attempt(() => api.subgraph({ projectId, key: current, depth: 1, types: '' }).fetch({ staleTime: 0 })),
      // a document's sections and who links to them from elsewhere
      current.startsWith('doc:')
        ? attempt(() =>
            api.subgraph({ projectId, key: current, depth: 2, types: 'document,section' }).fetch({ staleTime: 0 }),
          )
        : Promise.resolve(null),
    ])
      .then(([node, n, near, around]) => {
        if (!live) return;
        const names = new Map((near?.answer.nodes ?? []).map((x) => [x.key, x]));
        const inbound = current.startsWith('doc:') && !around ? null : linksIntoSections(current, around?.answer ?? null);
        setCentred({ key: current, node, neighbors: n.answer, names, inbound });
        setError(null);
      })
      .catch((e: unknown) => live && setError(missing(e) ? t('graph_not_in_graph') : message(e)));
    return () => {
      live = false;
    };
  }, [api, projectId, current, mode, empty]); // eslint-disable-line react-hooks/exhaustive-deps

  const open = (key: string) => {
    setHits(null);   // the picture or the map takes the place of the hits
    setTrail((tr) => (tr[tr.length - 1] === key ? tr : [...tr, key]));
  };
  /** From a picture: Whole graph opens the node to a depth; Depth centres on it. */
  const openFromPicture = (key: string) => {
    open(key);
    if (mode === 'whole' || mode === 'findings') setMode('depth');
  };
  const search = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!query.trim()) return;
    try {
      const r = await api.search(projectId).fetch({ query: query.trim(), limit: 10 });
      setHits(Array.isArray(r.answer) ? r.answer : (r.answer.hits ?? []));
      setSearchError(null);
    } catch (err) {
      setSearchError(message(err));
    }
  };

  const shown = centred && centred.key === current ? centred : null;
  const pic = picture && picture.ask === ask ? picture : null;
  const source = pic?.picture ?? null;
  // one drawn picture per source and fold: a new object each render would rebuild the canvas and its camera
  const drawn = useMemo(() => (source ? (fold ? foldSections(source) : source) : null), [source, fold]);
  if (empty) {
    return <p className={styles.muted}>{t('graph_empty')}</p>;
  }
  const centreKey = current && fold && drawn ? (drawn.nodes.some((n) => n.key === current) ? current : `doc:${documentOf(current) ?? ''}`) : current ?? undefined;
  return (
    <>
      <div className={styles.modes} role="group" aria-label={t('graph_mode')}>
        {(['neighbours', 'depth', 'whole', 'findings'] as const).map((m) => (
          <Button key={m} size="sm" variant={mode === m ? undefined : 'outline'} onClick={() => setMode(m)}>
            {t(`graph_mode_${m}`)}
          </Button>
        ))}
        {mode === 'depth' && (
          <label className={styles.slider}>
            {t('graph_depth', { depth })}
            <input
              type="range"
              min={DEPTH.min}
              max={DEPTH.max}
              step={1}
              value={depth}
              onChange={(e) => setDepth(Number(e.target.value))}
              aria-label={t('graph_depth', { depth })}
            />
          </label>
        )}
        {(mode === 'depth' || mode === 'whole') && (
          <label className={styles.radio}>
            <input type="checkbox" checked={fold} onChange={(e) => setFold(e.target.checked)} />
            {t('graph_fold')}
          </label>
        )}
        {mode === 'whole' && (
          <label className={styles.radio}>
            {t('graph_colour')}
            <select className={styles.input} value={colouring} onChange={(e) => setColouring(e.target.value as Colouring)}>
              <option value="cluster">{t('graph_colour_cluster')}</option>
              <option value="type">{t('graph_colour_type')}</option>
            </select>
          </label>
        )}
      </div>
      <p className={styles.muted}>{t(`graph_hint_${mode}`)}</p>
      <form className={styles.setup} onSubmit={(e) => void search(e)}>
        <label className={styles.baseField}>
          {t('graph_search')}
          <input className={styles.input} value={query} onChange={(e) => setQuery(e.target.value)} />
        </label>
        <Button type="submit" variant="outline" disabled={!query.trim()}>
          {t('graph_find')}
        </Button>
        {trail.length > 1 && (
          <Button type="button" variant="ghost" onClick={() => setTrail((tr) => tr.slice(0, -1))}>
            {t('graph_back')}
          </Button>
        )}
      </form>
      {searchError && <p className={styles.error}>{searchError}</p>}
      {hits && (
        <div className={styles.hits}>
          {hits.length === 0 && <span className={styles.muted}>{t('nothing')}</span>}
          {hits.map((h) => (
            <button key={h.key} type="button" className={styles.hit} onClick={() => openFromPicture(h.key)} title={h.key}>
              <code>{label(h.key)}</code>
              {h.name && <span>{h.name}</span>}
              {documentOf(h.key, h.path) && h.type !== 'document' && (
                <span className={styles.muted}>{documentOf(h.key, h.path)}</span>
              )}
            </button>
          ))}
        </div>
      )}
      {mode === 'neighbours' && (
        <>
          {error && <p className={styles.error}>{error}</p>}
          {!current && <p className={styles.muted}>{t('graph_hint')}</p>}
          {current && !shown && !error && <Skeleton className={styles.skeleton} />}
          {shown && (
            <GraphMap key={shown.key} projectId={projectId} centred={shown} stored={stored} onOpen={open} t={t} />
          )}
        </>
      )}
      {mode === 'findings' && <FindingsGraph projectId={projectId} onOpen={openFromPicture} t={t} />}
      {mode === 'depth' && !current && <p className={styles.muted}>{t('graph_hint')}</p>}
      {((ask && !pic) || (mode === 'whole' && !counts && !countsError)) && <Skeleton className={styles.skeleton} />}
      {mode === 'whole' && !counts && countsError && (
        <div className={styles.rowActions}>
          <p className={styles.error}>{countsError}</p>
          {onRetryCounts && (
            <Button size="sm" variant="outline" onClick={onRetryCounts}>
              {t('refresh')}
            </Button>
          )}
        </div>
      )}
      {pic?.error && <p className={styles.error}>{pic.error}</p>}
      {drawn && (
        <>
          {drawn.truncated && <p className={styles.muted}>{t('graph_picture_truncated')}</p>}
          <GraphCanvas
            picture={drawn}
            layout={mode === 'whole' ? 'islands' : 'around'}
            centre={mode === 'depth' ? centreKey : undefined}
            colouring={mode === 'whole' ? colouring : 'type'}
            onOpen={openFromPicture}
            t={t}
          />
        </>
      )}
    </>
  );
};

/** The row that folds a document's sections into one, or shows them all. */
const SECTIONS = '§sections';

const GraphMap: React.FC<{
  projectId: string;
  centred: Centred;
  stored: DocumentFindings[] | null;
  onOpen: (key: string) => void;
  t: Text;
}> = ({ projectId, centred, stored, onOpen, t }) => {
  const { key, node, neighbors, names, inbound } = centred;
  const [allSections, setAllSections] = useState(false);
  // a section with findings chosen on the map (its findings listed), and the sections of the finding in hand
  const [at, setAt] = useState<string | null>(null);
  const [lit, setLit] = useState<string[] | null>(null);
  const findings = findingsOn(key, neighbors, stored ?? []);
  const type = names.get(key)?.type ?? node?.type ?? (key.startsWith('doc:') ? 'document' : key.startsWith('sec:') ? 'section' : null);
  const said = signals(type, neighbors, inbound ? [...inbound.values()].reduce((a, b) => a + b, 0) : null);
  const into = inbound ?? new Map<string, number>();

  // a section with something on it: the findings citing it, the links into it from elsewhere
  const findingsAt = new Map<string, number>();
  for (const p of findings) for (const k of p.sections) findingsAt.set(k, (findingsAt.get(k) ?? 0) + 1);
  // a document's sections fold into one row; the ones with something on them stay
  const sections = neighbors.out.has_section ?? [];
  const fold = sections.length > 0;
  const kept = sections.filter((k) => findingsAt.has(k) || into.has(k));
  const out = fold && !allSections ? { ...neighbors.out, has_section: kept } : neighbors.out;
  const lineOf = (k: string) => names.get(k)?.line;
  const left = side(neighbors.in ?? {}, neighbors.judged.filter((j) => j.from && j.from !== key), 'in', 12, lineOf);
  const right0 = side(out, neighbors.judged.filter((j) => j.to && j.to !== key), 'out', allSections ? 1000 : 12, lineOf);
  const right = fold
    ? { shown: [...right0.shown, { key: SECTIONS, edge: 'has_section', judged: false }], more: right0.more }
    : right0;
  const rows = Math.max(left.shown.length + (left.more ? 1 : 0), right.shown.length + (right.more ? 1 : 0), 1);
  const height = rows * ROW + 40;
  const cy = height / 2;
  const cx = WIDTH / 2;
  const yOf = (i: number, n: number) => cy - ((n - 1) * ROW) / 2 + i * ROW;
  const p = node?.payload ?? {};
  const file = p.path ?? documentOf(key);
  const where = file ? `${file}${p.line ? `:${p.line}` : ''}` : null;

  /** A neighbour's name: a section's heading, an item's or a document's title; its key's label without one. */
  const nameOf = (k: string) => {
    const n = names.get(k)?.name;
    if (!n) return label(k);
    return k.startsWith('sec:') ? `§ ${n}` : n;
  };
  /** What the box says on its right: the edge, or for a kept section why it stayed. */
  const noteOf = (s: Side) => {
    if (s.key === SECTIONS) return '';
    if (s.edge === 'has_section' && findingsAt.has(s.key)) return t('graph_section_findings', { count: findingsAt.get(s.key) ?? 0 });
    if (s.edge === 'has_section' && into.has(s.key)) return t('graph_section_linked', { count: into.get(s.key) ?? 0 });
    return s.edge;
  };

  const row = (s: Side, i: number, n: number, x: number, anchorX: number) => {
    const y = yOf(i, n);
    const fold = s.key === SECTIONS;
    // a section with findings lists them above; any other box centres on its node
    const pick = !fold && findingsAt.has(s.key);
    const go = () => (fold ? setAllSections((a) => !a) : pick ? setAt((a) => (a === s.key ? null : s.key)) : onOpen(s.key));
    const text = fold
      ? allSections
        ? t('graph_sections_open')
        : t('graph_sections_folded', { count: sections.length })
      : nameOf(s.key);
    return (
      <g
        key={`${s.edge}|${s.key}`}
        className={styles.graphNode}
        data-kind={fold ? 'fold' : kindOf(s.key)}
        data-meaning={meaningful(s.edge) || s.judged ? 'yes' : undefined}
        data-lit={at === s.key || lit?.includes(s.key) ? 'yes' : undefined}
        onClick={go}
        role="button"
        tabIndex={0}
        aria-expanded={fold ? allSections : undefined}
        onKeyDown={(e) => e.key === 'Enter' && go()}
      >
        <title>
          {fold
            ? text
            : pick
              ? t('graph_section_pick', { section: names.get(s.key)?.name ?? s.key })
              : `${s.edge}: ${names.get(s.key)?.name ?? s.key} (${s.key})`}
        </title>
        <line
          x1={anchorX}
          y1={y}
          x2={x < cx ? cx - CENTER_W / 2 : cx + CENTER_W / 2}
          y2={cy}
          className={s.judged ? styles.graphJudged : meaningful(s.edge) ? styles.graphMeaning : styles.graphEdge}
        />
        <rect x={x} y={y - 13} width={BOX_W} height={26} rx={6} />
        <text x={x + 8} y={y + 4}>
          {fit(text, fold ? 40 : 30)}
        </text>
        {/* the edge's type inside the box, so it never crosses a line */}
        <text x={x + BOX_W - 6} y={y + 4} className={styles.graphEdgeLabel} textAnchor="end">
          {fit(noteOf(s), 18)}
        </text>
      </g>
    );
  };

  return (
    <Card className={styles.document}>
      <CardHeader>
        <CardTitle className={styles.path} title={key}>
          {node?.name ?? label(key)}
        </CardTitle>
      </CardHeader>
      <CardContent className={styles.list}>
        <div className={styles.chips}>
          <Badge variant="outline">{kindOf(key)}</Badge>
          {p.kind && <Badge variant="secondary">{p.kind}</Badge>}
          {where && <code>{where}</code>}
          {neighbors.truncated && <Badge variant="warning">{t('graph_truncated')}</Badge>}
        </div>
        <NodeHealth
          projectId={projectId}
          findings={findings}
          findingsUnknown={stored === null}
          signals={said}
          onOpen={onOpen}
          at={at ? { key: at, name: nameOf(at) } : null}
          onClearAt={() => setAt(null)}
          onLight={setLit}
          t={t}
        />
        <div className={styles.graphScroll}>
          <svg
            className={styles.graph}
            viewBox={`0 0 ${WIDTH} ${height}`}
            width={WIDTH}
            height={height}
            role="img"
            aria-label={t('graph_map')}
          >
            {left.shown.map((s, i, a) => row(s, i, a.length + (left.more ? 1 : 0), 10, 10 + BOX_W))}
            {left.more > 0 && (
              <text x={18} y={yOf(left.shown.length, left.shown.length + 1) + 4} className={styles.graphEdgeLabel}>
                {t('graph_more', { count: left.more })}
              </text>
            )}
            {right.shown.map((s, i, a) => row(s, i, a.length + (right.more ? 1 : 0), WIDTH - 10 - BOX_W, WIDTH - 10 - BOX_W))}
            {right.more > 0 && (
              <text x={WIDTH - BOX_W} y={yOf(right.shown.length, right.shown.length + 1) + 4} className={styles.graphEdgeLabel}>
                {t('graph_more', { count: right.more })}
              </text>
            )}
            <g className={styles.graphCenter}>
              <rect x={cx - CENTER_W / 2} y={cy - 20} width={CENTER_W} height={40} rx={8} />
              <text x={cx} y={cy + 5} textAnchor="middle">
                {fit(names.get(key)?.name ?? label(key), 36)}
              </text>
            </g>
          </svg>
        </div>
        <p className={styles.muted}>{t('graph_legend')}</p>
        {(p.quote || p.text) && <pre className={styles.thread}>{p.text ?? p.quote}</pre>}
        {neighbors.judged.length > 0 && (
          <>
            <strong>{t('graph_judged')}</strong>
            <ul className={styles.related}>
              {neighbors.judged.map((j, i) => (
                <li key={`${j.edge}|${j.from ?? ''}|${j.to ?? ''}|${i}`}>
                  <code>{j.edge}</code> {label(j.from ?? key)} → {label(j.to ?? key)}
                  {(j.realized || j.built) && <Badge variant="info">{j.realized ?? j.built}</Badge>}
                  {j.quote && (
                    <span className={styles.quote}>
                      {' '}— {j.path ? `${j.path}${j.lines ? `:${j.lines}` : ''} ` : ''}«{j.quote}»
                    </span>
                  )}
                  {j.by?.model && <span className={styles.rule}> · {j.by.model}</span>}
                </li>
              ))}
            </ul>
          </>
        )}
      </CardContent>
    </Card>
  );
};
