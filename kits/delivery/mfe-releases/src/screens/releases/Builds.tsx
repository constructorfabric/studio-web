/**
 * A project's builds (ADR-0045, ADR-0048 §9), the release map's Build stage:
 * the prototype's builds-tab.tsx (00828880) carried over in part. One line
 * says where the builds stand; then the product's builds, from Research,
 * Studio, the IDE or CI, as one list (BuildsGrids.tsx, the kit's DataGrid as
 * Specs, #1076): the newest open under it with how far it got, its log, what
 * failed and whose it is to fix, and what it made -- which the Images stage
 * shows. Last and folded, the CI runs of the project's repositories: a run is
 * a build of this product only when its workflow is the project's build
 * workflow, which is then among the builds even when it left no manifest.
 */

import { Fragment, useCallback, useEffect, useMemo, useState } from 'react';
import { Badge, Button, NativeSelect, NativeSelectOption } from '@gears-frontx/ui-kit';
import {
  isNotFound,
  kitAbsent,
  openScreen,
  runWhenVisible,
  useOrganizationId,
  useScreenAvailability,
  type KitAbsence,
} from '@constructor-studio/mfe-shared';
import { KitAbsentState } from '@constructor-studio/mfe-shared/page';
import type { BuildLog, DeployEnvironment, ProjectBuildConfig } from '../../api/types';
import {
  buildWorkflowOf,
  buildsHeadline,
  buildsOf,
  ciReadFailures,
  failureCause,
  isBuildWorkflow,
  isLost,
  placeLines,
  productBuildsOf,
  repoPathsOf,
  stepToShow,
  workflowsOf,
  type BuildRun,
  type BuildWorkflow,
  type IdeBuild,
  type StageState,
} from '@constructor-studio/project-git-shared';
import { recordedProgress } from '../../model/environment-targets';
import { ResearchProgress } from './ResearchProgress';
import { buildsHint } from '../../model/pipeline';
import { ROUTES } from '../../model/path';
import { BuildOutputs } from './BuildOutputs';
import { CiRunsGrid, ProductBuildsGrid, STAGE_MARK } from './BuildsGrids';
import { ErrorLine, errText, useApi, useReleases } from './parts';
import { NextLine } from './NextLine';
import styles from './ReleasesScreen.module.css';

/** At most this many runs are read: the sync keeps the newest few hundred per repository. */
const LIMIT = 200;

/** How often an open log is read again while its build runs. */
const LOG_FOLLOW_MS = 5_000;

/** A pod step's state as a stage's, for its mark. */
const STEP_STAGE: Record<string, StageState> = { passed: 'done', running: 'running', failed: 'failed', waiting: 'waiting' };

