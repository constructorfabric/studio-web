/**
 * The findings on the graph: each finding stored in the project's graph, linked to the sections
 * it cites and each section to its document (finding → section → document), laid out as islands
 * and coloured by rule family; the legend filters the families. Quality draws it under its table,
 * where a chosen rule keeps only its findings.
 *
 * Choosing a finding opens its panel beside the graph and lights up its sections and documents:
 * the rule, the judge's explanation, every passage it cites with its quote, and Real / Dismiss /
 * Label, so a finding is worked through without leaving the graph.
 */

import React, { useEffect, useMemo, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Button, Skeleton } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { Picture } from '../../api/types';
import { decide, type Decided } from '../../model/findings';
import { findingsPicture, type NodeAttrs } from '../../model/picture';
import { fingerprintOf, known } from '../../model/scene';
import { useSpecGraphTranslations } from '../../i18n';
import { findingActions, storedFindings } from './decisions';
import { FindingRow } from './FindingCard';
import { GraphCanvas, type NodeTip } from './GraphCanvas';
import { findingTip } from './findingTip';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));

export const FindingsGraph: React.FC<{
  projectId: string;
  /** Only this rule's findings; every rule's when absent. */
  rule?: string | null;
  t: Text;
}> = ({ projectId, rule = null, t }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [all, setAll] = useState<Picture | null>(null);
  const [stored, setStored] = useState<Decided>({ open: [], dismissed: [] });
  // the dismissed as first read: one dismissed here stays till the next read, to take it back
  const [gone, setGone] = useState<ReadonlySet<string>>(() => new Set());
  const [error, setError] = useState<string | null>(null);
  // the finding whose panel is open, by its fingerprint
  const [open, setOpen] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    api
      .overview({ projectId, types: 'finding,section,document' })
      .fetch({ staleTime: 0 })
      .then((r) => live && setAll(r.answer))
      .catch((e: unknown) => live && setError(message(e)));
    // the stored findings in full (both passages, the judge's explanation) for the panel
    storedFindings(api, projectId)
      .then((r) => {
        if (!live) return;
        setStored(r);
        setGone(new Set(known(r.dismissed).keys()));
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [api, projectId]);
  const picture = useMemo(() => {
    if (!all) return null;
    const nodes = all.nodes.filter((n) => !gone.has(fingerprintOf(n.key) ?? ''));
    return findingsPicture({ ...all, nodes }, rule);
  }, [all, rule, gone]);
  const byFingerprint = useMemo(() => known(stored.open, stored.dismissed), [stored]);

  // each document's stored findings, for its card
  const perDocument = useMemo(() => {
    const m = new Map<string, { block: number; advise: number }>();
    for (const d of stored.open) {
      if (!d.path) continue;
      const c = { block: 0, advise: 0 };
      for (const f of d.findings) c[f.gate] += 1;
      m.set(d.path, c);
    }
    return m;
  }, [stored]);

  if (error) return <p className={styles.error}>{error}</p>;
  if (!picture) return <Skeleton className={styles.skeleton} />;
  if (!picture.nodes.some((n) => n.type === 'finding'))
    return <p className={styles.muted}>{t('findings_graph_empty')}</p>;

  const chosen = open ? byFingerprint.get(open) : undefined;
  const chosenKey = open ? (picture.nodes.find((n) => fingerprintOf(n.key) === open)?.key ?? null) : null;
  const click = (key: string) => {
    const fp = fingerprintOf(key);
    if (fp) setOpen((o) => (o === fp ? null : fp));
  };
  const describe = (key: string, a: NodeAttrs): NodeTip | null => {
    const fp = fingerprintOf(key);
    if (fp) return findingTip(a, byFingerprint.get(fp), t);
    if (a.kind === 'section') {
      return {
        title: a.label,
        lines: [a.path ? `${a.path}${a.line ? `:${a.line}` : ''}` : ''],
        hint: null,
      };
    }
    if (a.kind === 'document') {
      const path = a.path || key.slice(4);
      const c = perDocument.get(path);
      return {
        title: a.label,
        lines: [
          a.path,
          c ? t('tip_document_findings', { count: c.block + c.advise, block: c.block, advise: c.advise }) : '',
        ],
        hint: null,
      };
    }
    return null;
  };
  return (
    <div className={open ? styles.withPanel : undefined}>
      <GraphCanvas
        picture={picture}
        layout="islands"
        colouring="finding"
        onOpen={click}
        selected={chosenKey}
        describe={describe}
        t={t}
      />
      {open && (
        <aside className={styles.panel} aria-label={t('finding_panel')}>
          <div className={styles.findingHead}>
            <strong>{t('finding_panel')}</strong>
            <Button size="sm" variant="ghost" onClick={() => setOpen(null)} aria-label={t('finding_panel_close')}>
              ×
            </Button>
          </div>
          {chosen ? (
            <FindingRow
              key={open}
              path={chosen.path}
              finding={chosen.finding}
              t={t}
              {...findingActions(api, projectId, (id, to) => setStored((s) => decide(s, id, to)))}
            />
          ) : (
            <p className={styles.muted}>{t('finding_panel_missing')}</p>
          )}
        </aside>
      )}
    </div>
  );
};
