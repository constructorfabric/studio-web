/**
 * Project › Spec graph › Graph: the project's graph and every finding on it, one picture for the
 * problems the rules find and those a model finds. Its documents, the sections findings cite,
 * requirements, design elements and decisions are drawn quiet; the findings in their family's
 * colour, linked to what they cite.
 *
 * How much is seen: **Depth**, a slider from 1 step to the whole graph, counted from the chosen
 * node, which the graph is then drawn around, or with nothing chosen from every finding shown; and
 * the filters (GraphFilters), by node type and by kind of finding.
 *
 * A node chosen, on the graph, by search, from the list beside it or with Show in graph on a
 * finding, lights up with what it is linked to while the rest stays in shade, and is read in the
 * panel: a finding with both passages and Real / Dismiss / Label, any other node with its findings,
 * its links and its passage (NodePanel). With nothing chosen the panel lists the findings shown.
 */

import React, { useEffect, useMemo, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Button, Skeleton } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { Facts, Picture, SearchHit } from '../../api/types';
import { decide, documentsInOrder, type Decided } from '../../model/findings';
import { documentOf, label } from '../../model/graph';
import { contradictionsOf } from '../../model/health';
import type { NodeAttrs } from '../../model/picture';
import { around, fingerprintOf, hiddenOf, known, onPicture, findingKey, sceneOf, switchesOf, within, withConcepts, withFacts } from '../../model/scene';
import { useSpecGraphTranslations } from '../../i18n';
import { findingActions, storedFindings } from './decisions';
import { FindingRow } from './FindingCard';
import { GraphCanvas, type Colouring, type NodeTip } from './GraphCanvas';
import { findingTip } from './findingTip';
import { GraphFilters } from './GraphFilters';
import { typeName } from './kinds';
import { ConceptPanel } from './ConceptPanel';
import { FindingLine } from './FindingLine';
import { NodePanel } from './NodePanel';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

// The gear's own sentence (a 503 names what to configure), not the transport's status line.
const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));

/** The slider's last stop, after 1 to 4 steps: the whole graph. */
const WHOLE = 5;
/** The model's facts are thousands of nodes; what they found is drawn as findings. */
const FACT_LAYER = ['fact', 'concept'];
/** What is hidden at first. */
const HIDDEN = ['dismissed'];

/** What a model read, drawn on the graph when asked for and read then. */
function useLayer<T>(read: () => Promise<T[]>) {
  const [on, setOn] = useState(false);
  const [items, setItems] = useState<T[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!on || items) return undefined;
    let live = true;
    read()
      .then((r) => live && setItems(r))
      .catch((e: unknown) => {
        if (!live) return;
        setError(message(e));
        setOn(false);
      });
    return () => {
      live = false;
    };
  }, [on, items]); // eslint-disable-line react-hooks/exhaustive-deps
  const turn = (next: boolean) => {
    setError(null);
    setOn(next);
  };
  return { on, items, error, turn, shown: on ? items : null, reading: on && !items };
}

