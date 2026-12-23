/**
 * Project › Overview: how the project is doing (the prototype's
 * `project-overview.tsx`, ADR-0068 §1 — the shell's, not a kit's). One read,
 * `GET /studio-organizations/v1/project-status`, the server's answer to what
 * the prototype computed from nine (`project-overview-model.ts`,
 * `project-path.ts`):
 *
 *   1. ONE verdict — On track, At risk or Blocked — its reason in a phrase,
 *      "+N more below", and ONE primary action: the next step of the path
 *      (Open IDE once the path is done).
 *   2. The project's ONE path, sources to running product: the Git kit's,
 *      in the `project.overview.lead` slot (activity-mfe `overviewPath`):
 *      a Studio with no kits has no path to walk (2026-12-01).
 *   3. What to do now: the signals behind the verdict, worst first, one
 *      sentence and one action a row; what the server could not read is
 *      named ("Not read: …"), never counted as nothing wrong; then the
 *      project type's next steps (`WhatToDoNow`, `NextSteps`).
 *
 * Laid out like a repository's home page: a header row (the project, its
 * verdict, the primary actions, when the status was computed), a wide main
 * column — the `project.overview.lead` slot (the path), What to do now, the
 * `project.overview.content` slot (cards) — and a narrow sidebar: About and
 * Repositories, then the `project.overview.side` slot (the kits' compact
 * sections: deployments, team, languages). Which column a kit's block goes in
 * is the slot its manifest names; this screen names no kit. Where the screen
 * is narrower than ~900px the sidebar goes below the main column.
 *
 * Actions open other screens through the shell (`openScreen`). The tab a
 * step or signal names is found among the project tabs the shell publishes,
 * by its name in the model, its route, or a name its kit claims for it
 * (`projectTab`), so this screen names no kit's tab. A tab no screen here
 * answers (the pull requests list) gets no button rather than a dead one,
 * and neither does a kit's tab where that kit is not installed for the
 * project (`useScreenAvailability`). Where the deployment opens an IDE only in Construct
 * Browser and this is another browser (`refusal`), Open IDE is shown
 * disabled with the reason as its tooltip. The status is read again when a
 * background run ends (studio-events). A 503 is the server saying
 * studio-mcp is down: shown as an error, not as an empty project.
 */

import React, { useState } from 'react';
import { apiRegistry, useApiQuery, useMfeBridge } from '@gears-frontx/react';
import { Badge, Button, Skeleton } from '@gears-frontx/ui-kit';
import {
  DerivedViewStrip,
  EDITOR_TAB,
  errorMessage,
  isRunEndingFor,
  KitContentSlot,
  openScreen,
  responseStatus,
  useScreenAvailability,
  useStudioEventRefresh,
} from '@constructor-studio/mfe-shared';
import { ProjectStatusApiService } from '../../../../api/ProjectStatusApiService';
import { VERDICT_VARIANT, nextStep, type ProjectStatus } from '../../../../model/projectStatus';
import { useOverviewSectionTranslations } from '../../../../i18n';
import styles from './OverviewSection.module.css';
import { NextSteps } from './NextSteps';
import { ProjectAbout, ProjectRepositories, SOURCES_ROUTE } from './OverviewSidebar';
import { useProjectType } from './useProjectType';
import { WhatToDoNow } from './WhatToDoNow';

type Text = ReturnType<typeof useOverviewSectionTranslations>['t'];

/**
 * How long a project's status is shown without asking again. It was read on
 * every tab click and window refocus (`staleTime: 0`), each a read of every
 * gear behind it (studio-web#1077).
 */
const STATUS_FRESH_MS = 60_000;

/** The route an action opens here, or null: not in this portal, or its kit not installed. */
type Reach = (target: string, key?: string, kit?: string | null) => string | null;

