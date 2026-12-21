/**
 * The Delivery kit's section of Project › Overview's sidebar (the
 * `project.overview.side` slot), as a repository's home page lists its
 * deployments: each environment the project may deploy to, the state of its
 * latest deploy there, the version it carried and when, and a link to
 * Releases. One read (`GET /project-path?include=targets,deployments`), read
 * again when a run ends. A project with nowhere to deploy says so; a failed
 * read draws nothing (Releases says what is wrong).
 */

import React from 'react';
import { apiRegistry, useApiQuery, useMfeBridge, useSharedProperty } from '@gears-frontx/react';
import { Badge } from '@gears-frontx/ui-kit';
import {
  agoText,
  anchorKitThemeOnShadowHost,
  isRunEndingFor,
  openScreen,
  OverviewSideNote,
  OverviewSideSection,
  overviewSideClasses as side,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  StudioMfeLifecycle,
  useStudioEventRefresh,
  useScreenLanguage,
} from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { ReleasesApiService } from './api/ReleasesApiService';
import { useReleasesTranslations } from './i18n';
import { mfeApp } from './init';
import { stateTone } from './model/environments';
import { environmentDeploys } from './model/overview-deploys';

const RELEASES_ROUTE = '/releases';
const DEPLOYS_FRESH_MS = 60_000;

const TONE_BADGE = { ok: 'success', warn: 'warning', bad: 'danger', idle: 'secondary' } as const;

export function OverviewDeployments({ projectId }: { projectId: string }) {
  const bridge = useMfeBridge();
  const { t, loading } = useReleasesTranslations();
  const language = useScreenLanguage();
  const read = useApiQuery(
    apiRegistry.getService(ReleasesApiService).projectPath({ projectId, include: 'targets,deployments' }),
    { staleTime: DEPLOYS_FRESH_MS }
  );
  useStudioEventRefresh(isRunEndingFor(projectId), () => void read.refetch());
  if (loading || !read.data) return null;
  const rows = environmentDeploys(read.data);
  return (
    <OverviewSideSection
      title={t('overview_deploys_title')}
      link={{ label: t('overview_deploys_open'), onOpen: () => openScreen(bridge, RELEASES_ROUTE) }}
      data-overview-deployments
    >
      {rows.length === 0 ? (
        <OverviewSideNote data-deploys-empty>{t('overview_deploys_none')}</OverviewSideNote>
      ) : (
        <ul className={side.list}>
          {rows.map((row) => {
            const ago = agoText(row.at, undefined, language);
            const state = row.uninstalled && row.state === 'succeeded' ? 'uninstalled' : row.state;
            return (
              <li key={row.environmentId} className={side.row} data-environment={row.name}>
                <span className={side.name} title={row.name}>
                  {row.name}
                </span>
                {state ? (
                  <Badge
                    variant={state === 'uninstalled' ? 'secondary' : TONE_BADGE[stateTone(state)]}
                    data-deploy-state={state}
                  >
                    {t(`overview_deploy_state_${state}`)}
                  </Badge>
                ) : (
                  <span className={side.detail} data-deploy-state="never">
                    {t('overview_deploys_never')}
                  </span>
                )}
                {state && (row.version || ago) && (
                  <span className={side.detail} title={row.at ?? undefined}>
                    {[row.version, ago && t('overview_deploys_ago', { ago })].filter(Boolean).join(' · ')}
                  </span>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </OverviewSideSection>
  );
}

function ProjectOverviewDeployments() {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  if (typeof project !== 'string' || !project) return null;
  return <OverviewDeployments key={project} projectId={project} />;
}

class OverviewDeploymentsLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, anchorKitThemeOnShadowHost(kitTheme));
  }

  protected renderContent(): React.ReactNode {
    return <ProjectOverviewDeployments />;
  }
}

export default new OverviewDeploymentsLifecycle();
