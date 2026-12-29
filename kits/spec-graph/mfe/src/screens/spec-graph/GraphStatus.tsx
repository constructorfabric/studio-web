/**
 * The project's graph at a glance, above every view, and what is checked to build it, in two rows:
 * **the rules**, which always run (an index run: the structure and every deterministic finding),
 * and **a model**, one tick for all it looks for: it reads the documents' facts, compares the
 * passages that could disagree, and checks the requirements DESIGN answers only in words. One button runs them,
 * one cancels all that is left. Beside a view that is not a list of findings it folds to a line. A
 * run started elsewhere, or before a reload, is picked up and followed.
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

/** The most pairs a contradictions run may judge: all of them, in any project but a huge one. */
const EVERY_PAIR = 2000;

/**
 * Start Build graph: an index run (the structure and the rules' findings). With `model` it reads the
 * facts too, then the contradictions judge compares them and the realization judge reads DESIGN. A
 * project's runs go one after another, in the order asked for. `key`: what the model is asked on.
 */
export async function startBuild(
  api: SpecGraphApiService,
  projectId: string,
  model: boolean,
  key?: string,
): Promise<void> {
  const on = model && key ? { key } : {};
  const run = (job: Job, params: Record<string, unknown>) => api.startRun(projectId).fetch({ job, params, ...on });
  await run('index', { facts: model });
  if (!model) return;
  await run('contradictions', { cap: EVERY_PAIR });
  await run('realization', {});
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
  /** The branch's commit, once the findings were read at it. */
  head?: string;
  /** A run of this bar ended: read the graph again. */
  onChanged: () => void;
  /** The key the runs with a model ask on; the person's first when absent. */
  modelKey?: string;
  /** The choice of that key, shown once the model is ticked. */
  keyPicker?: React.ReactNode;
  /** Folded to a line until opened: beside a view that is not a list of findings. */
  compact?: boolean;
  /** A model's findings somebody dismissed: confirmed by the judge, and not in the list. */
  dismissed?: number;
  /** The rules' findings in force now, once read: the index counted those a judge has settled since. */
  byRules?: number;
  /** A model's findings in force now, once read: both judges', where a run counts its own. */
  byModel?: number;
  t: Text;
}> = ({ projectId, nodes, head, onChanged, modelKey, keyPicker, compact = false, dismissed = 0, byRules, byModel, t }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [runs, setRuns] = useState<Record<Job, Run[]>>({ index: [], prepare: [], contradictions: [], realization: [] });
  const [model, setModel] = useState(false);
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

  // all that is left of what was asked for, the last first: none starts as the one before it stops
  const cancel = async () => {
    setError(null);
    try {
      const left = [...runs.realization, ...runs.contradictions, ...runs.prepare, ...runs.index];
      for (const r of left) if (!ended(r)) await api.cancelRun(projectId, r.id).fetch({});
    } catch (e) {
      setError(message(e));
    } finally {
      await read();
    }
  };

  const start = async () => {
    setError(null);
    setStarting(true);
    try {
      await startBuild(api, projectId, model, modelKey);
    } catch (e) {
      setError(message(e));
    } finally {
      // what was accepted before a failure is followed all the same
      await read();
      setStarting(false);
    }
  };

  const built = lastSucceeded(runs.index);
  /** The commit a result is of, where it is not the graph's own (said above). */
  const at = (r: Run) =>
    r.revision && r.revision !== built?.revision ? (
      <span className={styles.muted}> {t('check_at', { revision: r.revision.slice(0, 12) })}</span>
    ) : null;
  const failed = (list: Run[], name?: string) =>
    list[0]?.state === 'failed' && (
      <span className={styles.error}>
        {name && `${name}: `}
        {t('check_failed', { error: list[0].error ?? '' })}
      </span>
    );
  // one index run reads the rules, then the facts: it is in the row it is at
  const atFacts = (r: Run) => progressOf(r)?.stage === 'facts';
  const indexing = runs.index.find((r) => !ended(r));
  const asking = (
    [
      ['build_facts', [...runs.index.filter(atFacts), ...runs.prepare]],
      ['build_contradictions', runs.contradictions],
      ['build_realization', runs.realization],
    ] as const
  ).flatMap(([name, list]) => list.filter((r) => !ended(r)).map((r) => ({ name, r })));
  const asked = asking.find(({ r }) => r.state === 'running') ?? asking[0];
  const facts = factsRead(runs);
  const compared = lastSucceeded(runs.contradictions);
  const realized = lastSucceeded(runs.realization);
  const pairs = compared?.result?.pairs ?? 0;
  const judged = compared?.result?.judged ?? 0;
  const count = byRules ?? built?.result?.findings;
  const results: CheckResults = {
    rules:
      indexing && !atFacts(indexing) ? (
        <span className={styles.going}>{runLine(indexing, t)}</span>
      ) : (
        <>
          {!built && <span className={styles.muted}>{t('check_never')}</span>}
          {built && typeof count === 'number' && <span>{t('check_findings', { count })}</span>}
          {failed(runs.index)}
        </>
      ),
    model: asked ? (
      <span className={styles.going}>
        {t(asked.name)}: {runLine(asked.r, t)}
      </span>
    ) : (
      <>
        {!facts && !compared && !realized && <span className={styles.muted}>{t('check_never')}</span>}
        {(compared || (realized && byModel !== undefined)) && (
          <span>
            {t('check_findings', { count: byModel ?? compared?.result?.confirmed ?? 0 })}
            {dismissed > 0 && `, ${t(dismissed === 1 ? 'dismissed_one' : 'dismissed_many', { count: dismissed })}`}
            {compared && at(compared)}
            {pairs > judged && <span className={styles.muted}> {t('check_judged', { judged, pairs })}</span>}
            {compared?.result?.embeddings === false && <span className={styles.muted}> {t('status_by_names')}</span>}
          </span>
        )}
        {realized && (
          <span>
            {t('check_realized', { count: realized.result?.confirmed ?? 0 })}
            {at(realized)}
            {(realized.result?.answers?.length ?? 0) > 0 && (
              <Button size="sm" variant="link" aria-expanded={told} onClick={() => setTold((v) => !v)}>
                {t(told ? 'realized_hide' : 'realized_show')}
              </Button>
            )}
          </span>
        )}
        {facts && typeof facts.result?.facts === 'number' && (
          <span>
            {t('check_facts', { count: facts.result.facts })}
            {at(facts)}
          </span>
        )}
        {failed(runs.prepare, t('build_facts'))}
        {failed(runs.contradictions, t('build_contradictions'))}
        {failed(runs.realization, t('build_realization'))}
      </>
    ),
  };
  const open = opened ?? (!compact || nodes === 0);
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
        {built?.revision && head && head.slice(0, 12) !== built.revision.slice(0, 12) && (
          <Badge variant="outline" title={t('status_behind_hint')}>
            {t('status_behind', { revision: head.slice(0, 12) })}
          </Badge>
        )}
        {!open && going && <span className={styles.going}>{runLine(going, t)}</span>}
        <Button size="sm" variant="ghost" aria-expanded={open} onClick={() => setOpened(!open)}>
          {t(open ? 'checks_hide' : 'checks_show')} {open ? '▾' : '▸'}
        </Button>
      </div>
      {open && (
        <>
          <BuildChoice model={model} onModel={setModel} results={results} disabled={starting || !!going} t={t} />
          <div className={styles.statusRun}>
            <Button size="sm" disabled={starting || !!going} onClick={() => void start()}>
              {t(starting || going ? 'checks_running' : nodes === 0 ? 'status_build' : 'checks_run')}
            </Button>
            {going && (
              <Button size="sm" variant="link" onClick={() => void cancel()}>
                {t('run_cancel')}
              </Button>
            )}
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
type CheckResults = Record<'rules' | 'model', React.ReactNode>;

/** What to check: the rules always, and with one tick all that a model looks for. */
export const BuildChoice: React.FC<{
  model: boolean;
  onModel: (on: boolean) => void;
  /** Absent before the first build: there is nothing to tell yet. */
  results?: CheckResults;
  disabled?: boolean;
  t: Text;
}> = ({ model, onModel, results, disabled = false, t }) => {
  const id = useId();
  return (
    <ul className={styles.checks} aria-label={t('checks_title')}>
      {(['rules', 'model'] as const).map((check) => (
        <li key={check} className={styles.check} data-results={results ? '' : undefined}>
          <input
            id={`${id}-${check}`}
            type="checkbox"
            checked={check === 'rules' || model}
            // the rules always run
            disabled={disabled || check === 'rules'}
            aria-describedby={`${id}-${check}-hint`}
            onChange={(e) => onModel(e.target.checked)}
          />
          <div>
            <label htmlFor={`${id}-${check}`} className={styles.checkName}>
              {t(`build_${check}`)}
            </label>
            <p id={`${id}-${check}-hint`} className={styles.muted}>
              {t(`build_${check}_hint`)}
            </p>
          </div>
          {results && <div className={styles.checkResult}>{results[check]}</div>}
        </li>
      ))}
    </ul>
  );
};
