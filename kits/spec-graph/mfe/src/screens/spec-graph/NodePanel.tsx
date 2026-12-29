/**
 * A node chosen on Spec graph › Graph, read beside it: the findings on it first, then what its
 * links say (nothing links here, a decision addresses no requirement…), its own passage, what
 * points at it and what it points at, and the judges' conclusions with their quotes. A finding or a
 * neighbour chosen here is chosen on the graph.
 */

import React, { useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Skeleton } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { DocumentFindings, GraphNode, Neighbors, Picture, PictureNode } from '../../api/types';
import { documentOf, label, side, type Side } from '../../model/graph';
import { findingsOn, linksIntoSections, signals, type Placed } from '../../model/health';
import { familyColour, familyOf } from '../../model/picture';
import { findingKey } from '../../model/scene';
import { useSpecGraphTranslations } from '../../i18n';
import { typeName } from './kinds';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));
/** A 404 from the gear: the key is not in the project's graph (not built yet, or gone). */
const missing = (e: unknown) => /\b404\b|not in the project's graph|not found/i.test(message(e));

/** How many neighbours a side lists before the rest is asked for. */
const FEW = 8;

/** One finding as a line of a list: its family's colour, its gate, its title and where it is. */
export const FindingLine: React.FC<{ placed: Pick<Placed, 'path' | 'finding'> & { own?: boolean }; onPick: (key: string) => void; t: Text }> = ({
  placed: { path, finding, own = true },
  onPick,
  t,
}) => {
  const family = familyOf(finding.rule);
  const line = finding.anchor.line_start;
  return (
    <button
      type="button"
      className={styles.healthFinding}
      title={t('health_finding_open')}
      onClick={() => onPick(findingKey(finding.id))}
    >
      <span className={styles.familyDot} style={{ background: familyColour(family) }} aria-hidden />
      <span className={styles.lineText}>
        <span>
          {finding.gate === 'block' && <Badge variant="destructive">{t('gate_block')}</Badge>} {finding.title}
          {finding.decision?.decision === 'confirmed' && <Badge variant="info">{t('decided_confirmed')}</Badge>}
        </span>
        <span className={styles.muted}>
          {/* the node is the evidence here; the problem sits in another passage */}
          {!own && `${t('health_cited_here')} · ${t('health_problem_in')} `}
          <code>{path ? `${path.split('/').pop()}${line ? `:${line}` : ''}` : t('corpus')}</code> · {t(`family_${family}`)}
        </span>
      </span>
    </button>
  );
};

