/**
 * One finding, as Findings and the findings graph's panel show it: its rule and gate, the
 * message (a judge's explanation for a model's finding), every place it cites with the quote, a
 * suggested replacement, and what a person does with it: Real or Dismiss with a reason (a decision
 * Application model keeps; a dismissal also leaves checks and reviews), taking that back, or a label
 * (real / not / unsure, a note) that only calibrates the rule.
 */

import React, { useState } from 'react';
import { Badge, Button } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import type { Decision, Finding, Verdict } from '../../api/types';
import { ofTwoSides, place } from '../../model/findings';
import { familyColour, familyOf } from '../../model/picture';
import { useSpecGraphTranslations } from '../../i18n';
import { kindName } from './kinds';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));

/** What a person does with a finding; each answers once the gear kept it, or says why not. A row given none is only read. */
export interface FindingActions {
  /** The decision, with the reason given for it (a dismissal's); null takes the decision back. */
  onDecide: (f: Finding, d: Decision | null, reason: string) => Promise<void>;
  /** A label for the rule's calibration: it neither hides the finding nor records a decision. */
  onLabel: (f: Finding, verdict: Verdict, note: string) => Promise<unknown>;
  /** Show it on the graph; absent before the graph is built, and on the graph itself. */
  onShow?: (f: Finding, path: string | null) => void;
  /** The findings the graph does not hold yet, by id: there is nothing to show of them. */
  fresh?: ReadonlySet<string>;
}

/** What a finding is, as the graph's filters name and colour it: `Contradictions`. */
export const KindBadge: React.FC<{ rule: string; t: Text }> = ({ rule, t }) => (
  <Badge variant="outline" className={styles.kind}>
    <span className={styles.familyDot} style={{ background: familyColour(familyOf(rule)) }} aria-hidden />
    {kindName(rule, t)}
  </Badge>
);

/** A suggested replacement: of two passages that disagree, either one may be the right one. */
export const Suggestion: React.FC<{ path: string | null; finding: Finding; t: Text }> = ({ path, finding: f, t }) => {
  if (!f.suggestion) return null;
  const s = f.suggestion;
  // the change may be for either passage: the other one is whichever it does not touch
  const across = [{ path, anchor: f.anchor }, ...f.related].find(
    (r) => r.path !== s.path || (r.anchor.line_start ?? 0) > s.line_end || (r.anchor.line_end ?? r.anchor.line_start ?? 0) < s.line_start,
  );
  const other = across ? place(across.path, across.anchor) : null;
  return (
    <>
      <p className={styles.message}>
        {ofTwoSides(f.rule) && other
          ? t('suggestion_either', { here: place(s.path, { ...f.anchor, line_start: s.line_start, line_end: s.line_end }), other })
          : t('suggestion')}
      </p>
      <pre className={styles.suggestion} aria-label={t('suggestion')}>
        {s.text}
      </pre>
    </>
  );
};

export const FindingRow: React.FC<
  { path: string | null; finding: Finding; t: Text } & Partial<FindingActions>
