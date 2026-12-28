/**
 * The project's graph at a glance, above every view, and what is checked to build it: one row a
 * check, with what it finds, whether it asks a model, and how its last run ended or how far the one
 * going on is. **The rules** always run (an index run: the structure and every deterministic
 * finding). A person may add **facts** (what the documents state, read by the contradictions judge
 * and by every review with the model), **contradictions** over the whole corpus, and
 * **realization**, where a model checks the requirements DESIGN answers only in words. One button
 * runs what is ticked, in that order. Beside a view that is not a list of findings it folds to a
 * line. A run started elsewhere, or before a reload, is picked up and followed.
 */

import React, { useCallback, useEffect, useId, useRef, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { RealizationAnswer, Run } from '../../api/types';
import { elapsed, ended, factsRead, lastSucceeded, progressOf } from '../../model/runs';
import { useSpecGraphTranslations } from '../../i18n';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];
type Job = 'index' | 'prepare' | 'contradictions' | 'realization';
const JOBS: Job[] = ['index', 'prepare', 'contradictions', 'realization'];

/** What Build graph runs beyond the structure: the model's facts, then the contradictions judge over them. */
export interface BuildOptions {
  facts: boolean;
  contradictions: boolean;
  /** At most this many candidate pairs the contradictions judge reads (each a few model calls). */
  cap: number;
  /** Then the realization judge: requirements DESIGN answers in words, or names without an element. */
  realization?: boolean;
}

export const DEFAULT_CAP = 60;

/**
 * Start Build graph: an index run (the structure and the deterministic findings; with `facts`, the
 * model's facts too), then, with `contradictions`, a contradictions run, which reads those facts;
 * with the facts alone, a preparation, so that a review with the model asks only about its change.
 * A project's runs go one after another, in the order asked for. `key`: what the model is asked on.
 */
export async function startBuild(
  api: SpecGraphApiService,
  projectId: string,
  o: BuildOptions,
  key?: string,
): Promise<void> {
  const on = key ? { key } : {};
  const facts = o.facts || o.contradictions;
  await api.startRun(projectId).fetch({ job: 'index', params: { facts }, ...(facts ? on : {}) });
  if (o.contradictions) await api.startRun(projectId).fetch({ job: 'contradictions', params: { cap: o.cap }, ...on });
  // the judge embeds the facts itself; without it they are embedded for the reviews to come
  else if (o.facts) await api.startRun(projectId).fetch({ job: 'prepare', params: {}, ...on });
  if (o.realization) await api.startRun(projectId).fetch({ job: 'realization', params: {}, ...on });
}

const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));

/** How a run reads: `facts 40/85 · 3:07`. */
export function runLine(r: Run, t: Text): string {
  const p = progressOf(r);
  const counter = p
    ? `${t(`stage_${p.stage}`)}${p.total ? ` ${p.done ?? 0}/${p.total}` : p.total === 0 ? ` ${t('stage_cached')}` : ''}`
    : t(`state_${r.state}`);
  const time = elapsed(r.started ?? r.created);
  return time ? `${counter} · ${time}` : counter;
}

