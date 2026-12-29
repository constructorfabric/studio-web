/**
 * The filters of Spec graph › Graph, in two rows. **Nodes**: the node types of the picture, and
 * "only what findings touch". **Findings**: blocking and advisory, found by the rules, the same each
 * time, or by a model, then the kinds of each. Each is a switch with its count; its square is filled
 * while it shows.
 */

import React from 'react';
import type { Switch } from '../../model/scene';
import { familyColour, quietColour } from '../../model/picture';
import { colourOf } from '../../model/look';
import { useSpecGraphTranslations } from '../../i18n';
import { NAMED } from './kinds';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

export interface Layer {
  type: 'concept' | 'fact';
  on: boolean;
  /** How many there are; null until read. */
  count: number | null;
  reading: boolean;
  onChange: (on: boolean) => void;
}

export const GraphFilters: React.FC<{
  switches: { types: Switch[]; findings: Switch[]; gates: Switch[]; by: Switch[]; rules: Switch[]; model: Switch[]; dismissed: Switch[] };
  off: ReadonlySet<string>;
  /** Flips the switches named: all off when any is on, else on. */
  onFlip: (tags: string[]) => void;
  problemsOnly: boolean;
  onProblemsOnly: (on: boolean) => void;
  /** What a model read, drawn when asked for: the concepts several documents speak of, the facts. */
  layers: Layer[];
  /** Node types in their own colours (by type), or the quiet greys beside the findings. */
  byType: boolean;
  /** Shows everything again; absent while nothing is hidden. */
  onAll?: () => void;
  t: Text;
}> = ({ switches: s, off, onFlip, problemsOnly, onProblemsOnly, layers, byType, onAll, t }) => {
  const one = (tag: string, count: number, text: string, colour?: string, shut = false) => {
    const on = !shut && !off.has(tag);
    return (
      <button
        key={tag}
        type="button"
        className={styles.typeSwitch}
        aria-pressed={on}
        disabled={shut}
        title={t(on ? 'graph_filter_hide' : 'graph_filter_show', { type: text })}
        onClick={() => onFlip([tag])}
      >
        {colour ? (
          <span
            className={styles.swatch}
            style={on ? { background: colour, borderColor: colour } : { borderColor: colour }}
            aria-hidden
          />
        ) : (
          <span className={styles.tick} aria-hidden>
            {on ? '✓' : ''}
          </span>
        )}
        <span className={on ? undefined : styles.off}>{text}</span>
        <span className={styles.muted}>({count})</span>
      </button>
    );
  };
  const kinds = (list: Switch[], shut: boolean) =>
    list.map((k) => {
      const family = k.tag.split(':')[2];
      return one(k.tag, k.count, t(`family_${family}`), familyColour(family), shut);
    });
  /** The kinds of one finder; none can be switched while all it found is hidden. */
  const finder = (list: Switch[], by: string, text: string) =>
    list.length > 0 && (
      <span className={styles.filterGroup} role="group" aria-label={text}>
        <strong>{text}</strong>
        {kinds(list, off.has(by))}
      </span>
    );
  return (
    <div className={styles.filters}>
      <div className={styles.legend} role="group" aria-label={t('filter_nodes')}>
        <span className={styles.filterTitle}>{t('filter_nodes')}</span>
        {s.types.filter((x) => !['type:concept', 'type:fact'].includes(x.tag)).map((x) => {
          const type = x.tag.slice('type:'.length);
          return one(x.tag, x.count, NAMED.includes(type) ? t(`node_${type}`) : type, byType ? colourOf(type) : quietColour(type));
        })}
        <label className={styles.radio}>
          <input type="checkbox" checked={problemsOnly} onChange={(e) => onProblemsOnly(e.target.checked)} />
          {t('filter_problems_only')}
        </label>
        {layers.map((l) => (
          <label key={l.type} className={styles.radio} title={t(`filter_${l.type}s_hint`)}>
            <input type="checkbox" checked={l.on} onChange={(e) => l.onChange(e.target.checked)} />
            <span className={styles.swatch} style={{ background: colourOf(l.type), borderColor: colourOf(l.type) }} aria-hidden />
            {t(`filter_${l.type}s`)}
            {l.count !== null && <span className={styles.muted}>({l.count})</span>}
            {l.reading && <span className={styles.muted} role="status">{t('reading')}</span>}
          </label>
        ))}
        {onAll && (
          <button type="button" className={styles.typeSwitch} onClick={onAll}>
            {t('graph_filter_all')}
          </button>
        )}
      </div>
      <div className={styles.legend} role="group" aria-label={t('filter_findings')}>
        <span className={styles.filterTitle}>{t('filter_findings')}</span>
        {s.findings.length + s.dismissed.length === 0 && <span className={styles.muted}>{t('findings_graph_empty')}</span>}
        {s.findings.map((x) => one(x.tag, x.count, t('filter_every_finding')))}
        {s.gates.map((x) => one(x.tag, x.count, t(x.tag === 'gate:block' ? 'gate_block' : 'gate_advise')))}
        {s.by.map((x) => one(x.tag, x.count, t(x.tag === 'by:rules' ? 'found_by_rules' : 'found_by_model')))}
        {finder(s.rules, 'by:rules', t('filter_by_rules'))}
        {finder(s.model, 'by:model', t('filter_by_model'))}
        {s.dismissed.map((x) => one(x.tag, x.count, t('filter_dismissed')))}
      </div>
    </div>
  );
};
