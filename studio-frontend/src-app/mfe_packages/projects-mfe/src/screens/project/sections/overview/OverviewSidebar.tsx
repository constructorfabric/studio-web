/**
 * Project › Overview's own sidebar sections, before the kits' (the
 * `project.overview.side` slot): About — the project's type, its brief, its
 * owner, when it was made — and Repositories, the sources it is made from
 * with their branch and when each was last synced. Both are the project's
 * core data (its config and the Sources tab, which no kit owns).
 */

import { useMemo } from 'react';
import { apiRegistry, useApiQuery } from '@gears-frontx/react';
import {
  OverviewSideNote,
  OverviewSideSection,
  agoText,
  overviewSideClasses as side,
  useOrganization,
  type ProjectSource,
  useScreenLanguage,
} from '@constructor-studio/mfe-shared';
import { ArtifactIngestApiService } from '@constructor-studio/mfe-shared/artifacts';
import type { ProjectTypeKit } from '../../../../api/ProjectStatusApiService';
import { displayName } from '../../../../model/project';
import { repoNodeOf } from '@constructor-studio/mfe-shared/artifacts/sync';
import { useDayTime } from '../../../../shared/dayTime';
import { repositoryNodesParams } from '@constructor-studio/mfe-shared/artifacts/read';
import { useUserById } from '../../../../shared/users';
import type { useOverviewSectionTranslations } from '../../../../i18n';
import styles from './OverviewSection.module.css';

type Text = ReturnType<typeof useOverviewSectionTranslations>['t'];

export const SOURCES_ROUTE = '/projects/sources';

export function ProjectAbout({
  t,
  type,
  brief,
  ownerId,
  createdAt,
}: {
  t: Text;
  type: ProjectTypeKit | null;
  brief?: string | null;
  ownerId?: string | null;
  createdAt?: string | null;
}) {
  const dayTime = useDayTime();
  const text = brief?.trim();
  return (
    <OverviewSideSection title={t('about_title')} first data-overview-about>
      {text ? <p className={styles.brief}>{text}</p> : <OverviewSideNote>{t('about_no_brief')}</OverviewSideNote>}
      <dl className={styles.facts}>
        {type && (
          <>
            <dt>{t('about_type')}</dt>
            <dd data-about-type>{type.name}</dd>
          </>
        )}
        {ownerId && (
          <>
            <dt>{t('about_owner')}</dt>
            <dd data-about-owner>
              <OwnerName userId={ownerId} />
            </dd>
          </>
        )}
        {createdAt && (
          <>
            <dt>{t('about_created')}</dt>
            <dd data-about-created>{dayTime(createdAt)}</dd>
          </>
        )}
      </dl>
    </OverviewSideSection>
  );
}

function OwnerName({ userId }: { userId: string }) {
  const { org } = useOrganization();
  return org ? <OwnerLookup orgId={org.id} userId={userId} /> : <>{userId.slice(0, 8)}</>;
}

/** Mounted once both ids are known: the lookup cannot be conditional. */
function OwnerLookup({ orgId, userId }: { orgId: string; userId: string }) {
  const { user } = useUserById(orgId, userId);
  return <>{user ? displayName(user) : userId.slice(0, 8)}</>;
}

export function ProjectRepositories({
  t,
  projectId,
  orgId,
  sources,
  onOpenSources,
}: {
  t: Text;
  projectId: string;
  orgId: string | null;
  sources: readonly ProjectSource[];
  /** Null where this portal has no Sources tab for the project. */
  onOpenSources: (() => void) | null;
}) {
  const language = useScreenLanguage();
  const nodesParams = useMemo(() => repositoryNodesParams(projectId, orgId), [projectId, orgId]);
  const nodes = useApiQuery(apiRegistry.getService(ArtifactIngestApiService).nodes(nodesParams));
  const read = nodes.data?.nodes ?? [];
  return (
    <OverviewSideSection
      title={t('repos_title')}
      link={onOpenSources && { label: t('repos_open'), onOpen: onOpenSources }}
      data-overview-repositories
    >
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
}
