/**
 * The top of a node's map (Graph › Neighbours): what is wrong with the node, before how it is
 * built. The stored findings on it (a document's on any of its passages), each opening to the
 * finding itself with Real / Dismiss / Label, coloured by rule family as on Graph › Findings;
 * then what its links say (nothing links here, a decision addresses no requirement…). A finding
 * whose problem is elsewhere says the node is only cited there. A section chosen on the map keeps
 * its findings; a finding hovered or opened lights its sections on the map.
 */

import React, { useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button } from '@gears-frontx/ui-kit';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { Decision, Finding, Verdict } from '../../api/types';
import type { Placed, Signal } from '../../model/health';
import { familyColour, familyOf } from '../../model/picture';
import { useSpecGraphTranslations } from '../../i18n';
import { FindingRow } from './FindingCard';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

const placeOf = (p: Placed) => {
  const file = p.path?.split('/').pop() ?? '';
  const line = p.finding.anchor.line_start;
  return file ? `${file}${line ? `:${line}` : ''}` : '';
};

export const NodeHealth: React.FC<{
  projectId: string;
  findings: Placed[];
  /** The stored findings could not be read: say nothing about them rather than "none". */
  findingsUnknown?: boolean;
  signals: Signal[];
  /** Centre the map on a node (a finding's passage). */
  onOpen: (key: string) => void;
  /** The section chosen on the map: only its findings are listed. */
  at?: { key: string; name: string } | null;
  onClearAt?: () => void;
  /** The sections of the finding hovered or opened, to light on the map; null when none. */
  onLight?: (sections: string[] | null) => void;
  t: Text;
}> = ({ projectId, findings, findingsUnknown = false, signals, onOpen, at = null, onClearAt, onLight, t }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  // the finding opened to its full card, by fingerprint
  const [open, setOpen] = useState<string | null>(null);
  const block = findings.filter((p) => p.finding.gate === 'block').length;
  const listed = at ? findings.filter((p) => p.sections.includes(at.key)) : findings;
  const opened = (id: string | null) => {
    setOpen(id);
    onLight?.(id ? (findings.find((p) => p.finding.id === id)?.sections ?? null) : null);
  };
  return (
    <div className={styles.health}>
      {(findings.length > 0 || !findingsUnknown) && (
        <strong>
          {findings.length
            ? t('health_findings', { count: findings.length, block, advise: findings.length - block })
            : t('health_no_findings')}
        </strong>
      )}
      {at && (
        <div className={styles.healthAt}>
          <span>{t('health_at', { section: at.name, count: listed.length })}</span>
          <Button size="sm" variant="ghost" onClick={onClearAt}>
            {t('health_at_all')}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => onOpen(at.key)}>
            {t('health_at_open')}
          </Button>
        </div>
      )}
      {listed.length > 0 && (
        <ul className={styles.healthList}>
          {listed.map((p) => {
            const family = familyOf(p.finding.rule);
            const id = p.finding.id;
            return (
              <li key={id}>
                <button
                  type="button"
                  className={styles.healthFinding}
                  aria-expanded={open === id}
                  title={t('health_finding_open')}
                  onClick={() => opened(open === id ? null : id)}
                  onMouseEnter={() => onLight?.(p.sections)}
                  onMouseLeave={() =>
                    onLight?.(open ? (findings.find((x) => x.finding.id === open)?.sections ?? null) : null)
                  }
                >
                  <span className={styles.familyDot} style={{ background: familyColour(family) }} aria-hidden />
                  <Badge variant={p.finding.gate === 'block' ? 'warning' : 'outline'}>
                    {p.finding.gate === 'block' ? t('gate_block') : t('gate_advise')}
                  </Badge>
                  <span>{p.finding.title}</span>
                  {p.own ? (
                    <code>{placeOf(p)}</code>
                  ) : (
                    // the node is the evidence here; the problem sits in another passage
                    <span className={styles.cited}>
                      {t('health_cited_here')} · {t('health_problem_in')} <code>{placeOf(p)}</code>
                    </span>
                  )}
                  <span className={styles.muted}>{t(`family_${family}`)}</span>
                </button>
                {open === id && (
                  <FindingRow
                    path={p.path}
                    finding={p.finding}
                    graphBuilt
                    t={t}
                    onDecide={async (f: Finding, d: Decision) => {
                      await api.decide(projectId, f.id).fetch({ decision: d, rule: f.rule });
                    }}
                    onLabel={(f: Finding, verdict: Verdict, note: string) =>
                      api.label(projectId, f.id).fetch({ verdict, rule: f.rule, note })
                    }
                    onShow={onOpen}
                  />
                )}
              </li>
            );
          })}
        </ul>
      )}
      {signals.length > 0 && (
        <ul className={styles.signals} aria-label={t('health_signals')}>
          {signals.map((s) => (
            <li key={s.text} data-tone={s.tone}>
              {/* a gap is told by its mark and words, not by colour alone */}
              {s.tone === 'warn' ? '⚠ ' : ''}
              {t(s.text, { count: s.count ?? 0 })}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
};
