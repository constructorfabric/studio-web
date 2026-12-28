/**
 * Project › Spec graph › Quality: the project's spec quality in numbers and how
 * far each rule can be trusted.
 * - Headline numbers: findings stored in the graph (blocking and advisory), the
 *   share of p1 requirements a design element realizes, and conflicting passages
 *   that do not link to each other (the ones authors do not see side by side).
 * - Per rule: how many findings, and its calibration from people's labels
 *   (real / not / unsure): precision, its lower 95% bound, and whether it may
 *   block, which takes enough labels and a lower bound over the threshold.
 */

import React, { useEffect, useRef, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Skeleton } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { Calibration, Metrics } from '../../api/types';
import { familyColour, familyOf } from '../../model/picture';
import { useSpecGraphTranslations } from '../../i18n';
import { FindingsGraph } from './FindingsGraph';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));
const pct = (x: number | null | undefined) => (x == null ? '—' : `${Math.round(x * 100)}%`);

export interface RuleRow {
  rule: string;
  gate: string;
  findings: number;
  real: number;
  not: number;
  unsure: number;
  precision: number | null;
  lower: number | null;
  mayBlock: boolean;
  /** The project lowered it (an override kept for the project). */
  overridden: boolean;
  /** Where the labels say the gate is wrong. */
  suggest: { gate: 'block' | 'advise'; why: string } | null;
}

/** One row per rule: its findings (`rule (gate)` keys) joined with its calibration. */
export function ruleRows(m: Metrics, c: Calibration): RuleRow[] {
  const rows = new Map<string, RuleRow>();
  const empty = (rule: string, gate = ''): RuleRow => ({
    rule,
    gate,
    findings: 0,
    real: 0,
    not: 0,
    unsure: 0,
    precision: null,
    lower: null,
    mayBlock: false,
    overridden: false,
    suggest: null,
  });
  for (const [key, n] of Object.entries(m.findings.by_rule)) {
    const hit = /^(.*) \((block|advise)\)$/.exec(key);
    const rule = hit ? hit[1] : key;
    const row = rows.get(rule) ?? empty(rule, hit?.[2]);
    row.findings += n;
    rows.set(rule, row);
  }
  for (const [rule, k] of Object.entries(c.rules)) {
    const row = rows.get(rule) ?? empty(rule);
    Object.assign(row, {
      real: k.real,
      not: k.not,
      unsure: k.unsure,
      precision: k.precision,
      lower: k.precision_lower_95,
      mayBlock: k.may_block,
      // the findings' own gate (a rule's findings may be advice by context); the registry's without findings
      gate: row.gate || k.gate || '',
      overridden: k.overridden_by === 'service',
      suggest: k.suggest ?? null,
    });
    rows.set(rule, row);
  }
  return [...rows.values()].sort((a, b) => b.findings - a.findings || a.rule.localeCompare(b.rule));
}

const Tile: React.FC<{ value: string; label: string; detail?: string }> = ({ value, label, detail }) => (
  <div className={styles.tile}>
    <span className={styles.tileValue}>{value}</span>
    <span>{label}</span>
    {detail && <span className={styles.muted}>{detail}</span>}
  </div>
);