export function ProjectBuilds({
  ideBuilds,
  environments,
  environmentsReady = true,
  round,
  now,
  onImages,
  runningIn = null,
}: {
  /** Show a build's images: the Images stage, on that build. */
  onImages: (build: IdeBuild) => void;
  /** The product's builds as recorded (`build` nodes), read by Releases. */
  ideBuilds: IdeBuild[];
  /** The environment something of the product runs in, when one does: with no build on record it was built outside Studio. */
  runningIn?: string | null;
  environments: DeployEnvironment[];
  environmentsReady?: boolean;
  /** Bumped by Releases when it read again: read the runs again too. */
  round: number;
  /** When Releases last read: what "lost" and "took" are measured against. */
  now: number;
}) {
  const { t, projectId, bridge } = useReleases();
  const api = useApi();
  // Where the query reads the artifacts; until the shell says, `/nodes` answers.
  const orgId = useOrganizationId();
  const [config, setConfig] = useState<ProjectBuildConfig | null>(null);
  // The CI runs of the project's repositories, and what the repositories say
  // about reading them: Build in CI lists them, and the build workflow's are
  // among the product's builds.
  const [runs, setRuns] = useState<BuildRun[] | null>(null);
  const [runsError, setRunsError] = useState<string | null>(null);
  // The CI runs are project-git's (studio-artifact-ingest): without that kit there are none to list.
  const [runsAbsent, setRunsAbsent] = useState<KitAbsence | null>(null);
  const [ciFailures, setCiFailures] = useState<{ repo: string; error: string }[]>([]);
  const [repoPaths, setRepoPaths] = useState<Map<string, string>>(new Map());

  useEffect(() => {
    let live = true;
    api
      .projectConfig({ projectId })
      .fetch({ staleTime: 0 })
      .then((c) => live && setConfig(c.value ?? {}))
      .catch((e: unknown) => live && setConfig(isNotFound(e) ? {} : null));
    // The repositories say whether their CI could be read at all: no runs and
    // "could not read the runs" are different answers. They also name the
    // repository a run belongs to, which Build in CI needs.
    api
      .nodes({ projectId, type: 'repo', limit: 200, orgId })
      .fetch({ staleTime: 0 })
      .then((page) => {
        if (!live) return;
        setCiFailures(ciReadFailures(page.nodes ?? []));
        setRepoPaths(repoPathsOf(page.nodes ?? []));
      })
      .catch(() => live && setCiFailures([]));
    api
      .nodes({ projectId, type: 'workflow_run', limit: LIMIT, sort: 'updated', orgId })
      .fetch({ staleTime: 0 })
      .then((page) => {
        if (!live) return;
        setRuns(buildsOf(page.nodes ?? []));
        setRunsError(null);
        setRunsAbsent(null);
      })
      .catch((e: unknown) => {
        if (!live) return;
        const why = kitAbsent(e, { kit: 'project-git' });
        setRunsAbsent(why);
        setRunsError(why ? null : errText(e));
      });
    return () => {
      live = false;
    };
  }, [api, projectId, round, orgId]);

  const builds = useMemo(
    () => productBuildsOf(ideBuilds, runs ?? [], config?.build, repoPaths),
    [ideBuilds, runs, config, repoPaths]
  );

  // Building in Studio is not in this portal yet (parity.md): the line says
  // what it can without it.
  const screens = useScreenAvailability();
  const kubernetes = environments.filter((environment) => environment.kind !== 'research');
  const registryTarget = kubernetes.find((environment) => !environment.project_id && !environment.registry_connection_id);
  const hasRegistry = kubernetes.some((environment) => environment.registry_connection_id);
  const researchOnly = kubernetes.length === 0 && environments.some((environment) => environment.kind === 'research');
  const latestBuild = builds.find((build) => build.action !== 'run');
  const configureBuild = environmentsReady && !latestBuild && !runningIn && !hasRegistry && !researchOnly;
  const failedCiUrl = latestBuild?.where === 'ci' && latestBuild.status === 'failed'
    && latestBuild.url && /^https?:\/\//i.test(latestBuild.url) ? latestBuild.url : null;
  // What runs with no build on record was built outside Studio (the IDE or CI): the
  // path already says Build and Image are done, and "Nothing built yet" under it
  // contradicted it (walk 2026-11-17).
  const hint =
    runningIn && !latestBuild
      ? { text: t('build_outside_hint', { environment: runningIn }), tone: 'done' as const }
      : configureBuild
        ? {
            text: registryTarget
              ? t('build_registry_missing', { environment: registryTarget.name })
              : t('build_environment_missing'),
            tone: 'todo' as const,
          }
        : !latestBuild
          ? { text: t(researchOnly ? 'build_in_research_hint' : 'build_registry_ready'), tone: 'todo' as const }
          : buildsHint(builds, false, now, screens.route(ROUTES.infrastructure));

  return (
    <section className={styles.stack} data-release-builds>
      <NextLine hint={hint} />
      {failedCiUrl && (
        <a href={failedCiUrl} target="_blank" rel="noreferrer" className={styles.link}>
          {t('open_ci_run')}
        </a>
      )}
      {configureBuild && screens.route(ROUTES.infrastructure) && (
        <Button size="sm" variant="outline" onClick={() => openScreen(
          bridge, ROUTES.infrastructure, registryTarget ? `build-registry-${registryTarget.id}` : 'build-environment'
        )}>
          {t(registryTarget ? 'configure_build_registry' : 'open_build_infrastructure')}
        </Button>
      )}
      <ProductBuilds builds={builds} now={now} onImages={onImages} />
      {/* Nothing to show from CI yet (no run, no build workflow chosen): the
          section only puzzled people (Glasshouse, a Gitea repository). */}
      {!(runs && runs.length === 0 && !config?.build && !runsError) && (
      <details className={styles.card} data-build-in-ci>
        <summary className={styles.summary}>
          <b>{t('build_in_ci_title')}</b>{' '}
          <span className={styles.muted}>{t('build_in_ci_about')}</span>
          {runs && <span className={styles.muted}> · {t.count('ci_runs_count', runs.length)}</span>}
        </summary>
        <InCi
          config={config}
          setConfig={setConfig}
          runs={runs}
          error={runsError}
          absent={runsAbsent}
          failures={ciFailures}
          repoPaths={repoPaths}
          builds={ideBuilds}
          now={now}
        />
      </details>
      )}
      {/* Glasshouse only: a build's file leaves through a reviewed download. */}
      <BuildOutputs round={round} />
    </section>
  );
}

