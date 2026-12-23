/**
 * Settings › Repositories' list, this kit's contribution to the anchor the
 * project frame draws in the card (`project.settings.repositories`): each
 * repository with its last sync, and the Sources list's row menu to sync it,
 * change its branch or detach it. Read the way the list reads them
 * (`useSourcesLoad`), so both say the same. The frame draws a plain list of
 * the config's sources where this kit is off, and in an archived project,
 * which is read only.
 */

import React from 'react';
import { useOrganization, useWorkspace } from '@constructor-studio/mfe-shared';
import { useThemedRoot } from '@constructor-studio/mfe-shared/grid';
import { useSourcesText } from '../i18n';
import { ReadFailed, SectionSkeleton } from '../screens/artifacts/SectionStates';
import type { SourceRow } from './model/sourceRows';
import { useSourceRowActions } from './hooks/useSourceRowActions';
import { useSourcesLoad } from './hooks/useSourcesLoad';
import { useSyncRefusals } from './hooks/useSyncRefusals';
import { LastSyncCell } from './screens/sourceColumns';
import { SourceRowMenu } from './screens/SourceRowMenu';
import { SourcesContribution } from './SourcesContribution';
import { mfeApp } from './sourcesInit';
import styles from './RepositoriesRoot.module.css';

const RepositoryList: React.FC<{ projectId: string; orgId: string; workspaceId: string | null }> = ({
  projectId,
  orgId,
  workspaceId,
}) => {
  const t = useSourcesText();
  const sources = useSourcesLoad(projectId, orgId);
  const actions = useSourceRowActions(projectId, workspaceId, orgId, mfeApp);
  const [container, findThemedRoot] = useThemedRoot();
  useSyncRefusals(projectId);

  if (!sources.ready) return <SectionSkeleton />;
  if (sources.failed) {
    return <ReadFailed message={t('read_failed')} retryLabel={t('retry')} onRetry={sources.retry} />;
  }
  const repositories = sources.rows.filter((row): row is SourceRow => row.kind === 'repository');
  if (repositories.length === 0) return <p className={styles.note}>{t('repositories_none')}</p>;
  return (
    <ul ref={findThemedRoot} className={styles.list} data-settings-repositories>
      {repositories.map((row) => (
        <li key={row.id} className={styles.row} data-settings-repository={row.fullPath}>
          <span className={styles.rowMain}>
            <span className={styles.rowName}>{row.fullPath}</span>
            {row.branch && <span className={styles.note}>{t('repositories_branch', { branch: row.branch })}</span>}
          </span>
          <span className={styles.rowEnd}>
            <LastSyncCell row={row} actions={actions} container={container} />
            <SourceRowMenu row={row} actions={actions} container={container} />
          </span>
        </li>
      ))}
    </ul>
  );
};

RepositoryList.displayName = 'RepositoryList';

const Repositories: React.FC<{ projectId: string }> = ({ projectId }) => {
  const t = useSourcesText();
  const { org, loading: orgLoading } = useOrganization();
  const { workspace, loading: workspaceLoading } = useWorkspace();
  if (orgLoading || workspaceLoading) return <SectionSkeleton />;
  if (!org) return <p className={styles.note}>{t('no_org')}</p>;
  return <RepositoryList projectId={projectId} orgId={org.id} workspaceId={workspace?.id ?? null} />;
};

Repositories.displayName = 'Repositories';

export const RepositoriesRoot: React.FC = () => (
  <SourcesContribution fallback={<SectionSkeleton />}>
    {(projectId) => <Repositories projectId={projectId} />}
  </SourcesContribution>
);

RepositoriesRoot.displayName = 'RepositoriesRoot';