> = ({ path, finding: f, t, onDecide, onLabel, onShow, fresh }) => {
  const done = f.decision ?? null;
  const [deciding, setDeciding] = useState(false);
  // the dismissal's form: its reason, which may stay empty
  const [dismissing, setDismissing] = useState(false);
  const [reason, setReason] = useState('');
  const [labelling, setLabelling] = useState(false);
  const [verdict, setVerdict] = useState<Verdict>('not');
  const [note, setNote] = useState('');
  const [labelled, setLabelled] = useState<Verdict | null>(null);
  // a decision or a label that did not save: said here, the controls stay to try again
  const [failed, setFailed] = useState<string | null>(null);
  const label = async () => {
    setDeciding(true);
    setFailed(null);
    try {
      await onLabel?.(f, verdict, note.trim());
      setLabelled(verdict);
      setLabelling(false);
    } catch (e) {
      setFailed(message(e));
    } finally {
      setDeciding(false);
    }
  };
  const act = async (d: Decision | null, why = '') => {
    setDeciding(true);
    setFailed(null);
    try {
      await onDecide?.(f, d, why);
      setDismissing(false);
    } catch (e) {
      setFailed(message(e));
    } finally {
      setDeciding(false);
    }
  };
  return (
    <div className={styles.finding} data-gate={f.gate} data-decision={done?.decision}>
      <div className={styles.findingHead}>
        <KindBadge rule={f.rule} t={t} />
        <Badge variant={f.gate === 'block' ? 'destructive' : 'secondary'}>
          {f.gate === 'block' ? t('gate_block') : t('gate_advise')}
        </Badge>
        <strong>{f.title}</strong>
        <code className={styles.rule}>{f.rule}</code>
        {f.judged_at && (
          <Badge variant="outline" title={t('judged_at_hint')}>
            {t('judged_at', { revision: f.judged_at.slice(0, 7) })}
          </Badge>
        )}
        {done && (
          <Badge variant={done.decision === 'confirmed' ? 'info' : 'outline'}>
            {t(done.decision === 'confirmed' ? 'decided_confirmed' : 'decided_dismissed')}
          </Badge>
        )}
      </div>
      <p className={styles.message}>{f.message}</p>
      <p className={styles.place}>
        <code>{place(path, f.anchor)}</code>
        {f.anchor.quote && <span className={styles.quote}> — {f.anchor.quote}</span>}
      </p>
      {f.related.length > 0 && (
        <ul className={styles.related}>
          {f.related.slice(0, 5).map((r) => (
            <li key={place(r.path, r.anchor)}>
              <code>{place(r.path, r.anchor)}</code>
              {r.anchor.quote && <span className={styles.quote}> — {r.anchor.quote}</span>}
            </li>
          ))}
        </ul>
      )}
      <Suggestion path={path} finding={f} t={t} />
      {done && (done.reason || done.at) && (
        <p className={styles.muted}>
          {[done.at?.slice(0, 10), done.reason].filter(Boolean).join(' · ')}
        </p>
      )}
      <div className={styles.rowActions}>
        {done?.from === 'repository' && <span className={styles.muted}>{t('decided_in_repository')}</span>}
        {onDecide && done && done.from !== 'repository' && (
          <Button
            size="sm"
            variant={done.decision === 'dismissed' ? 'outline' : 'link'}
            disabled={deciding}
            title={t('restore_hint')}
            onClick={() => void act(null)}
          >
            {t(done.decision === 'dismissed' ? 'restore' : 'undecide')}
          </Button>
        )}
        {onDecide && !done && !dismissing && (
          <>
            <Button size="sm" variant="outline" disabled={deciding} onClick={() => void act('confirmed')}>
              {t('confirm')}
            </Button>
            <Button size="sm" variant="ghost" disabled={deciding} onClick={() => setDismissing(true)}>
              {t('dismiss')}
            </Button>
          </>
        )}
        {onShow && fresh?.has(f.id) && (
          <span className={styles.muted} title={t('not_in_graph_hint')}>
            {t('not_in_graph')}
          </span>
        )}
        {onShow && !fresh?.has(f.id) && (
          <Button size="sm" variant="link" onClick={() => onShow(f, path)}>
            {t('show_in_graph')}
          </Button>
        )}
        {onLabel && !done && !dismissing && !labelling && !labelled && (
          <Button size="sm" variant="link" onClick={() => setLabelling(true)} title={t('label_hint')}>
            {t('label')}
          </Button>
        )}
        {labelled && <Badge variant="outline">{t('labelled', { verdict: t(`verdict_${labelled}`) })}</Badge>}
      </div>
      {dismissing && !done && (
        <form
          className={styles.labelForm}
          onSubmit={(e) => {
            e.preventDefault();
            void act('dismissed', reason.trim());
          }}
        >
          <input
            className={styles.input}
            value={reason}
            autoFocus
            placeholder={t('dismiss_reason')}
            aria-label={t('dismiss_reason')}
            onChange={(e) => setReason(e.target.value)}
          />
          <Button size="sm" type="submit" disabled={deciding}>
            {t('dismiss')}
          </Button>
          <Button size="sm" type="button" variant="ghost" onClick={() => setDismissing(false)}>
            {t('label_cancel')}
          </Button>
        </form>
      )}
      {labelling && !done && (
        <form
          className={styles.labelForm}
          onSubmit={(e) => {
            e.preventDefault();
            void label();
          }}
        >
          {(['real', 'not', 'unsure'] as const).map((v) => (
            <label key={v} className={styles.radio}>
              <input type="radio" name={`verdict-${f.id}`} checked={verdict === v} onChange={() => setVerdict(v)} />
              {t(`verdict_${v}`)}
            </label>
          ))}
          <input
            className={styles.input}
            value={note}
            placeholder={t('label_note')}
            aria-label={t('label_note')}
            onChange={(e) => setNote(e.target.value)}
          />
          <Button size="sm" type="submit" disabled={deciding}>
            {t('label_save')}
          </Button>
          <Button size="sm" type="button" variant="ghost" onClick={() => setLabelling(false)}>
            {t('label_cancel')}
          </Button>
        </form>
      )}
      {failed && (
        <p className={styles.error} role="alert">
          {failed}
        </p>
      )}
    </div>
  );
};

