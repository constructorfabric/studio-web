/**
 * The project's graph at a glance, above every view: how many nodes it holds,
 * the index run that built it (or the one going on, with its stage and count),
 * and the runs a person starts from here: **Build graph** (an index run: the
 * structure and every deterministic finding, no model; optionally the facts a
 * model extracts, and then a contradictions run over the whole corpus, whose
 * confirmed conflicts are stored as findings; optionally a realization run, where a model checks
 * the requirements DESIGN answers only in words or names without a design element)
 * and **Prepare model reviews** (the facts and
 * embeddings every review with the model reads, made once ahead of the first,
 * so a review then asks only about what its change touched). A run
 * started elsewhere, or before a reload, is picked up and followed.
 */

import React, { useCallback, useEffect, useRef, useState } from 'react';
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
 * model's facts too), then, with `contradictions`, a contradictions run, which reads those facts.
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
  t: Text;
}> = ({ projectId, nodes, onChanged, modelKey, t }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [runs, setRuns] = useState<Record<Job, Run[]>>({ index: [], prepare: [], contradictions: [], realization: [] });
  const [build, setBuild] = useState<BuildOptions>({ facts: false, contradictions: false, cap: DEFAULT_CAP });
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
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

  const start = async (job: 'index' | 'prepare') => {
    setError(null);
    try {
      if (job === 'index') await startBuild(api, projectId, build, modelKey);
      else await api.startRun(projectId).fetch({ job, ...(modelKey ? { key: modelKey } : {}) });
    } catch (e) {
      setError(message(e));
    } finally {
      // what was accepted before a failure is followed all the same
      await read();
    }
  };

  const built = lastSucceeded(runs.index);
  // an index with facts, or a contradictions run, read every document's facts as a preparation does
  const prepared = factsRead(runs);
  const indexing = runs.index.find((r) => !ended(r));
  const preparing = runs.prepare.find((r) => !ended(r));
  const failed = runs.index[0]?.state === 'failed' ? runs.index[0] : null;
  const prepareFailed = runs.prepare[0]?.state === 'failed' ? runs.prepare[0] : null;
  const judging = runs.contradictions.find((r) => !ended(r));
  const judged = lastSucceeded(runs.contradictions);
  const judgeFailed = runs.contradictions[0]?.state === 'failed' ? runs.contradictions[0] : null;
  const realizing = runs.realization.find((r) => !ended(r));
  const realized = lastSucceeded(runs.realization);
  const realizeFailed = runs.realization[0]?.state === 'failed' ? runs.realization[0] : null;
  return (
    <div className={styles.status} aria-label={t('status_label')}>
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
      {indexing ? (
        <span className={styles.muted}>
          {t('status_indexing', { line: runLine(indexing, t) })} {stop(indexing)}
        </span>
      ) : (
        <>
          <Button size="sm" variant={nodes === 0 ? undefined : 'outline'} onClick={() => void start('index')}>
            {nodes ? t('status_rebuild') : t('status_build')}
          </Button>
          <BuildChoice value={build} onChange={setBuild} t={t} />
        </>
      )}
      {judging && (
        <span className={styles.muted}>
          {t('status_judging', { line: runLine(judging, t) })} {stop(judging)}
        </span>
      )}
      {!judging && judged && (
        <span className={styles.muted}>
          {t('status_judged', { count: judged.result?.confirmed ?? 0, revision: (judged.revision ?? '').slice(0, 12) })}
          {judged.result?.embeddings === false && ` ${t('status_by_names')}`}
        </span>
      )}
      {judgeFailed && !judging && (
        <span className={styles.error}>{t('status_judge_failed', { error: judgeFailed.error ?? '' })}</span>
      )}
      {realizing && (
        <span className={styles.muted}>
          {t('status_realizing', { line: runLine(realizing, t) })} {stop(realizing)}
        </span>
      )}
      {!realizing && realized && (
        <span className={styles.muted}>
          {t('status_realized', {
            count: realized.result?.confirmed ?? 0,
            revision: (realized.revision ?? '').slice(0, 12),
          })}
          {(realized.result?.answers?.length ?? 0) > 0 && (
            <Button size="sm" variant="link" aria-expanded={told} onClick={() => setTold((v) => !v)}>
              {t(told ? 'realized_hide' : 'realized_show')}
            </Button>
          )}
        </span>
      )}
      {realizeFailed && !realizing && (
        <span className={styles.error}>{t('status_realize_failed', { error: realizeFailed.error ?? '' })}</span>
      )}
      {failed && !indexing && <span className={styles.error}>{t('status_failed', { error: failed.error ?? '' })}</span>}
      {preparing ? (
        <span className={styles.muted}>
          {t('status_preparing', { line: runLine(preparing, t) })} {stop(preparing)}
        </span>
      ) : prepared ? (
        <span className={styles.muted}>
          {t('status_prepared', { revision: (prepared.revision ?? '').slice(0, 12) })}{' '}
          <Button size="sm" variant="link" onClick={() => void start('prepare')}>
            {t('status_prepare_again')}
          </Button>
        </span>
      ) : (
        <Button size="sm" variant="outline" onClick={() => void start('prepare')} title={t('status_prepare_hint')}>
          {t('status_prepare')}
        </Button>
      )}
      {prepareFailed && !preparing && (
        <span className={styles.error}>{t('status_prepare_failed', { error: prepareFailed.error ?? '' })}</span>
      )}
      {error && <span className={styles.error}>{error}</span>}
      {told && !realizing && realized?.result?.answers && <Realized answers={realized.result.answers} t={t} />}
    </div>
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

/** The model's parts of Build graph: off by default. */
export const BuildChoice: React.FC<{ value: BuildOptions; onChange: (v: BuildOptions) => void; t: Text }> = ({
  value,
  onChange,
  t,
}) => (
  <>
    <label className={styles.radio} title={t('build_facts_hint')}>
      <input
        type="checkbox"
        checked={value.facts || value.contradictions}
        disabled={value.contradictions}
        onChange={(e) => onChange({ ...value, facts: e.target.checked })}
      />
      {t('build_facts')}
    </label>
    <label className={styles.radio} title={t('build_contradictions_hint')}>
      <input
        type="checkbox"
        checked={value.contradictions}
        onChange={(e) => onChange({ ...value, contradictions: e.target.checked })}
      />
      {t('build_contradictions')}
    </label>
    <label className={styles.radio} title={t('build_realization_hint')}>
      <input
        type="checkbox"
        checked={!!value.realization}
        onChange={(e) => onChange({ ...value, realization: e.target.checked })}
      />
      {t('build_realization')}
    </label>
    {value.contradictions && (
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
          onChange={(e) =>
            onChange({ ...value, cap: Math.max(5, Math.min(500, Number(e.target.value) || DEFAULT_CAP)) })
          }
        />
        <span className={styles.muted}>{t('build_pairs')}</span>
      </label>
    )}
  </>
);
