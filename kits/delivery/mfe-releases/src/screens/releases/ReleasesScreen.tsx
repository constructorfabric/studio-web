/**
 * Project › Releases as four stages of the project's one path -- Build,
 * Images, Environment, Deploy, numbered 6-9 as on Overview -- drawn by the
 * shared `ProjectPath` on top, each chip with its state and its cause as the
 * server decides them (`GET /project-path` `stages`); the chip picked shows
 * its stage under the strip, one at a time. The stage, the build
 * whose images go and the environment they go to are kept in the address;
 * without a stage named the page opens on the first that failed or runs,
 * else Deploy. Deploy to… stays: one dialog over every target.
 */

import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ChildMfeBridge } from '@gears-frontx/react';
import { useSharedProperty } from '@gears-frontx/react';
import { Badge, Button } from '@gears-frontx/ui-kit';
import { PageEmpty, PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import {
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  isNotFound,
  openScreen,
  screenView,
  useHostChrome,
  useOrganizationId,
  usePollWhileVisible,
  writeListState,
  useScreenAvailability,
} from '@constructor-studio/mfe-shared';
import {
  ProjectPath as PathStrip,
  joinStages,
  stageOf,
  stagesFromDelivery,
  stagesOf,
  type PathStage,
} from '@constructor-studio/mfe-shared/path';
import type { Deployment, PathAction, PathStep, ProjectBuild, ProjectPath, ProjectTargets } from '../../api/types';
import { isOwnBuild } from '../../model/project-build';
import { ownStep } from '../../model/own-environment';
import { deployableBuilds } from '../../model/project-deploys';
import { OwnEnvironment } from './OwnEnvironment';
import { ROUTES, codeMovedOn, deploymentFromSearch, intentOf, shortSha, type Intent } from '../../model/path';
import { anyRunning, ideBuildsOf, type IdeBuild } from '@constructor-studio/project-git-shared';
import { ladderSteps } from '../../model/releases';
import {
  PATH_STAGES,
  STAGES,
  attentionStage,
  fitGap,
  hasDeployableImages,
  imagesFit,
  isStage,
  productBuilds,
  readReleaseAddress,
  releaseMap,
  writeReleaseAddress,
  type ReleaseAddress,
  type ReleaseMap,
  type StageId,
} from '../../model/release-map';
import { noProduct, targetKindOf } from '../../model/environment-targets';
import { initialRef, refError, refToSend } from '../../model/build-ref';
import { useReleasesTranslations } from '../../i18n';
import { DeployDialog } from './DeployDialog';
import { DeploymentDetail } from './DeploymentDetail';
import { PathStepNote } from './ProjectPath';
import { ProjectBindings } from './Bindings';
import { ProjectBuilds } from './Builds';
import { BuildPlan } from './BuildPlan';
import { BuildDialog } from './BuildDialog';
import { BuildSetup } from './BuildSetup';
import { BuildRefPicker, useBuildRefs } from './BuildRef';
import { EnvironmentConfig, EnvironmentPreviews } from './DeployActions';
import { NoProductLine, useTargetNames } from './Targets';
import { ENVIRONMENTS_ADDRESS, EnvironmentsGrid, environmentRows } from './EnvironmentsGrid';
import { EnvironmentDetail } from './Ladder';
import { DeployStage, ImagesStage, StageHead } from './Stages';
import {
  ErrorLine,
  OwnBuildProvider,
  ReleasesProvider,
  errText,
  useApi,
  useReleases,
  type OwnBuildValue,
  type ReleasesContextValue,
} from './parts';
import styles from './ReleasesScreen.module.css';

/** The project in scope, from the shell's shared property. */
function useProjectId(): string | null {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  return typeof project === 'string' && project ? project : null;
}

export const ReleasesScreen: React.FC<{ bridge: ChildMfeBridge | null }> = ({ bridge }) => {
  const { containerRef, dataTheme, language } = useHostChrome();
  const { t, loading } = useReleasesTranslations();
  const projectId = useProjectId();
  return (
    <div ref={containerRef} className={styles.screen} data-theme={dataTheme} data-project-releases>
      {loading ? (
        <ProjectPage title={null} busy>
          <PageLoading />
        </ProjectPage>
      ) : !projectId ? (
        <ProjectPage title={t('title')}>
          <PageEmpty title={t('no_project')} />
        </ProjectPage>
      ) : (
        // Keyed by the project: another project is another read, from nothing.
        <ProjectReleases
          key={projectId}
          projectId={projectId}
          base={{ t, language, projectId, organizationId: '', container: containerRef, bridge }}
        />
      )}
    </div>
  );
};

ReleasesScreen.displayName = 'ReleasesScreen';

/** The screen's context, with the project's organization once its targets say it. */
function ProjectReleases({ projectId, base }: { projectId: string; base: ReleasesContextValue }) {
  const [organizationId, setOrganizationId] = useState('');
  return (
    <ReleasesProvider value={{ ...base, organizationId }}>
      <Releases projectId={projectId} onOrganization={setOrganizationId} />
    </ReleasesProvider>
  );
}

/** The deploy the address names, read once as the screen opens. */
function addressedDeployment(): string | null {
  try {
    return deploymentFromSearch(window.location.search);
  } catch {
    return null;
  }
}

/** The address the screen opened with: the release's choices, and the
 *  environment a failed run on the organization overview leads to. */
function openingAddress(): ReleaseAddress {
  try {
    const address = readReleaseAddress(window.location.search);
    const env = /^environment-([0-9a-f-]{36})$/.exec(screenView(window.location.search) ?? '')?.[1] ?? null;
    return env && !address.env ? { ...address, env, stage: address.stage ?? 'environment' } : address;
  } catch {
    return { stage: null, build: null, env: null };
  }
}

function replaceSearch(search: string): void {
  if (search === window.location.search) return;
  window.history.replaceState(window.history.state, '', `${window.location.pathname}${search}${window.location.hash}`);
}

/**
 * Build to Deploy as the project's one path draws them: the server's
 * `stages`; from a server before them, its own steps; with no path answer at
 * all, the release map's states (what this screen read itself).
 */
export function releaseStages(path: ProjectPath | null, map: ReleaseMap): PathStage[] {
  const server = stagesOf(path?.stages);
  if (server) return server;
  const read = STAGES.map((id) => stageOf(id, PATH_STAGES[id], map[id].state, ''));
  return joinStages(read, stagesFromDelivery(path?.steps, PATH_STAGES));
}

/** How often the page reads again while a build runs or a deploy goes. */
const FOLLOW_MS = 10_000;

function Releases({ projectId, onOrganization }: { projectId: string; onOrganization: (id: string) => void }) {
  const { t, bridge } = useReleases();
  // Organization › Infrastructure is named only where its kit put the screen.
  const screens = useScreenAvailability();
  const noEnvironmentKey = screens.route(ROUTES.infrastructure) ? 'no_environment' : 'no_environment_admin';
  const api = useApi();
  // Where the query reads the builds; until the shell says, `/nodes` answers.
  const orgId = useOrganizationId();
  const [path, setPath] = useState<ProjectPath | null>(null);
  // Deploy to…: closed, or open on an environment or the Research target.
  const [dialog, setDialog] = useState<{ environmentId: string | null; research: boolean } | null>(null);
  // The deploy opened by itself: the address's, or one a step or a cause named.
  const [shown, setShown] = useState<string | null>(addressedDeployment);
  const [targets, setTargets] = useState<ProjectTargets | null>(null);
  const [deployments, setDeployments] = useState<Deployment[]>([]);
  const [builds, setBuilds] = useState<IdeBuild[]>([]);
  const [buildRead, setBuildRead] = useState<'loading' | 'ready' | 'failed'>('loading');
  const [deploymentError, setDeploymentError] = useState<string | null>(null);
  // When the screen last read: what "lost" and "took" are measured against.
  const [now, setNow] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [unavailable, setUnavailable] = useState(false);
  // Bumped to read again: after a change, and while a build runs.
  const [round, setRound] = useState(0);
  // The stage shown and the build and environment chosen, kept in the address.
  const [address, setAddress] = useState<ReleaseAddress>(openingAddress);
  // The stage the page opened on when the address named none: fixed once
  // read, so the page does not move under the reader as things change.
  const [opening, setOpening] = useState<StageId | null>(null);
  const panel = useRef<HTMLElement>(null);
  const changed = useCallback((message: string) => {
    setNotice(message);
    setRound((r) => r + 1);
  }, []);
  const follow = useCallback(() => setRound((r) => r + 1), []);

  const choose = useCallback((patch: Partial<ReleaseAddress>) => {
    setAddress((a) => {
      const next = { ...a, ...patch };
      replaceSearch(writeReleaseAddress(window.location.search, next));
      return next;
    });
  }, []);
  // Leaving the screen: the next place starts without the release's choices.
  useEffect(
    () => () => replaceSearch(writeReleaseAddress(window.location.search, { stage: null, build: null, env: null })),
    []
  );

  useEffect(() => {
    let live = true;
    // The path to running; an older backend has none and the screen goes on without it.
    // It carries the targets and the deploys the server read to make it; where it does
    // not (it failed, or the backend is older), they are read on their own.
    const pathRead = api
      .projectPath({ projectId, include: 'targets,deployments' })
      .fetch({ staleTime: 0 })
      .catch(() => null);
    void api.nodes({ projectId, type: 'build', limit: 200, sort: 'updated', orgId }).fetch({ staleTime: 0 }).then(
      (p) => {
        if (!live) return;
        setBuilds(ideBuildsOf(p.nodes ?? []));
        setBuildRead('ready');
      },
      () => {
        if (live) setBuildRead('failed');
      }
    );
    Promise.all([
      pathRead.then((pt) => pt?.targets ?? api.targets({ projectId }).fetch({ staleTime: 0 })),
      pathRead.then((pt) => pt?.deployments ?? api.deployments({ projectId }).fetch({ staleTime: 0 })).then(
        (data) => ({ data, error: null }),
        (e: unknown) => ({ data: null, error: errText(e) })
      ),
      pathRead,
    ])
      .then(([tg, d, pt]) => {
        if (!live) return;
        setNow(Date.now());
        setTargets(tg);
        setError(null);
        setUnavailable(false);
        setDeployments(d.data?.items ?? []);
        setDeploymentError(d.error);
        setPath(pt);
        onOrganization(tg.organization_id);
      })
      .catch((e: unknown) => {
        if (!live) return;
        setNow(Date.now());
        if (isNotFound(e)) setUnavailable(true);
        else setError(errText(e));
      });
    return () => {
      live = false;
    };
  }, [api, projectId, round, onOrganization, orgId]);

  // How the project builds: with its own build there is one implicit profile,
  // bound by itself, and the environment asks only for an address.
  const [projectBuild, setProjectBuild] = useState<ProjectBuild | null>(null);
  const [projectBuildRead, setProjectBuildRead] = useState(false);
  useEffect(() => {
    let live = true;
    api
      .projectBuild({ projectId })
      .fetch({ staleTime: 0 })
      .then((b) => live && setProjectBuild(b))
      .catch(() => live && setProjectBuild(null))
      .finally(() => live && setProjectBuildRead(true));
    return () => {
      live = false;
    };
  }, [api, projectId, round]);
  const own = isOwnBuild(projectBuild);
  const ownValue = useMemo<OwnBuildValue | null>(
    () => (own ? { bindings: targets?.bindings ?? [], defaultChart: !projectBuild?.chart } : null),
    [own, targets, projectBuild]
  );

  const environments = useMemo(() => targets?.environments.map((x) => x.environment) ?? [], [targets]);
  const names = useTargetNames(environments, path);
  // Builds run on and publish to a cluster's environment, never a Research one (ADR-0089).
  const clusterEnvironments = useMemo(() => environments.filter((e) => targetKindOf(e) === 'kubernetes'), [environments]);
  // No product yet: nothing to build or deploy, and the screen says so.
  const productMissing = noProduct(path);
  const blocked = productMissing ? t('no_product_short') : null;
  const productAction = path?.steps.find((step) => step.id === 'product')?.action;
  // Without Research (a project with its own build, or no kit) the build runs
  // in the cluster of the environment the path is about: a Kubernetes one.
  const clusterTarget =
    path && !path.research_kit
      ? (environments.find((e) => e.id === path.environment_id && targetKindOf(e) === 'kubernetes') ??
        environments.find((e) => targetKindOf(e) === 'kubernetes') ??
        null)
      : null;
  // The ref the build takes: the branch last pushed from the IDE when the
  // server knows it, else the base -- until somebody picks or types another.
  const { refs: buildRefs, refreshing: refreshingRefs, refreshFailed: refsRefreshFailed, refresh: refreshRefs } = useBuildRefs(
    projectId,
    !!clusterTarget,
    round
  );
  const [buildRef, setBuildRef] = useState<string | null>(null);
  const shownRef = buildRef ?? initialRef(buildRefs);
  // A build starts from the build dialog (#1052): it shows the plan first
  // and asks for what is missing. `ref` is the one it builds; `release` the
  // tip's branch a new release is built from.
  const [buildDialog, setBuildDialog] = useState<{ ref?: string; release?: string } | null>(null);
  const starting = buildDialog !== null;
  const buildInCluster = () => {
    if (!clusterTarget) return;
    setBuildDialog({ ref: refToSend(shownRef, buildRefs) });
  };

  // A new release: the tip of the project's branch built where builds run,
  // else the Build stage, where a build is started by hand.
  const tip = path?.tip ?? null;
  const buildNewRelease = () => {
    if (!clusterTarget || !tip) {
      show('build');
      return;
    }
    setBuildDialog({ ref: tip.branch, release: tip.branch });
  };
  const buildStarted = (buildId: string) => {
    if (!clusterTarget || !buildDialog) return;
    const environment = clusterTarget.name;
    const { ref, release } = buildDialog;
    changed(
      release
        ? t('new_release_started', { build: buildId, branch: release, environment })
        : ref
          ? t('cluster_build_started_ref', { build: buildId, environment, ref })
          : t('cluster_build_started', { build: buildId, environment })
    );
  };

  const steps = useMemo(
    () => (targets ? ladderSteps(targets.environments, deployments, builds) : []),
    [targets, deployments, builds]
  );
  const product = useMemo(() => productBuilds(builds), [builds]);
  const runningIn = steps.find((s) => !!s.runs)?.environment.name ?? null;
  const map = useMemo(
    () =>
      releaseMap({
        builds: product,
        steps,
        deployments,
        build: address.build,
        environment: address.env,
        productMissing,
        now,
      }),
    [product, steps, deployments, address.build, address.env, productMissing, now]
  );
  const ready = (!!targets || unavailable) && buildRead !== 'loading' && projectBuildRead;
  // Set once, as the first answers render (React's state derived in render).
  if (ready && opening === null) setOpening(attentionStage(map));
  const stage: StageId = address.stage ?? opening ?? 'deploy';
  // Read again while something moves: a build that says how far it is, a deploy under way.
  usePollWhileVisible(
    follow,
    FOLLOW_MS,
    anyRunning(builds, now) || steps.some((s) => s.state === 'deploying')
  );

  const show = (next: StageId, patch: Partial<ReleaseAddress> = {}) => {
    choose({ ...patch, stage: next });
    panel.current?.scrollIntoView?.({ block: 'nearest' });
  };
  const pathStep = (id: PathStep['id']) => path?.steps.find((s) => s.id === id);
  // The newest build holds older code than the branch's tip: how far behind.
  const buildStep = pathStep('build');
  const staleBuild =
    buildStep?.state === 'stale'
      ? (codeMovedOn(tip, builds.find((b) => b.buildId === buildStep.build_id)?.commit) ?? { commits: null })
      : null;

  // What a path step's or a cause's button does here.
  const onIntent = (intent: Intent, action: Partial<PathAction>) => {
    switch (intent.kind) {
      case 'screen':
        openScreen(bridge, intent.route);
        return;
      case 'tab':
        if (intent.tab === 'build') show('build');
        else show('environment', action.environment_id ? { env: action.environment_id } : {});
        return;
      case 'deploy':
        setDialog({ environmentId: intent.environmentId, research: intent.research });
        return;
      case 'deployment':
        setShown(intent.id);
        return;
      case 'url':
        window.open(intent.url, '_blank', 'noopener,noreferrer');
        return;
      case 'rebuild':
        if (clusterTarget) buildInCluster();
        else show('build');
        return;
      case 'release':
        buildNewRelease();
        return;
      default:
    }
  };

  // A build's images to the Deploy stage: the environment chosen stays when
  // they can go there, else the first that takes them.
  const deployImages = (b: IdeBuild) => {
    const current = map.environment.step?.environment;
    const keep = !!current && imagesFit(b, current);
    show('deploy', {
      build: b.buildId,
      env: keep && current ? current.id : (environments.find((e) => imagesFit(b, e))?.id ?? address.env),
    });
  };

  const imagesBuild = map.images.build;
  const environmentList = useMemo(
    () =>
      environmentRows(steps, (s) =>
        imagesBuild && hasDeployableImages(imagesBuild) ? fitGap(imagesBuild, s.environment, deployments).gap : 'none'
      ),
    [steps, imagesBuild, deployments]
  );
  const chooseEnvironment = useCallback((id: string) => choose({ env: id }), [choose]);
  // The Environment stage on the environments the chosen images can go to.
  const showFits = () => {
    replaceSearch(
      writeListState(window.location.search, { q: '', filters: { fits: 'yes' }, sort: null, page: 0 }, ENVIRONMENTS_ADDRESS)
    );
    show('environment');
  };
  const kit = !!path?.research_kit;
  const hasKubernetes = environmentList.some((r) => r.kind === 'kubernetes');
  const hasResearch = environmentList.some((r) => r.kind === 'research');
  const chosen = map.environment.step;
  // Build's own line says what comes next; the path speaks there only of what failed or blocks.
  const buildNote = [pathStep('build')].find((s) => s?.state === 'failed' || s?.state === 'blocked');
  const environmentNote = ownStep(pathStep('environment'), own);
  // With an own build: the build a deploy to the chosen environment takes --
  // the chosen images when they fit there, else the newest that does.
  const ownDeployBuild =
    own && chosen
      ? imagesBuild && imagesFit(imagesBuild, chosen.environment)
        ? imagesBuild
        : (deployableBuilds(product, chosen.environment)[0] ?? null)
      : null;
  const previewsHere = !!chosen && chosen.environment.kind !== 'research' && !!chosen.environment.previews;

  // A project with its own build: every deploy here binds its environment by itself.
  // The chosen environment's settings: opened under its row in the environments grid.
  const chosenDetail = (): React.ReactNode => (
    <>
      {targets && chosen && own && chosen.environment.kind !== 'research' && (
        <section className={styles.stack} data-environment-chosen={chosen.environment.name}>
          <h3 className={styles.subTitle}>{t('own_environment_title', { environment: chosen.environment.name })}</h3>
          <OwnEnvironment
            key={`${chosen.environment.id}-${round}`}
            step={chosen}
            names={names}
            bindings={targets.bindings}
            secrets={targets.secrets ?? []}
            defaultChart={!projectBuild?.chart}
            build={ownDeployBuild}
            blocked={blocked}
            onChanged={changed}
          />
          <EnvironmentPreviews env={chosen.environment} deployments={deployments} onChanged={changed} />
        </section>
      )}
      {targets && chosen && !(own && chosen.environment.kind !== 'research') && (
        <section className={styles.stack} data-environment-chosen={chosen.environment.name}>
          <h3 className={styles.subTitle}>
            {t(previewsHere ? 'environment_settings' : 'environment_settings_plain', {
              environment: chosen.environment.name,
            })}
          </h3>
          <EnvironmentDetail step={chosen} bindings={targets.bindings} />
          <EnvironmentPreviews env={chosen.environment} deployments={deployments} onChanged={changed} />
          <EnvironmentConfig
            key={`${chosen.environment.id}-${round}`}
            env={chosen.environment}
            bindings={targets.bindings}
            secrets={targets.secrets ?? []}
            onChanged={changed}
          />
        </section>
      )}
    </>
  );

  const page = (
    <ProjectPage
      title={t('title')}
      chips={unavailable && <Badge variant="secondary">{t('no_environments_here')}</Badge>}
      actions={
        targets && (
          <Button size="sm" variant="outline" onClick={() => setDialog({ environmentId: null, research: false })} data-deploy-to>
            {t('deploy_to')}
          </Button>
        )
      }
    >
      {!ready && !error && deploymentError === null && <PageLoading label={t('reading')} />}
      {productMissing && targets && <NoProductLine action={productAction} onIntent={onIntent} />}
      {shown && <DeploymentDetail key={shown} id={shown} onClose={() => setShown(null)} onIntent={onIntent} />}
      {dialog && targets && (
        <DeployDialog
          environments={environments}
          builds={builds}
          deployments={deployments}
          path={path}
          focus={dialog}
          onClose={() => setDialog(null)}
          onChanged={changed}
          onIntent={onIntent}
        />
      )}
      {buildDialog && clusterTarget && (
        <BuildDialog
          environment={clusterTarget}
          gitRef={buildDialog.ref}
          builds={builds}
          onClose={() => setBuildDialog(null)}
          onStarted={buildStarted}
        />
      )}
      {error && <ErrorLine>{error}</ErrorLine>}
      {deploymentError !== null && (
        <ErrorLine>
          {t('release_deployments_unavailable')} {deploymentError}
        </ErrorLine>
      )}
      {notice && (
        <div className={styles.notice} role="status" data-deploy-notice>
          {notice}
        </div>
      )}
      {(targets || unavailable) && (
        <PathStrip
          stages={releaseStages(path, map)}
          only={STAGES}
          selected={stage}
          tabIdPrefix="release-stage-"
          panelId="release-stage-panel"
          onOpen={(route) => openScreen(bridge, route)}
          // Build to Deploy are this screen's: the stage shows under the strip.
          onSelect={(s) => {
            if (!isStage(s.id)) return false;
            show(s.id);
            return true;
          }}
          // The stage's action as the path step's own (with its ids), through the screen's intents.
          onAction={(s) => {
            if (!s.action) return false;
            const step = path?.steps.find((p) => p.action?.kind === s.action?.kind);
            const action = step?.action ?? { kind: s.action.kind, label: s.action.label, commit: s.action.commit ?? null };
            const intent = intentOf(action, step?.deployment_id);
            if (intent.kind === 'none') return false;
            onIntent(intent, action);
            return true;
          }}
        />
      )}
      {staleBuild && tip && (
        <div className={styles.newRelease} data-new-release={tip.commit}>
          <span>
            {staleBuild.commits === null
              ? t('new_release_uncounted', { branch: tip.branch })
              : t.count('new_release_count', staleBuild.commits, { branch: tip.branch })}
          </span>
          <Button size="sm" disabled={!!blocked || starting} title={blocked ?? undefined} onClick={buildNewRelease} data-new-release-build>
            {t('action_build_release', { commit: shortSha(tip.commit) })}
          </Button>
        </div>
      )}
      {(targets || unavailable || error) && (
        <section
          ref={panel}
          id="release-stage-panel"
          role="tabpanel"
          aria-labelledby={`release-stage-${stage}`}
          className={styles.card}
          data-release-stage={stage}
        >
          {stage === 'build' && (
            <section className={styles.stack} data-stage-panel="build" data-releases-builds>
              <StageHead stage="build">
                {path?.research_kit && (
                  <Button
                    size="sm"
                    disabled={!!blocked}
                    title={blocked ?? t('research_run_title')}
                    onClick={() => setDialog({ environmentId: null, research: true })}
                    data-research-open
                  >
                    {t('research_run')}
                  </Button>
                )}
                {clusterTarget && (
                  <BuildRefPicker
                    refs={buildRefs}
                    value={shownRef}
                    onChange={setBuildRef}
                    disabled={starting}
                    refreshing={refreshingRefs}
                    refreshFailed={refsRefreshFailed}
                    onRefresh={refreshRefs}
                  />
                )}
                {clusterTarget && (
                  <Button
                    size="sm"
                    disabled={!!blocked || starting || refError(shownRef) !== null}
                    title={blocked ?? t('cluster_build_title', { environment: clusterTarget.name })}
                    onClick={buildInCluster}
                    data-cluster-build
                  >
                    {t('cluster_build', { environment: clusterTarget.name })}
                  </Button>
                )}
              </StageHead>
              {buildNote && <PathStepNote step={buildNote} onIntent={onIntent} />}
              <BuildPlan round={round} environments={clusterEnvironments} onChanged={changed} />
              {targets && (
                <BuildSetup round={round} bindings={targets.bindings} onChanged={changed} onEnvironment={() => show('environment')} />
              )}
              {buildRead === 'ready' && product.length === 0 && (
                <div className={styles.emptyState} data-releases-empty="builds">
                  <p className={styles.muted}>{t('builds_empty')}</p>
                </div>
              )}
              {buildRead === 'failed' && <ErrorLine>{t('release_builds_unavailable')}</ErrorLine>}
              <ProjectBuilds
                ideBuilds={builds}
                environments={environments}
                environmentsReady={targets !== null}
                round={round}
                now={now}
                runningIn={runningIn}
                onImages={(b) => show('images', { build: b.buildId })}
              />
            </section>
          )}
          {stage === 'images' && (
            <ImagesStage
              builds={product}
              map={map}
              pathStep={pathStep('image')}
              onPick={(id) => choose({ build: id })}
              onDeploy={deployImages}
              onFits={showFits}
              onStage={(s) => show(s)}
              onIntent={onIntent}
            />
          )}
          {stage === 'environment' && (
            <section className={styles.stack} data-stage-panel="environment" data-step="deploy">
              <StageHead stage="environment">
                {chosen && (
                  <Button
                    size="sm"
                    disabled={!!blocked}
                    title={blocked ?? undefined}
                    onClick={() => show('deploy')}
                    data-environment-next
                  >
                    {t('environment_next', { environment: chosen.environment.name })}
                  </Button>
                )}
              </StageHead>
              {environmentNote && <PathStepNote step={environmentNote} onIntent={onIntent} />}
              {unavailable ? (
                <p className={styles.muted}>{t('no_environments_backend')}</p>
              ) : (
                targets && (
                  <>
                    {!hasKubernetes && (
                      <div className={styles.stack} data-releases-empty="kubernetes">
                        <p className={styles.muted}>{t(noEnvironmentKey)}</p>
                        {noEnvironmentKey === 'no_environment' && (
                          <div className={styles.row}>
                            <Button size="sm" variant="outline" onClick={() => openScreen(bridge, ROUTES.infrastructure)}>
                              {t('open_build_infrastructure')}
                            </Button>
                          </div>
                        )}
                      </div>
                    )}
                    {kit && !hasResearch && <p className={styles.muted} data-releases-empty="research">{t('group_research_empty')}</p>}
                    {!kit && hasResearch && <p className={styles.muted}>{t('group_research_no_kit')}</p>}
                    {environmentList.length > 0 && (
                      <EnvironmentsGrid
                        rows={environmentList}
                        names={names}
                        selected={chosen?.environment.id ?? null}
                        blocked={blocked}
                        build={imagesBuild?.buildId ?? null}
                        own={own}
                        onSelect={chooseEnvironment}
                        detail={chosenDetail}
                      />
                    )}
                  </>
                )
              )}
              {targets && targets.environments.length > 0 && !own && (
                // Folded: the exception, not the way a release goes (ADR-0056 §1).
                <details className={styles.card} data-project-own-environments>
                  <summary className={styles.summary}>
                    <b>{t('own_environments')}</b> <span className={styles.muted}>{t('own_environments_sub')}</span>
                  </summary>
                  <ProjectBindings key={round} targets={targets} onSaved={() => changed(t('bindings_saved'))} />
                </details>
              )}
            </section>
          )}
          {stage === 'deploy' && (
            <DeployStage
              map={map}
              deployments={deployments}
              blocked={blocked}
              pathStep={pathStep('running')}
              tip={tip}
              onChanged={changed}
              onIntent={onIntent}
              onStage={(s) => show(s)}
              onShow={setShown}
            />
          )}
        </section>
      )}
    </ProjectPage>
  );
  return <OwnBuildProvider value={ownValue}>{page}</OwnBuildProvider>;
}