export const OverviewSection: React.FC<{
  projectId: string;
  /** The organization on screen: whose domain model a next step's `field:` is read from. */
  orgId?: string | null;
  /** The project's name and when it was made, as its tenant says: the header and About show them. */
  projectName?: string | null;
  createdAt?: string | null;
}> = ({ projectId, orgId = null, projectName = null, createdAt = null }) => {
  const { t, loading } = useOverviewSectionTranslations();
  const { type, config } = useProjectType(projectId, orgId);
  const bridge = useMfeBridge();
  const availability = useScreenAvailability();
  // The server names the kit each signal and step belongs to and leaves out
  // those of kits not installed (ADR-0070 §7); the shell's answer is asked
  // too, so a kit removed since the read offers no dead button.
  const reach: Reach = (target, key, kit) => {
    const route = availability.projectTab(target, key);
    return route && availability.route(route) && availability.kit(kit) ? route : null;
  };
  // Kept a minute per project: the server reads every gear behind it, and a
  // tab click or a window refocus within that minute shows the answer it
  // has. What moves the status on — a run ending, the Refresh button — reads
  // it again at once.
  const read = useApiQuery(apiRegistry.getService(ProjectStatusApiService).status({ projectId }), {
    staleTime: STATUS_FRESH_MS,
  });
  // A run that ended — a sync, a build, a deploy — may have moved the verdict
  // or the path: read the status again (the shell's live channel, scoped to
  // the organization on screen), keeping the old answer on screen meanwhile.
  // Not Studio's own work (a sweep, a delivered notice), and not a run that
  // names another project. A run event names no project today, so any work
  // run ending in the organization still reads this status again.
  useStudioEventRefresh(isRunEndingFor(projectId), () => void read.refetch());
  const open = (route: string | null) => {
    if (route) openScreen(bridge, route);
  };
  /** ↻: compute the status now, then show it. */
  const [recomputing, setRecomputing] = useState(false);
  const recompute = () => {
    setRecomputing(true);
    apiRegistry
      .getService(ProjectStatusApiService)
      .freshStatus({ projectId })
      .fetch({ staleTime: 0 })
      .catch(() => undefined)
      .finally(() => {
        setRecomputing(false);
        void read.refetch();
      });
  };

  if (loading || read.isLoading) {
    return (
      <div className={styles.section} aria-busy="true">
        <Skeleton className={styles.skeleton} />
        <Skeleton className={styles.skeletonWide} />
      </div>
    );
  }
  if (read.isError || !read.data) {
    const status = responseStatus(read.error);
    return (
      <div className={styles.section}>
        <p role="alert" className={styles.error} data-status-error={status ?? 'network'}>
          {status === 503
            ? t('status_unavailable', { error: errorMessage(read.error) })
            : status === 404
              ? t('status_not_found')
              : t('status_failed', { error: errorMessage(read.error) })}
        </p>
        <Button variant="outline" size="sm" onClick={() => void read.refetch()}>
          {t('try_again')}
        </Button>
      </div>
    );
  }
  const status = read.data;
  return (
    <div className={styles.overview} data-project-overview>
      <StatusHead
        status={status}
        projectName={projectName}
        typeName={type?.name ?? null}
        t={t}
        open={open}
        reach={reach}
        ideRefused={availability.refusal(availability.projectTab(EDITOR_TAB)) !== null}
        computed={
          status.computed_at ? (
            <span className={styles.computed} data-status-computed>
              <DerivedViewStrip
                view={{ status: recomputing ? 'computing' : 'ready', computed_at: status.computed_at, inputs: [] }}
                onRefresh={recompute}
                labels={{
                  byCommit: (commits) => commits,
                  computed: (ago) => t('status_computed', { ago }),
                  computing: t('status_computing'),
                  failed: (why) => why,
                  never: '',
                  refresh: t('status_refresh'),
                }}
              />
            </span>
          ) : (
            // A status from a server that says no time: read it again plainly.
            <Button
              variant="ghost"
              size="sm"
              disabled={read.isFetching}
              title={t('refresh_title')}
              aria-label={t('refresh')}
              onClick={() => void read.refetch()}
            >
              {read.isFetching ? '…' : '↻'}
            </Button>
          )
        }
      />
      <div className={styles.columns}>
        <div className={styles.main} data-overview-main>
          <KitContentSlot name="project.overview.lead" />
          <WhatToDoNow status={status} t={t} reach={reach} open={open}>
            {/* What the project's type says to do next, until done or dismissed. */}
            <NextSteps
              projectId={projectId}
              orgId={orgId}
              path={status.path}
              t={t}
              reachRoute={(route) => (availability.route(route) ? route : null)}
              open={open}
            />
          </WhatToDoNow>
          <KitContentSlot name="project.overview.content" />
        </div>
        <aside className={styles.side} aria-label={t('sidebar_label')} data-overview-sidebar>
          <ProjectAbout t={t} type={type} brief={config?.brief} ownerId={config?.owner_id} createdAt={createdAt} />
          <KitContentSlot
            name="project.overview.repositories"
            empty={
              <ProjectRepositories
                t={t}
                sources={config?.sources ?? []}
                onOpenSources={availability.route(SOURCES_ROUTE) ? () => open(SOURCES_ROUTE) : null}
              />
            }
          />
          <KitContentSlot name="project.overview.side" />
        </aside>
      </div>
    </div>
  );
};