export const NodePanel: React.FC<{
  projectId: string;
  /** The node's own key in the project's graph. */
  nodeKey: string;
  /** The whole graph as read: its nodes name the neighbours, its links say what points at a document. */
  graph: Picture;
  /** The findings in force; null when they could not be read, and then nothing is said of them. */
  stored: DocumentFindings[] | null;
  onPick: (key: string) => void;
  t: Text;
}> = ({ projectId, nodeKey, graph, stored, onPick, t }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [read, setRead] = useState<{ node: GraphNode | null; neighbors: Neighbors } | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    Promise.all([
      api
        .node({ projectId, key: nodeKey })
        .fetch({ staleTime: 0 })
        .then((r) => r.answer)
        .catch(() => null),
      api.neighbors({ projectId, key: nodeKey }).fetch({ staleTime: 0 }),
    ])
      .then(([node, n]) => live && setRead({ node, neighbors: n.answer }))
      .catch((e: unknown) => live && setError(missing(e) ? t('graph_not_in_graph') : message(e)));
    return () => {
      live = false;
    };
  }, [api, projectId, nodeKey]); // eslint-disable-line react-hooks/exhaustive-deps

  const names = new Map<string, PictureNode>(graph.nodes.map((n) => [n.key, n]));
  const nameOf = (k: string) => {
    const n = names.get(k)?.name;
    if (!n) return label(k);
    return k.startsWith('sec:') ? `§ ${n}` : n;
  };
  if (error) return <p className={styles.error}>{error}</p>;
  if (!read) return <Skeleton className={styles.skeleton} />;
  const { node, neighbors } = read;
  const type = names.get(nodeKey)?.type ?? node?.type ?? null;
  const findings = findingsOn(nodeKey, neighbors, stored ?? []);
  const block = findings.filter((p) => p.finding.gate === 'block').length;
  const into = linksIntoSections(nodeKey, graph);
  const said = signals(type, neighbors, [...into.values()].reduce((a, b) => a + b, 0));
  const p = node?.payload ?? {};
  const file = p.path ?? documentOf(nodeKey);
  const lineOf = (k: string) => names.get(k)?.line;
  const { finding_cites: _in, ...points } = neighbors.in ?? {};
  // the findings are listed above, not again among the links
  const judged = neighbors.judged.filter((j) => j.edge !== 'finding_cites');
  const left = side(points, judged.filter((j) => j.from && j.from !== nodeKey), 'in', Infinity, lineOf);
  const right = side(neighbors.out, judged.filter((j) => j.to && j.to !== nodeKey), 'out', Infinity, lineOf);
  return (
    <>
      {type && (
        <Badge variant="outline" className={styles.kind}>
          {typeName(type, t)}
        </Badge>
      )}
      <strong className={styles.path} title={nodeKey}>
        {node?.name ?? nameOf(nodeKey)}
      </strong>
      <div className={styles.chips}>
        {p.kind && <Badge variant="secondary">{p.kind}</Badge>}
        {file && <code className={styles.path}>{`${file}${p.line ? `:${p.line}` : ''}`}</code>}
        {neighbors.truncated && <Badge variant="warning">{t('graph_truncated')}</Badge>}
      </div>
      {stored && (
        <strong>
          {findings.length
            ? t('health_findings', { count: findings.length, block, advise: findings.length - block })
            : t('health_no_findings')}
        </strong>
      )}
      {findings.length > 0 && (
        <ul className={styles.healthList}>
          {findings.map((x) => (
            <li key={x.finding.id}>
              <FindingLine placed={x} onPick={onPick} t={t} />
            </li>
          ))}
        </ul>
      )}
      {said.length > 0 && (
        <ul className={styles.signals} aria-label={t('health_signals')}>
          {said.map((s) => (
            <li key={s.text} data-tone={s.tone}>
              {/* a gap is told by its mark and words, not by colour alone */}
              {s.tone === 'warn' ? '⚠ ' : ''}
              {t(s.text, { count: s.count ?? 0 })}
            </li>
          ))}
        </ul>
      )}
      {(p.quote || p.text) && <pre className={styles.passage}>{p.text ?? p.quote}</pre>}
      <Links title={t('graph_links_in', { count: left.shown.length })} links={left.shown} nameOf={nameOf} onPick={onPick} t={t} />
      <Links title={t('graph_links_out', { count: right.shown.length })} links={right.shown} nameOf={nameOf} onPick={onPick} t={t} />
      {judged.length > 0 && (
        <>
          <strong>{t('graph_judged')}</strong>
          <ul className={styles.related}>
            {judged.map((j, i) => (
              <li key={`${j.edge}|${j.from ?? ''}|${j.to ?? ''}|${i}`}>
                <code>{j.edge}</code> {nameOf(j.from ?? nodeKey)} → {nameOf(j.to ?? nodeKey)}{' '}
                {(j.realized || j.built) && <Badge variant="info">{j.realized ?? j.built}</Badge>}
                {j.quote && (
                  <span className={styles.quote}>
                    {' '}
                    — {j.path ? `${j.path}${j.lines ? `:${j.lines}` : ''} ` : ''}«{j.quote}»
                  </span>
                )}
                {j.by?.model && <span className={styles.rule}> · {j.by.model}</span>}
              </li>
            ))}
          </ul>
        </>
      )}
    </>
  );
};

/** The neighbours of one direction, the links that carry meaning first; long lists open on demand. */
const Links: React.FC<{
  title: string;
  links: Side[];
  nameOf: (key: string) => string;
  onPick: (key: string) => void;
  t: Text;
}> = ({ title, links, nameOf, onPick, t }) => {
  const [all, setAll] = useState(false);
  if (!links.length) return null;
  return (
    <div>
      <strong>{title}</strong>
      <ul className={styles.healthList}>
        {(all ? links : links.slice(0, FEW)).map((s) => (
          <li key={`${s.edge}|${s.key}`}>
            <button type="button" className={styles.healthFinding} title={s.key} onClick={() => onPick(s.key)}>
              <span className={styles.lineText}>{nameOf(s.key)}</span>
              <code className={styles.rule}>{s.edge}</code>
            </button>
          </li>
        ))}
      </ul>
      {links.length > FEW && !all && (
        <Button size="sm" variant="link" onClick={() => setAll(true)}>
          {t('graph_more', { count: links.length - FEW })}
        </Button>
      )}
    </div>
  );
};