/**
 * The findings of one group (one cause in one place: the broken anchors of a file, the gaps of
 * one PRD, an island of documents) as one row: the gate, the title, how many, and where; opened,
 * each finding with its own Real / Dismiss / Label, since each keeps its fingerprint.
 */
export const FindingGroup: React.FC<
  {
    /** The document whose card shows the row: its places are shown by line alone. */
    path: string | null;
    items: { path: string | null; finding: Finding }[];
    t: Text;
  } & FindingActions
> = ({ path, items, t, ...actions }) => {
  const [open, setOpen] = useState(false);
  const first = items[0].finding;
  const gate = items.some((x) => x.finding.gate === 'block') ? 'block' : 'advise';
  // an advisory group's reason is the same on every finding: say it once, apart from the message
  // the reason may hold parentheses of its own: `(advisory: … (trace mode mixed))`
  const advisory = /\s*\(advisory: (.*)\)\s*$/;
  const note = advisory.exec(first.message)?.[1];
  const messages = new Set(items.map((x) => x.finding.message.replace(advisory, '')));
  // a finding about a whole document (no quote, line 1 at most) is named by the document, not a line
  const where = (x: { path: string | null; finding: Finding }) => {
    const a = x.finding.anchor;
    const whole = !a.quote && (a.line_start ?? 0) <= 1;
    if (x.path === path) return whole ? t('group_this') : t('group_line', { line: a.line_start ?? 0 });
    return whole ? (x.path ?? '') : place(x.path, a);
  };
  return (
    <div className={styles.finding} data-gate={gate} data-group="yes">
      <button type="button" className={styles.groupHead} aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        <span aria-hidden>{open ? '▾' : '▸'}</span>
        <KindBadge rule={first.rule} t={t} />
        <Badge variant={gate === 'block' ? 'destructive' : 'secondary'}>
          {gate === 'block' ? t('gate_block') : t('gate_advise')}
        </Badge>
        <strong>{first.title}</strong>
        <Badge variant="outline">{t('group_count', { count: items.length })}</Badge>
        <code className={styles.rule}>{first.rule}</code>
      </button>
      {messages.size === 1 && <p className={styles.message}>{[...messages][0]}</p>}
      {note && <p className={styles.message}>{t('group_advisory', { note })}</p>}
      {!open && (
        <ul className={styles.related}>
          {items.slice(0, 8).map((x) => (
            <li key={x.finding.id}>
              <code>{where(x)}</code>
              {x.finding.anchor.quote && (
                <span className={styles.quote}>
                  {' '}
                  —{' '}
                  {x.finding.anchor.quote.length > 110
                    ? `${x.finding.anchor.quote.slice(0, 109)}…`
                    : x.finding.anchor.quote}
                </span>
              )}
            </li>
          ))}
          {items.length > 8 && <li className={styles.muted}>{t('group_more', { count: items.length - 8 })}</li>}
        </ul>
      )}
      {open && (
        <div className={styles.groupItems}>
          {items.map((x) => (
            <FindingRow
              key={x.finding.id}
              path={x.path}
              // the group's head already says why it is advice
              finding={note ? { ...x.finding, message: x.finding.message.replace(advisory, '') } : x.finding}
              t={t}
              {...actions}
            />
          ))}
        </div>
      )}
    </div>
  );
};