export const GraphView: React.FC<{
  projectId: string;
  /** What to open on: a finding (`finding:<fingerprint>`) or a node. */
  start: string | null;
  /** Where the finding of `start` sits, for one the graph does not hold yet. */
  startAt?: string | null;
  t: Text;
  /** How many nodes the project's graph holds, by type (the ontology's counts); null while unknown. */
  counts?: Record<string, number> | null;
  /** Why the counts could not be read, and a way to read them again: they name the types to ask for. */
  countsError?: string | null;
  onRetryCounts?: () => void;
}> = ({ projectId, start, startAt = null, t, counts = null, countsError = null, onRetryCounts }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [graph, setGraph] = useState<Picture | null>(null);
  const [error, setError] = useState<string | null>(null);
  // the project's findings; null when they could not be read
  const [stored, setStored] = useState<Decided | null>(null);
  const [allSections, setAllSections] = useState(false);
  const [depth, setDepth] = useState<number>(WHOLE);
  const [colouring, setColouring] = useState<Colouring>('finding');
  const [off, setOff] = useState<ReadonlySet<string>>(() => new Set(HIDDEN));
  const [problemsOnly, setProblemsOnly] = useState(false);
  // the nodes chosen, the last one in hand: Back walks the way taken
  const [trail, setTrail] = useState<string[]>(start ? [start] : []);
  // grows when the camera should go to the chosen node: chosen beside the graph, not on it
  const [reveal, setReveal] = useState(start ? 1 : 0);
  const concepts = useLayer(() => api.sharedConcepts({ projectId }).fetch({ staleTime: 0 }).then((r) => r.answer.concepts));
  const allFacts = useLayer(() => api.factMap({ projectId }).fetch({ staleTime: 0 }).then((r) => r.answer.facts));
  // the facts of the concept in the panel
  const [facts, setFacts] = useState<Facts | null>(null);
  const [query, setQuery] = useState('');
  const [hits, setHits] = useState<SearchHit[] | null>(null);
  const [searchError, setSearchError] = useState<string | null>(null);

  const total = counts ? Object.values(counts).reduce((a, b) => a + b, 0) : null;
  const empty = total === 0;
  const types = counts
    ? Object.keys(counts)
        .filter((k) => !FACT_LAYER.includes(k))
        .join(',')
    : null;
  useEffect(() => {
    if (types === null || empty) return undefined;
    let live = true;
    api
      .overview({ projectId, types })
      .fetch({ staleTime: 0 })
      .then((r) => live && setGraph(r.answer))
      .catch((e: unknown) => live && setError(message(e)));
    storedFindings(api, projectId)
      .then((r) => live && setStored(r))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [api, projectId, types, empty]);

  const found = useMemo(() => known(stored?.open ?? [], stored?.dismissed ?? []), [stored]);
  // laid out once per picture: a decision or a filter only hides, so the graph stays where it was
  const scene = useMemo(() => (graph ? sceneOf(graph, allSections) : null), [graph, allSections]);
  const whole = useMemo(() => {
    const p = scene && concepts.shown ? withConcepts(scene, concepts.shown) : scene;
    return p && allFacts.shown ? withFacts(p, allFacts.shown) : p;
  }, [scene, concepts.shown, allFacts.shown]);
  const asked = trail.length ? trail[trail.length - 1] : null;
  // a finding the graph does not hold yet (made since the last index): the place it is in instead
  const absent = !!whole && !!asked && !!fingerprintOf(asked) && !onPicture(whole, asked);
  const chosen = absent && asked === start ? startAt : asked;
  const at = whole && chosen ? onPicture(whole, chosen) : null;
  const centre = depth < WHOLE ? at : null;
  const picture = useMemo(() => (whole && centre ? around(whole, centre, depth) : whole), [whole, centre, depth]);
  const hidden = useMemo(() => {
    if (!picture) return new Set<string>();
    const out = hiddenOf(picture, found, off, problemsOnly);
    // nothing chosen: the steps are counted from the findings shown, and the rest is only hidden,
    // so the graph stays where it was
    if (!centre && depth < WHOLE) {
      const findings = picture.nodes.map((n) => n.key).filter((k) => fingerprintOf(k) && !out.has(k));
      const near = within(picture, findings, depth);
      for (const n of picture.nodes) if (!near.has(n.key)) out.add(n.key);
    }
    // the node in hand shows whatever the filters say
    if (at) out.delete(at);
    return out;
  }, [picture, found, off, problemsOnly, at, centre, depth]);

  // a concept in hand: where the documents speak of it, and the contradictions there
  const lit = useMemo(() => {
    if (!picture || !facts || facts.key !== chosen) return null;
    const keys = [
      ...facts.facts.flatMap((f) => [f.key, `doc:${f.path}`, ...(f.section ? [f.section] : [])]),
      ...facts.named_in.map((s) => s.key),
      ...contradictionsOf(facts.facts, stored?.open ?? []).map((c) => findingKey(c.finding.id)),
    ];
    return new Set(keys.map((k) => onPicture(picture, k)).filter((k) => k !== null));
  }, [picture, facts, chosen, stored]);

  if (empty) return <p className={styles.muted}>{t('graph_empty')}</p>;
  if (error) return <p className={styles.error}>{error}</p>;
  if (!counts && countsError)
    return (
      <div className={styles.rowActions}>
        <p className={styles.error}>{countsError}</p>
        {onRetryCounts && (
          <Button size="sm" variant="outline" onClick={onRetryCounts}>
            {t('refresh')}
          </Button>
        )}
      </div>
    );
  if (!whole || !picture || !graph) return <Skeleton className={styles.skeleton} />;

  const choose = (key: string, look = false) => {
    setHits(null);
    setTrail((tr) => (tr[tr.length - 1] === key ? tr : [...tr, key]));
    if (look) setReveal((n) => n + 1);
  };
  const beside = (key: string) => choose(key, true);
  const clear = () => {
    setTrail([]);
    if (centre) setDepth(WHOLE);
  };
  const search = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!query.trim()) return;
    try {
      // a concept leads to its facts, which would fill the list with one line each
      const among = Object.keys(counts ?? {}).filter((k) => k !== 'fact');
      const r = await api.search(projectId).fetch({ query: query.trim(), limit: 10, types: among });
      setHits(Array.isArray(r.answer) ? r.answer : (r.answer.hits ?? []));
      setSearchError(null);
    } catch (err) {
      setSearchError(message(err));
    }
  };
  const flip = (tags: string[]) =>
    setOff((was) => {
      const next = new Set(was);
      const on = tags.some((x) => !was.has(x));
      for (const x of tags) if (on) next.add(x);
      else next.delete(x);
      return next;
    });
  const filtered = problemsOnly || [...off].some((x) => !HIDDEN.includes(x));
  const actions = findingActions(api, projectId, (id, to) => setStored((s) => s && decide(s, id, to)));
  const describe = (key: string, a: NodeAttrs): NodeTip => {
    const fp = fingerprintOf(key);
    if (fp) return findingTip(a, found.get(fp), t);
    const on = graphFindings.get(key) ?? 0;
    return {
      title: a.label,
      badge: typeName(a.kind, t),
      lines: [a.path ? `${a.path}${a.line ? `:${a.line}` : ''}` : '', on ? t('tip_node_findings', { count: on }) : ''],
      hint: t('tip_open_node'),
    };
  };
  // the findings shown that cite each node, a document's through its sections
  const graphFindings = new Map<string, number>();
  for (const e of whole.edges)
    if (e.type === 'finding_cites' && !hidden.has(e.from))
      for (const k of new Set([e.to, `doc:${documentOf(e.to) ?? ''}`])) graphFindings.set(k, (graphFindings.get(k) ?? 0) + 1);

  const fp = chosen ? fingerprintOf(chosen) : null;
  const finding = fp ? found.get(fp) : undefined;
  const shownFindings = documentsInOrder(stored?.open ?? []).flatMap((d) =>
    d.findings
      .filter((f) => {
        const key = onPicture(picture, `finding:${f.id}`);
        return !!key && !hidden.has(key);
      })
      .map((f) => ({ path: d.path, finding: f })),
  );
  shownFindings.sort((a, b) => Number(a.finding.gate !== 'block') - Number(b.finding.gate !== 'block'));
  // what the chosen finding is linked to on the picture
  const linked = at && fp ? picture.edges.filter((e) => e.from === at).map((e) => e.to) : [];
  const nameOf = (key: string) => {
    const n = whole.nodes.find((x) => x.key === key)?.name;
    return n ? (key.startsWith('sec:') ? `§ ${n}` : n) : label(key);
  };
  const hasFindings = whole.nodes.some((n) => fingerprintOf(n.key));
  const depthText =
    depth === WHOLE ? t('graph_depth_whole') : t(at ? 'graph_depth_steps' : 'graph_depth_findings', { depth });
  return (
    <>
      <p className={styles.muted}>{t('graph_hint')}</p>
      <div className={styles.graphBar}>
        <form className={styles.modes} onSubmit={(e) => void search(e)}>
          <input
            className={styles.input}
            value={query}
            placeholder={t('graph_search')}
            aria-label={t('graph_search')}
            onChange={(e) => setQuery(e.target.value)}
          />
          <Button type="submit" size="sm" variant="outline" disabled={!query.trim()}>
            {t('graph_find')}
          </Button>
        </form>
        <label className={styles.radio}>
          {t('graph_depth')}
          <input
            type="range"
            className={styles.depth}
            min={1}
            max={WHOLE}
            step={1}
            value={depth}
            disabled={!at && !hasFindings}
            aria-valuetext={depthText}
            onChange={(e) => setDepth(Number(e.target.value))}
          />
          <span className={styles.depthText}>{depthText}</span>
        </label>
        <label className={styles.radio}>
          {t('graph_colour')}
          <select className={styles.input} value={colouring} onChange={(e) => setColouring(e.target.value as Colouring)}>
            <option value="finding">{t('graph_colour_finding')}</option>
            <option value="type">{t('graph_colour_type')}</option>
            <option value="cluster">{t('graph_colour_cluster')}</option>
          </select>
        </label>
        <label className={styles.radio}>
          <input type="checkbox" checked={allSections} onChange={(e) => setAllSections(e.target.checked)} />
          {t('graph_all_sections')}
        </label>
      </div>
      {searchError && <p className={styles.error}>{searchError}</p>}
      {hits && (
        <div className={styles.hits}>
          {hits.length === 0 && <span className={styles.muted}>{t('nothing')}</span>}
          {hits.map((h) => (
            <button key={h.key} type="button" className={styles.hit} onClick={() => beside(h.key)} title={h.key}>
              <code>{h.type === 'concept' ? typeName(h.type, t) : label(h.key)}</code>
              {h.name && <span>{h.name}</span>}
              {documentOf(h.key, h.path) && h.type !== 'document' && (
                <span className={styles.muted}>{documentOf(h.key, h.path)}</span>
              )}
            </button>
          ))}
        </div>
      )}
      <GraphFilters
        switches={switchesOf(picture, found)}
        off={off}
        onFlip={flip}
        problemsOnly={problemsOnly}
        onProblemsOnly={setProblemsOnly}
        layers={[
          ...(counts?.concept
            ? [{ type: 'concept' as const, on: concepts.on, count: concepts.items?.length ?? null, reading: concepts.reading, onChange: concepts.turn }]
            : []),
          ...(counts?.fact
            ? [{ type: 'fact' as const, on: allFacts.on, count: counts.fact, reading: allFacts.reading, onChange: allFacts.turn }]
            : []),
        ]}
        byType={colouring === 'type'}
        onAll={
          filtered
            ? () => {
                setOff(new Set(HIDDEN));
                setProblemsOnly(false);
              }
            : undefined
        }
        t={t}
      />
      {[concepts.error, allFacts.error].map((e) => e && <p key={e} className={styles.error}>{e}</p>)}
      {graph.truncated && <p className={styles.muted}>{t('graph_picture_truncated')}</p>}
      <div className={styles.withPanel}>
        <GraphCanvas
          picture={picture}
          layout={centre ? 'around' : 'islands'}
          centre={centre ?? undefined}
          colouring={colouring}
          onOpen={(key) => choose(key)}
          onClear={centre ? undefined : clear}
          selected={at}
          lit={lit}
          reveal={centre ? 0 : reveal}
          describe={describe}
          hide={hidden}
          t={t}
        />
        <aside className={styles.panel} aria-label={t('graph_panel')}>
          {asked && (
            <div className={styles.rowActions}>
              <Button size="sm" variant="ghost" onClick={clear}>
                ← {t('graph_all_problems')}
              </Button>
              {trail.length > 1 && (
                <Button size="sm" variant="ghost" onClick={() => setTrail((tr) => tr.slice(0, -1))}>
                  {t('graph_back')}
                </Button>
              )}
            </div>
          )}
          {!asked && (
            <>
              <strong>{t('graph_problems', { count: shownFindings.length })}</strong>
              {shownFindings.length === 0 && <p className={styles.muted}>{t('nothing')}</p>}
              <ul className={styles.healthList}>
                {shownFindings.map((p) => (
                  <li key={p.finding.id}>
                    <FindingLine placed={p} onPick={beside} t={t} />
                  </li>
                ))}
              </ul>
            </>
          )}
          {absent && <p className={styles.muted}>{t('graph_finding_absent')}</p>}
          {finding && (
            <>
              <FindingRow key={fp} path={finding.path} finding={finding.finding} t={t} {...actions} />
              {linked.length > 0 && (
                <>
                  <strong>{t('graph_linked')}</strong>
                  <div className={styles.hits}>
                    {linked.map((k) => (
                      <button key={k} type="button" className={styles.hit} title={k} onClick={() => choose(k)}>
                        {nameOf(k)}
                        {k.startsWith('sec:') && <span className={styles.muted}>{label(`doc:${documentOf(k) ?? ''}`)}</span>}
                      </button>
                    ))}
                  </div>
                </>
              )}
            </>
          )}
          {fp && !finding && stored && !absent && <p className={styles.muted}>{t('finding_panel_missing')}</p>}
          {chosen?.startsWith('concept:') && (
            <ConceptPanel key={chosen} projectId={projectId} conceptKey={chosen} stored={stored?.open ?? null} onPick={beside} onRead={setFacts} t={t} />
          )}
          {chosen && !fp && !chosen.startsWith('concept:') && (
            <>
              {!at && <p className={styles.muted}>{t('graph_off_picture')}</p>}
              <NodePanel
                key={chosen}
                projectId={projectId}
                nodeKey={chosen}
                graph={graph}
                stored={stored?.open ?? null}
                onPick={beside}
                t={t}
              />
            </>
          )}
        </aside>
      </div>
    </>
  );
};