export const QualityView: React.FC<{ projectId: string; t: Text }> = ({ projectId, t }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [data, setData] = useState<{ m: Metrics; c: Calibration } | null>(null);
  const [error, setError] = useState<string | null>(null);
  // a rule chosen in the table: the graph below keeps only its findings
  const [rule, setRule] = useState<string | null>(null);
  const [read, setRead] = useState(0);
  const [saving, setSaving] = useState<string | null>(null);
  // the overrides as last stored: a save builds on the previous one's list, not on a read still on its way
  const stored = useRef<NonNullable<Calibration['overrides']> | null>(null);
  useEffect(() => {
    let live = true;
    Promise.all([
      api.metrics({ projectId }).fetch({ staleTime: 0 }),
      api.calibration({ projectId }).fetch({ staleTime: 0 }),
    ])
      .then(([m, c]) => {
        if (!live) return;
        stored.current = c.answer.overrides ?? [];
        setData({ m: m.answer, c: c.answer });
        setError(null);
      })
      .catch((e: unknown) => live && setError(message(e)));
    return () => {
      live = false;
    };
  }, [api, projectId, read]);

  // the project's choice for one rule: the suggested gate, or back to the rule as built
  const choose = async (name: string, gate: 'block' | 'advise' | null) => {
    if (!data || saving) return;
    setSaving(name);
    setError(null);
    try {
      const others = (stored.current ?? data.c.overrides ?? []).filter((o) => o.rule !== name);
      const rules = gate ? [...others, { rule: name, gate }] : others;
      await api.setRules(projectId).fetch({ rules });
      stored.current = rules;
      setRead((n) => n + 1);
    } catch (e) {
      setError(message(e));
    } finally {
      setSaving(null);
    }
  };

  // a failed read has nothing to show; a failed save keeps the table, so the choice can be made again
  if (error && !data) return <p className={styles.error}>{error}</p>;
  if (!data) return <Skeleton className={styles.skeleton} />;
  const { m, c } = data;
  const req = m.requirements_p1;
  const pairs = m.conflicting_pairs;
  const rows = ruleRows(m, c);
  return (
    <>
      <div className={styles.tiles}>
        <Tile
          value={String(m.findings.total)}
          label={t('quality_findings')}
          detail={[
            t('quality_findings_split', { block: m.findings.block, advise: m.findings.advise }),
            m.findings.dismissed
              ? t(m.findings.dismissed === 1 ? 'dismissed_one' : 'dismissed_many', { count: m.findings.dismissed })
              : null,
          ]
            .filter(Boolean)
            .join(' · ')}
        />
        {req && (
          <Tile
            value={pct(req.share_with_judge)}
            label={t('quality_realized')}
            detail={t('quality_realized_detail', { done: req.realized_with_judge, count: req.count })}
          />
        )}
        {pairs && (
          <Tile
            value={String(pairs.passages_not_linked)}
            label={t('quality_unlinked')}
            detail={t('quality_unlinked_detail', { pairs: pairs.pairs })}
          />
        )}
      </div>
      <Card className={styles.document}>
        <CardHeader>
          <CardTitle>{t('quality_rules')}</CardTitle>
        </CardHeader>
        <CardContent>
          <p className={styles.muted}>
            {t('quality_rules_hint', { min: c.threshold.min_labels, lower: pct(c.threshold.min_precision_lower) })}
          </p>
          {error && <p className={styles.error}>{error}</p>}
          <table className={styles.table}>
            <thead>
              <tr>
                <th>{t('quality_rule')}</th>
                <th>{t('quality_gate')}</th>
                <th className={styles.num}>{t('quality_count')}</th>
                <th className={styles.num}>{t('quality_labels')}</th>
                <th className={styles.num}>{t('quality_precision')}</th>
                <th>{t('quality_may_block')}</th>
                <th>{t('quality_suggest')}</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.rule}>
                  <td>
                    <button
                      type="button"
                      className={styles.typeSwitch}
                      aria-pressed={rule === r.rule}
                      disabled={!r.findings}
                      title={t('quality_show_rule')}
                      onClick={() => setRule((x) => (x === r.rule ? null : r.rule))}
                    >
                      <span
                        className={styles.swatch}
                        style={{
                          background: familyColour(familyOf(r.rule)),
                          borderColor: familyColour(familyOf(r.rule)),
                        }}
                        aria-hidden
                      />
                      <code className={rule === r.rule ? styles.chosen : undefined}>{r.rule}</code>
                    </button>
                  </td>
                  <td>{r.gate ? (r.gate === 'block' ? t('gate_block') : t('gate_advise')) : '—'}</td>
                  <td className={styles.num}>{r.findings}</td>
                  <td className={styles.num} title={t('quality_labels_title')}>
                    {r.real + r.not + r.unsure ? `${r.real} / ${r.not} / ${r.unsure}` : '—'}
                  </td>
                  <td className={styles.num}>
                    {r.precision == null ? '—' : `${pct(r.precision)} (≥ ${pct(r.lower)})`}
                  </td>
                  <td>
                    {r.mayBlock ? (
                      <Badge variant="secondary">✓ {t('quality_yes')}</Badge>
                    ) : r.gate === 'block' ? (
                      // a rule without a model blocks as it is: it has nothing to earn
                      <span title={t('quality_always_hint')}>✓ {t('quality_always')}</span>
                    ) : (
                      <span className={styles.muted}>{t('quality_not_yet')}</span>
                    )}
                  </td>
                  <td>
                    {r.suggest && (
                      <span title={r.suggest.why}>
                        <Button
                          size="sm"
                          variant="outline"
                          disabled={saving !== null}
                          // back to blocking: drop the project's override (the rule blocks as built)
                          onClick={() =>
                            void choose(
                              r.rule,
                              r.suggest?.gate === 'block' && r.overridden ? null : (r.suggest?.gate ?? null),
                            )
                          }
                        >
                          {r.suggest.gate === 'advise' ? t('quality_make_advice') : t('quality_make_block')}
                        </Button>{' '}
                        <span className={styles.muted}>{r.suggest.why}</span>
                      </span>
                    )}
                    {!r.suggest && r.overridden && (
                      <span>
                        <span className={styles.muted}>{t('quality_set_here')}</span>{' '}
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={saving !== null}
                          onClick={() => void choose(r.rule, null)}
                        >
                          {t('quality_reset')}
                        </Button>
                      </span>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </CardContent>
      </Card>
      <Card className={styles.document}>
        <CardHeader>
          <CardTitle>{rule ? t('quality_graph_rule', { rule }) : t('quality_graph')}</CardTitle>
        </CardHeader>
        <CardContent className={styles.list}>
          <p className={styles.muted}>
            {t('quality_graph_hint')}{' '}
            {rule && (
              <button type="button" className={styles.typeSwitch} onClick={() => setRule(null)}>
                {t('quality_graph_all')}
              </button>
            )}
          </p>
          <FindingsGraph projectId={projectId} rule={rule} t={t} />
        </CardContent>
      </Card>
    </>
  );
};