OverviewSection.displayName = 'OverviewSection';

/** The header row: the project and its verdict, the primary actions, when the status was computed. */
function StatusHead({
  status,
  projectName,
  typeName,
  t,
  open,
  reach,
  ideRefused,
  computed,
}: {
  status: ProjectStatus;
  projectName: string | null;
  typeName: string | null;
  t: Text;
  open: (route: string | null) => void;
  reach: Reach;
  /** The deployment opens an IDE only in Construct Browser and this is another browser. */
  ideRefused: boolean;
  /** "computed 9 min ago ↻", or the plain refresh button where the server gave no time. */
  computed: React.ReactNode;
}) {
  const next = nextStep(status);
  const ide = reach(EDITOR_TAB);
  const nextRoute = next ? reach(next.tab, next.step, next.kit) : null;
  // Refused here: shown disabled with the reason as its tooltip, rather than
  // a button the backend fails after the click. A disabled button takes no
  // pointer, so its wrapper carries the reason too.
  const openIde = (variant?: 'outline') => (
    <span
      className={styles.ideWrap}
      title={ideRefused ? t('open_ide_browser_required') : undefined}
      data-ide-refused={ideRefused ? 'construct_browser' : undefined}
    >
      <Button
        variant={variant}
        data-open-ide
        disabled={ideRefused}
        title={ideRefused ? t('open_ide_browser_required') : undefined}
        onClick={() => open(ide)}
      >
        {t('open_ide')}
      </Button>
    </span>
  );
  return (
    <div className={styles.head} data-overview-head>
      <div className={styles.verdict}>
        {projectName && <span className={styles.projectName}>{projectName}</span>}
        {typeName && (
          <Badge variant="outline" data-project-type>
            {typeName}
          </Badge>
        )}
        <Badge variant={VERDICT_VARIANT[status.verdict] ?? 'secondary'} dot data-verdict={status.verdict}>
          {status.label}
        </Badge>
        {status.reason && (
          <span className={styles.reason} data-verdict-reason>
            {status.reason}
          </span>
        )}
        {status.more > 0 && <span className={styles.muted}>{t('more_below', { count: status.more })}</span>}
      </div>
      <div className={styles.actions}>
        {next && nextRoute ? (
          <Button title={next.status} data-next-step={next.step} onClick={() => open(nextRoute)}>
            {next.action}
          </Button>
        ) : (
          ide && openIde()
        )}
        {next && nextRoute && ide && openIde('outline')}
        {computed}
      </div>
    </div>
  );
}