/** The repository's CI builds the product: the CI runs of the project's
 *  repositories, the chosen workflow's newest first, with Build in CI and
 *  Use as the build workflow; a run that published the product says what. */
function InCi({
  config,
  setConfig,
  runs,
  error,
  absent,
  failures,
  repoPaths,
  builds,
  now,
}: {
  config: ProjectBuildConfig | null;
  setConfig: (c: ProjectBuildConfig) => void;
  runs: BuildRun[] | null;
  error: string | null;
  /** The CI runs' kit is not here: said instead of the list. */
  absent: KitAbsence | null;
  failures: { repo: string; error: string }[];
  repoPaths: Map<string, string>;
  /** The product's builds as recorded: a pipeline's names its run. */
  builds: IdeBuild[];
  now: number;
}) {
  const { t, projectId } = useReleases();
  const api = useApi();
  const [workflow, setWorkflow] = useState('');
  const [branch, setBranch] = useState('');
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const published = useMemo(
    () => new Map(builds.filter((b) => b.where === 'ci' && b.chartVersion).map((b) => [b.buildId, b.chartVersion])),
    [builds]
  );
  const workflows = useMemo(() => workflowsOf(runs ?? []), [runs]);
  const setting = config?.build ?? null;
  // The project's build workflow first; else the workflow that runs most,
  // which is usually the one that builds, until a member picks another.
  const settingName = useMemo(
    () => workflows.find((w) => isBuildWorkflow(setting, buildWorkflowOf(runs ?? [], w.name, repoPaths)))?.name ?? '',
    [workflows, setting, runs, repoPaths]
  );
  const chosen = workflow || settingName || workflows[0]?.name || '';
  const candidate = useMemo(() => buildWorkflowOf(runs ?? [], chosen, repoPaths), [runs, chosen, repoPaths]);
  const chosenIsTheBuild = isBuildWorkflow(setting, candidate);
  const branches = useMemo(
    () =>
      [...new Set((runs ?? []).filter((r) => r.workflow === chosen).map((r) => r.branch).filter(Boolean))] as string[],
    [runs, chosen]
  );
  // One array while nothing changed: every new one reloads the grid.
  const matching = useMemo(
    () => (runs ?? []).filter((r) => r.workflow === chosen && (!branch || r.branch === branch)),
    [runs, chosen, branch]
  );

  const act = async (what: () => Promise<string>) => {
    setBusy(true);
    setNote(null);
    setActionError(null);
    try {
      setNote(await what());
    } catch (e) {
      setActionError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const makeTheBuild = (picked: BuildWorkflow) =>
    act(async () => {
      // The config is one object: read now, so nothing written since is lost.
      const current = await api
        .projectConfig({ projectId })
        .fetch({ staleTime: 0 })
        .then((c) => c.value ?? {})
        .catch((e: unknown) => {
          if (isNotFound(e)) return {};
          throw e;
        });
      const next = { ...current, build: picked };
      await api.putProjectConfig(projectId).fetch(next);
      setConfig(next);
      return t('build_workflow_set', { workflow: picked.workflow, repo: picked.repo });
    });

  const startBuild = (picked: BuildWorkflow) =>
    act(async () => {
      const r = await api.dispatchBuild(projectId).fetch({
        repo: picked.repo,
        workflow: picked.workflow,
        ...(branch ? { ref: branch } : {}),
      });
      return t('ci_started', { workflow: r.workflow, ref: r.ref, repo: r.repo });
    });

  return (
    <div className={styles.stack}>
      {failures.map((f) => (
        <ErrorLine key={f.repo}>{t('ci_unreadable', { repo: f.repo, error: f.error })}</ErrorLine>
      ))}
      {absent && <KitAbsentState absence={absent} compact />}
      {error && <ErrorLine>{error}</ErrorLine>}
      {actionError && <ErrorLine>{actionError}</ErrorLine>}
      {note && (
        <div className={styles.notice} data-builds-ci-note>
          {note}
        </div>
      )}
      {!error && !absent && runs === null && <p className={styles.muted}>{t('ci_loading')}</p>}
      {runs && runs.length === 0 && (
        <div data-builds-empty>
          <b>{t('ci_none')}</b> <span className={styles.muted}>{t('ci_none_body')}</span>
        </div>
      )}
      {runs && runs.length > 0 && (
        <>
          <div className={styles.headRow}>
            <div>
              <h3 className={styles.subTitle} data-builds-headline>
                {buildsHeadline(runs, chosen || null, branch || null)}
              </h3>
              <div data-builds-workflow-state>
                {chosenIsTheBuild ? (
                  <Badge variant="success" title={t('build_workflow_is_this')}>
                    {t('the_build_workflow')}
                  </Badge>
                ) : setting ? (
                  <Badge variant="secondary" title={t('build_workflow_is', { workflow: setting.workflow, repo: setting.repo })}>
                    {t('build_workflow_named', { workflow: setting.workflow })}
                  </Badge>
                ) : (
                  <Badge variant="warning" title={t('build_workflow_unset_why')}>
                    {t('build_workflow_unset')}
                  </Badge>
                )}
              </div>
            </div>
            <div className={styles.row}>
              <NativeSelect
                aria-label={t('workflow')}
                value={chosen}
                onChange={(e) => {
                  setWorkflow(e.target.value);
                  // The branch picked may not exist in the other workflow.
                  setBranch('');
                }}
              >
                {workflows.map((w) => (
                  <NativeSelectOption key={w.name} value={w.name}>
                    {w.name} ({w.runs})
                  </NativeSelectOption>
                ))}
              </NativeSelect>
              <NativeSelect aria-label={t('branch')} value={branch} onChange={(e) => setBranch(e.target.value)}>
                <NativeSelectOption value="">{t('every_branch')}</NativeSelectOption>
                {branches.map((b) => (
                  <NativeSelectOption key={b} value={b}>
                    {b}
                  </NativeSelectOption>
                ))}
              </NativeSelect>
              {candidate && !chosenIsTheBuild && (
                <Button size="sm" variant="outline" disabled={busy} onClick={() => void makeTheBuild(candidate)} data-builds-set>
                  {t('use_as_build_workflow')}
                </Button>
              )}
              <Button
                size="sm"
                disabled={busy || !candidate}
                title={
                  candidate
                    ? t('ci_start_title', { workflow: candidate.workflow, branch: branch || t('repo_branch') })
                    : t('ci_no_file')
                }
                onClick={() => candidate && void startBuild(candidate)}
                data-builds-start
              >
                {busy ? t('starting') : t('build_in_ci')}
              </Button>
            </div>
          </div>
          <CiRunsGrid runs={matching} now={now} published={published} />
        </>
      )}
    </div>
  );
}

/** The product's builds, newest first -- run by Studio, the IDE or CI -- as
 *  one list. The newest is open under its row: its log, what failed or what it
 *  published, and Deploy; another opens on a click on its row, and a second
 *  click closes it. A Studio build whose Job's hour is long past without word
 *  is lost, not running. */
function ProductBuilds({
  builds,
  now,
  onImages,
}: {
  builds: IdeBuild[];
  now: number;
  onImages: (build: IdeBuild) => void;
}) {
  const { t } = useReleases();
  // One array while nothing changed: every new one reloads the grid.
  const product = useMemo(() => builds.filter((b) => b.action !== 'run'), [builds]);
  // `undefined`: the newest, until the reader opens or closes one.
  const [open, setOpen] = useState<string | null | undefined>(undefined);
  const shown = open === undefined ? (product[0]?.id ?? null) : open;
  const toggle = useCallback((b: IdeBuild) => setOpen(shown === b.id ? null : b.id), [shown]);
  const close = useCallback(() => setOpen(null), []);
  const renderOpen = useCallback(
    (row: IdeBuild) => {
      // The build as last read (a running one moves on), not as the grid's page last loaded it.
      const b = product.find((x) => x.id === row.id) ?? row;
      return (
        <section data-product-build-open={b.buildId}>
          <h3 className={styles.subTitle}>
            {b.product ?? t('the_product')}
            {b.profile ? <span className={styles.muted}> · {b.profile}</span> : null}
            <span className={styles.muted}> · {b.buildId}</span>
          </h3>
          <BuildDetails build={b} lost={isLost(b, now)} now={now} onImages={onImages} />
        </section>
      );
    },
    [product, t, now, onImages]
  );
  if (product.length === 0) return null;
  const opened = product.find((b) => b.id === shown);
  return (
    <section className={styles.stack} data-product-builds>
      <ProductBuildsGrid
        builds={product}
        now={now}
        open={opened?.id ?? null}
        onToggle={toggle}
        renderOpen={renderOpen}
        onClose={close}
      />
    </section>
  );
}

/** One build, open under its row: where it ran, how far a running one is,
 *  its log, what failed and whose it is to fix, and what it made, which the
 *  Images stage shows. */
function BuildDetails({
  build: b,
  lost,
  now,
  onImages,
}: {
  build: IdeBuild;
  lost: boolean;
  now: number;
  onImages: (build: IdeBuild) => void;
}) {
  const { t, language } = useReleases();
  const cause = b.status === 'failed' ? failureCause(b, now) : null;
  // An own build (the repository's Dockerfile) uses no Gearbox engine.
  const place = b.place ? placeLines(b.place).filter((l) => !(b.profile === 'own' && l.label === 'Gearbox')) : [];
  const progress = b.where === 'research' ? recordedProgress(b) : null;
  return (
    <div className={styles.stack} data-build-card={b.buildId} data-build-card-status={lost ? 'lost' : b.status}>
      {b.branch && (
        <div className={styles.muted}>
          {t('from_branch')} <code>{b.branch}</code>
        </div>
      )}
      {place.length > 0 && (
        <dl className={styles.facts} data-build-place>
          {place.map((l) => (
            <Fragment key={l.label}>
              <dt>{l.label}</dt>
              <dd>
                <code>{l.value}</code>
              </dd>
            </Fragment>
          ))}
        </dl>
      )}
      {lost && (
        <p className={styles.muted} data-build-lost>
          {b.status === 'failed' && b.failure
            ? b.failure
            : t('lost_body', {
                since: b.startedAt ? new Date(b.startedAt).toLocaleString(language) : t('it_started'),
              })}
        </p>
      )}
      {progress && (
        <div className={styles.stack} data-build-progress>
          <ResearchProgress progress={progress} />
          <span className={styles.muted}>{t('research_build_follow')}</span>
        </div>
      )}
      {b.where === 'studio' && <BuildLogPanel buildId={b.buildId} running={b.status === 'running'} />}
      {cause && !lost && (
        <p className={styles.muted} data-build-cause={cause.kind}>
          {cause.next}
        </p>
      )}
      {b.status === 'failed' && !lost && b.failure && (
        <div className={`${styles.error} ${styles.pre}`} data-ide-build-failure>
          {b.failureStep ? `${b.failureStep}: ` : ''}
          {b.failure}
        </div>
      )}
      {b.url && (
        <div className={styles.muted} data-build-run>
          <a href={b.url} target="_blank" rel="noreferrer">
            {t('its_ci_run')}
          </a>
        </div>
      )}
      {b.images.length > 0 || b.chartRef ? (
        <div className={styles.row} data-build-made>
          <span className={styles.muted}>
            {b.images.length > 0 ? t.count('build_made_images', b.images.length) : t('build_made_chart', { version: b.chartVersion ?? '' })}
          </span>
          {(b.charts?.length ?? 0) > 1 && (
            <span className={styles.muted} data-build-charts>
              {t('build_made_charts', { charts: (b.charts ?? []).map((c) => (c.source ? `${c.product} (${c.source})` : c.product)).join(', ') })}
            </span>
          )}
          <Button size="sm" variant="outline" onClick={() => onImages(b)} data-build-see-images>
            {t('build_see_images')}
          </Button>
        </div>
      ) : b.outputs.length > 0 ? (
        <div className={styles.muted}>{b.outputs.join(', ')}</div>
      ) : null}
    </div>
  );
}

/** A build Studio runs, step by step with the end of each step's log, read
 *  from its pod on demand and again every LOG_FOLLOW_MS while it runs. The
 *  pod is the truth here: a step that failed shows failed even before the
 *  build's record says so. */
function BuildLogPanel({ buildId, running }: { buildId: string; running: boolean }) {
  const { t, projectId } = useReleases();
  const api = useApi();
  const [open, setOpen] = useState(false);
  const [log, setLog] = useState<BuildLog | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [step, setStep] = useState<string | null>(null);
  const live = !log || log.steps.some((s) => s.state === 'running' || (running && s.state === 'waiting'));

  useEffect(() => {
    if (!open) return;
    let alive = true;
    let timer: number | undefined;
    let shown: (() => void) | undefined;
    const read = () =>
      api
        .buildLog({ projectId, buildId })
        .fetch({ staleTime: 0 })
        .then((l) => {
          if (!alive) return;
          setLog(l);
          setError(null);
        })
        .catch((e: unknown) => alive && setError(errText(e)))
        .finally(() => {
          // The next read waits for a hidden tab to be shown.
          if (alive && live)
            timer = window.setTimeout(() => (shown = runWhenVisible(() => void read())), LOG_FOLLOW_MS);
        });
    void read();
    return () => {
      alive = false;
      window.clearTimeout(timer);
      shown?.();
    };
  }, [api, open, projectId, buildId, live]);

  const shown = step ?? stepToShow(log?.steps ?? []);
  const text = log?.steps.find((s) => s.step === shown)?.log ?? '';
  return (
    <div data-build-log={buildId}>
      <button type="button" className={styles.link} onClick={() => setOpen((o) => !o)} data-build-log-toggle>
        {open ? t('log_hide') : t('log_show')}
      </button>
      {open && (
        <div className={styles.stack}>
          {error && <ErrorLine>{error}</ErrorLine>}
          {!log && !error && <div className={styles.muted}>{t('log_reading')}</div>}
          {log && (
            <>
              <div className={styles.row}>
                <div className={styles.chips} role="tablist" aria-label={t('log_steps')}>
                  {log.steps.map((s) => (
                    <Button
                      key={s.step}
                      size="sm"
                      variant={shown === s.step ? 'secondary' : 'ghost'}
                      role="tab"
                      aria-selected={shown === s.step}
                      disabled={s.state === 'waiting'}
                      onClick={() => setStep(s.step)}
                      data-build-log-step={s.step}
                      data-build-log-state={s.state}
                    >
                      {STAGE_MARK[STEP_STAGE[s.state] ?? 'waiting']} {s.step}
                    </Button>
                  ))}
                </div>
                <span className={styles.muted}>
                  {log.environment} · <code>{log.namespace}</code>
                  {live ? ` · ${t('log_following')}` : ''}
                </span>
              </div>
              {shown ? (
                <pre className={styles.log} data-build-log-text>
                  {text || t('log_empty')}
                </pre>
              ) : (
                <div className={styles.muted}>{t('log_no_step')}</div>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}
