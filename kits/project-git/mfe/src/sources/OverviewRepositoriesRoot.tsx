/**
 * Overview's Repositories, this kit's contribution to the anchor the project
 * frame draws in Overview's sidebar after About
 * (`project.overview.repositories`): the sources the project is made from,
 * each with its branch and when it was last synced, and a link to Sources.
 * The frame draws the same list without the syncs where this kit is off.
 */

import React, { useMemo } from 'react';
import { apiRegistry, useApiQuery, useMfeBridge } from '@gears-frontx/react';
import {
  OverviewSideNote,
  OverviewSideSection,
  agoText,
  openScreen,
  overviewSideClasses as side,
  useOrganization,
  useProjectConfig,
  useScreenAvailability,
  useScreenLanguage,
} from '@constructor-studio/mfe-shared';
import { ArtifactIngestApiService } from '@constructor-studio/project-git-shared/artifacts';
import { repoNodeOf } from '@constructor-studio/project-git-shared/artifacts/sync';
import { repositoryNodesParams } from '@constructor-studio/project-git-shared/artifacts/read';
import { useSourcesText } from '../i18n';
import { SourcesContribution } from './SourcesContribution';
import styles from './OverviewRepositoriesRoot.module.css';

/** The frame's Sources section, a core route. */
const SOURCES_ROUTE = '/projects/sources';

const OverviewRepositories: React.FC<{ projectId: string }> = ({ projectId }) => {
  const t = useSourcesText();
  const bridge = useMfeBridge();
  const language = useScreenLanguage();
  const availability = useScreenAvailability();
  const { org } = useOrganization();
  const orgId = org?.id ?? null;
  const config = useProjectConfig(projectId);
  const sources = config.config?.sources ?? [];
  const nodesParams = useMemo(() => repositoryNodesParams(projectId, orgId), [projectId, orgId]);
  const nodes = useApiQuery(apiRegistry.getService(ArtifactIngestApiService).nodes(nodesParams));
  const read = nodes.data?.nodes ?? [];
  const link = availability.route(SOURCES_ROUTE)
    ? { label: t('repos_open'), onOpen: () => openScreen(bridge, SOURCES_ROUTE) }
    : null;

  return (
    <OverviewSideSection title={t('repos_title')} link={link} data-overview-repositories>
      {sources.length === 0 ? (
        <OverviewSideNote data-repos-empty>{t('repos_none')}</OverviewSideNote>
      ) : (
        <ul className={side.list}>
          {sources.map((source) => {
            const node = repoNodeOf(read, source, null);
            const ago = agoText(node?.value.synced_at, undefined, language);
            return (
              <li key={`${source.connection_id}/${source.full_path}`} className={side.row} data-repo={source.full_path}>
                <span className={side.name} title={source.full_path}>
                  {source.full_path}
                </span>
                {source.branch && <span className={styles.branch}>{source.branch}</span>}
                <span className={side.detail} data-repo-sync={ago ? 'synced' : 'not_synced'}>
                  {nodes.isLoading ? '…' : ago ? t('repos_synced', { ago }) : t('repos_not_synced')}
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </OverviewSideSection>
  );
};

OverviewRepositories.displayName = 'OverviewRepositories';

export const OverviewRepositoriesRoot: React.FC = () => (
  <SourcesContribution>{(projectId) => <OverviewRepositories projectId={projectId} />}</SourcesContribution>
);

OverviewRepositoriesRoot.displayName = 'OverviewRepositoriesRoot';