export const GraphStatus: React.FC<{
  projectId: string;
  /** The node count of the project's graph; null while unknown. */
  nodes: number | null;
  /** A run of this bar ended: read the graph again. */
  onChanged: () => void;
  /** The key the runs with a model ask on; the person's first when absent. */
  modelKey?: string;
  /** The choice of that key, shown once a check with a model is ticked. */
  keyPicker?: React.ReactNode;
  /** Folded to a line until opened: beside a view that is not a list of findings. */
  compact?: boolean;
  /** Contradictions somebody dismissed: confirmed by the judge, and not in the list. */
  dismissed?: number;
  /** The rules' findings in force now, once read: the index counted those a judge has settled since. */
  byRules?: number;
  t: Text;
}> = ({ projectId, nodes, onChanged, modelKey, keyPicker, compact = false, dismissed = 0, byRules, t }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [runs, setRuns] = useState<Record<Job, Run[]>>({ index: [], prepare: [], contradictions: [], realization: [] });
  const [build, setBuild] = useState<BuildOptions>({ facts: false, contradictions: false, cap: DEFAULT_CAP });
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  // asked for and not yet answered: the button says so at once
  const [starting, setStarting] = useState(false);
  // opened or folded by hand; null: as the view has it
  const [opened, setOpened] = useState<boolean | null>(null);
  // what the last realization run said, requirement by requirement: open once a run ends here
  const [told, setTold] = useState(false);

  // the runs as last read: a job whose read fails keeps them (a failed read is not "no runs")
  const known = useRef(runs);
  const fetchRuns = useCallback(async () => {
    const [index, prepare, contradictions, realization] = await Promise.all(
      JOBS.map((job) =>
        api
          .runs({ projectId, job })
          .fetch({ staleTime: 0 })
          .then((r) => r.items)
          .catch(() => known.current[job]),
      ),
    );
    return { index, prepare, contradictions, realization };
  }, [api, projectId]);
  // Every read, the poll's or after a cancel, says when a run it saw going has ended: the graph changed.
  const read = useCallback(async () => {
    const before = Object.values(known.current).flat();
    const now = await fetchRuns();
    known.current = now;
    setRuns(now);
    const after = Object.values(now).flat();
    // a run seen going that has ended, or one not seen before that is over already (a quick one)
    const seen = new Set(before.map((b) => b.id));
    const over = (r: Run) => ended(r) && !before.some((b) => b.id === r.id && ended(b));
    if (now.realization.some((r) => over(r) && r.state === 'succeeded')) setTold(true);
    if (
      before.some((b) => !ended(b) && after.some((a) => a.id === b.id && ended(a))) ||
      after.some((a) => !seen.has(a.id) && ended(a))
    )
      onChanged();
    return now;
  }, [fetchRuns, onChanged]);

  useEffect(() => {
    let live = true;
    fetchRuns().then((now) => {
      if (!live) return;
      known.current = now;
      setRuns(now);
    });
    return () => {
      live = false;
    };
  }, [fetchRuns]);

  // While a run goes on, read it every few seconds.
  const going = [...runs.index, ...runs.prepare, ...runs.contradictions, ...runs.realization].find((r) => !ended(r));
  useEffect(() => {
    if (!going) return undefined;
    const id = window.setTimeout(() => {
      void read().then(() => setTick((n) => n + 1));
    }, 4000);
    return () => window.clearTimeout(id);
  }, [going, read, tick]);

  const cancel = async (r: Run) => {
    setError(null);
    try {
      await api.cancelRun(projectId, r.id).fetch({});
      await read();
    } catch (e) {
      setError(message(e));
    }
  };
  const stop = (r: Run) => (
    <Button size="sm" variant="link" onClick={() => void cancel(r)}>
      {t('run_cancel')}
    </Button>
  );

  const start = async () => {
    setError(null);
    setStarting(true);
    try {
      await startBuild(api, projectId, build, modelKey);
    } catch (e) {
      setError(message(e));
    } finally {
      // what was accepted before a failure is followed all the same
      await read();
      setStarting(false);
    }
  };

  const at = (r: Run) => (r.revision ? t('check_at', { revision: r.revision.slice(0, 12) }) : '');
  /** A check's cell: the run going on, else how the last one ended. */
  const cell = (list: Run[], done: (r: Run) => React.ReactNode, last = lastSucceeded(list)) => {
    const now = list.find((r) => !ended(r));
    if (now)
      return (
        <span>
          <span className={styles.going}>{runLine(now, t)}</span> {stop(now)}
        </span>
      );
    return (
      <>
        {last ? <span>{done(last)}</span> : <span className={styles.muted}>{t('check_never')}</span>}
        {list[0]?.state === 'failed' && (
          <span className={styles.error}>{t('check_failed', { error: list[0].error ?? '' })}</span>
        )}
      </>
    );
  };
  // one index run reads the rules, then the facts: its row is the one it is at
  const atFacts = (r: Run) => !ended(r) && progressOf(r)?.stage === 'facts';
  const built = lastSucceeded(runs.index);
  const realized = lastSucceeded(runs.realization);
  const results: CheckResults = {
    rules: cell(
      runs.index.filter((r) => !atFacts(r)),
      (r) => (
        <>
          {typeof (byRules ?? r.result?.findings) === 'number' &&
            `${t('check_findings', { count: byRules ?? r.result?.findings ?? 0 })} `}
          <span className={styles.muted}>{at(r)}</span>
        </>
      ),
    ),
    facts: cell(
      [...runs.index.filter(atFacts), ...runs.prepare],
      (r) => (
        <>
          {typeof r.result?.facts === 'number' ? t('check_facts', { count: r.result.facts }) : t('check_facts_read')}{' '}
          <span className={styles.muted}>{at(r)}</span>
        </>
      ),
      // an index with facts, or a contradictions run, read every document's facts as a preparation does
      factsRead(runs),
    ),
    contradictions: cell(runs.contradictions, (r) => (
      <>
        {t('check_confirmed', { count: r.result?.confirmed ?? 0 })}
        {dismissed > 0 && `, ${t(dismissed === 1 ? 'dismissed_one' : 'dismissed_many', { count: dismissed })}`}{' '}
        <span className={styles.muted}>
          {at(r)}
          {r.result?.embeddings === false && ` ${t('status_by_names')}`}
        </span>
      </>
    )),
    realization: cell(runs.realization, (r) => (
      <>
        {t('check_confirmed', { count: r.result?.confirmed ?? 0 })} <span className={styles.muted}>{at(r)}</span>
        {(r.result?.answers?.length ?? 0) > 0 && (
          <Button size="sm" variant="link" aria-expanded={told} onClick={() => setTold((v) => !v)}>
            {t(told ? 'realized_hide' : 'realized_show')}
          </Button>
        )}
      </>
    )),
  };
  const open = opened ?? (!compact || nodes === 0);
  const model = asksModel(build);
  return (
    <section className={styles.status} aria-label={t('status_label')}>
      <div className={styles.statusHead}>
        {nodes === null ? (
          <Badge variant="outline">{t('status_reading')}</Badge>
        ) : nodes === 0 ? (
          <Badge variant="warning">{t('status_empty')}</Badge>
        ) : (
          <Badge variant="secondary">{t('status_nodes', { count: nodes })}</Badge>
        )}
        {built?.revision && (
          <span className={styles.muted}>{t('status_built', { revision: built.revision.slice(0, 12) })}</span>
        )}
        {!open && going && <span className={styles.going}>{runLine(going, t)}</span>}
        <Button size="sm" variant="ghost" aria-expanded={open} onClick={() => setOpened(!open)}>
          {t(open ? 'checks_hide' : 'checks_show')} {open ? '▾' : '▸'}
        </Button>
      </div>
      {open && (
        <>
          <BuildChoice value={build} onChange={setBuild} results={results} disabled={starting || !!going} t={t} />
          <div className={styles.statusRun}>
            <Button size="sm" disabled={starting || !!going} onClick={() => void start()}>
              {t(starting || going ? 'checks_running' : nodes === 0 ? 'status_build' : 'checks_run')}
            </Button>
            {model && keyPicker}
            <span className={styles.muted}>{t(model ? 'checks_cost' : 'checks_free')}</span>
          </div>
        </>
      )}
      {error && <span className={styles.error}>{error}</span>}
      {open && told && realized?.result?.answers && !runs.realization.some((r) => !ended(r)) && (
        <Realized answers={realized.result.answers} t={t} />
      )}
    </section>
  );
};

/** What the realization judge said of each requirement: what it confirmed, on which words, and what that changed. */
const Realized: React.FC<{ answers: RealizationAnswer[]; t: Text }> = ({ answers, t }) => (
  <ul className={styles.answers} aria-label={t('realized_show')}>
    {answers.map((a) => (
      <li key={a.requirement}>
        <Badge variant={a.realized ? 'info' : 'outline'}>{t(a.realized ? 'realized_yes' : 'realized_no')}</Badge>{' '}
        <strong>{a.title || a.requirement}</strong> {a.title && <code className={styles.rule}>{a.requirement}</code>}
        {a.quote && (
          <p className={styles.place}>
            <code>{`${a.path}${a.line ? `:${a.line}` : ''}`}</code>
            <span className={styles.quote}> — «{a.quote}»</span>
          </p>
        )}
        <p className={styles.muted}>{t(a.realized ? (a.new ? 'realized_settled' : 'realized_before') : 'realized_stays')}</p>
      </li>
    ))}
  </ul>
);

/** How each check's last run ended, or how far the one going on is. */
type CheckResults = Record<'rules' | 'facts' | 'contradictions' | 'realization', React.ReactNode>;

export const asksModel = (o: BuildOptions) => o.facts || o.contradictions || !!o.realization;

/** What to check, a row each: the rules always, the model's checks when ticked. */
export const BuildChoice: React.FC<{
  value: BuildOptions;
  onChange: (v: BuildOptions) => void;
  /** Absent before the first build: there is nothing to tell yet. */
  results?: CheckResults;
  disabled?: boolean;
  t: Text;
}> = ({ value, onChange, results, disabled = false, t }) => {
  const id = useId();
  const row = (
    check: keyof CheckResults,
    on: boolean,
    change: ((on: boolean) => void) | null,
    more?: React.ReactNode,
  ) => (
    <li key={check} className={styles.check} data-results={results ? '' : undefined}>
      <input
        id={`${id}-${check}`}
        type="checkbox"
        checked={on}
        // the rules always run, and contradictions need the facts
        disabled={disabled || !change}
        aria-describedby={`${id}-${check}-hint`}
        onChange={(e) => change?.(e.target.checked)}
      />
      <div>
        <label htmlFor={`${id}-${check}`} className={styles.checkName}>
          {t(`build_${check}`)}
        </label>{' '}
        <Badge variant={check === 'rules' ? 'outline' : 'secondary'}>
          {t(check === 'rules' ? 'check_free' : 'check_model')}
        </Badge>
        <p id={`${id}-${check}-hint`} className={styles.muted}>
          {t(`build_${check}_hint`)}
        </p>
        {more}
      </div>
      {results && <div className={styles.checkResult}>{results[check]}</div>}
    </li>
  );
  return (
    <ul className={styles.checks} aria-label={t('checks_title')}>
      {row('rules', true, null)}
      {row(
        'facts',
        value.facts || value.contradictions,
        value.contradictions ? null : (facts) => onChange({ ...value, facts }),
      )}
      {row(
        'contradictions',
        value.contradictions,
        (contradictions) => onChange({ ...value, contradictions }),
        value.contradictions && (
          <label className={styles.radio}>
            {t('build_cap')}
            <input
              className={styles.input}
              type="number"
              min={5}
              max={500}
              step={5}
              style={{ width: 80 }}
              value={value.cap}
              disabled={disabled}
              onChange={(e) =>
                onChange({ ...value, cap: Math.max(5, Math.min(500, Number(e.target.value) || DEFAULT_CAP)) })
              }
            />
            <span className={styles.muted}>{t('build_pairs')}</span>
          </label>
        ),
      )}
      {row('realization', !!value.realization, (realization) => onChange({ ...value, realization }))}
    </ul>
  );
};
