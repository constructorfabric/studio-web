/**
 * Settings › Repositories: the repositories the project is made of, each
 * with its last sync, and the Sources tab's own ways to add one (Connect
 * source) and to sync or disconnect one (its row menu). Read the way the
 * Sources tab reads them (`useSourcesLoad`), so both say the same; an agent
 * reads and sets the same list with `project_sources` and
 * `project_sources_set`, and detaches one with `project_source_detach`.
 */

import React from 'react';
import { Plug } from 'lucide-react';
import { useMfeBridge } from '@gears-frontx/react';
import { Button, Card, CardContent } from '@gears-frontx/ui-kit';
import { openScreen, useEverLoaded, useOrganization, useWorkspace } from '@constructor-studio/mfe-shared';
import { useThemedRoot } from '@constructor-studio/mfe-shared/grid';
import { useSettingsSectionTranslations, useSourcesSectionTranslations, useSourcesText } from '../../../../i18n';
import { openSourcesConnect } from '../../../../actions/sourcesConnectActions';
import { ReadFailed, SectionSkeleton } from '../../../../components/SectionStates';
import type { SourceRow } from '../../../../model/sourceRows';
import { useSourcesLoad } from '../../../../shared/useSourcesLoad';
import { useSourceRowActions } from '../../../../shared/useSourceRowActions';
import { SOURCES_ROUTE } from '../overview/OverviewSidebar';
import { LastSyncCell } from '../sources/sourceColumns';
import { SourceRowMenu } from '../sources/SourceRowMenu';
import styles from './SettingsSection.module.css';

const RepositoryList: React.FC<{ projectId: string; orgId: string; workspaceId: string | null; readOnly: boolean }> = ({
  projectId,
  orgId,
  workspaceId,
  readOnly,
}) => {
  const { t } = useSettingsSectionTranslations();
  const sourcesText = useSourcesText();
  const sources = useSourcesLoad(projectId, workspaceId, sourcesText('uploads_name'), orgId);
  const actions = useSourceRowActions(projectId, workspaceId, orgId);
  const [container, findThemedRoot] = useThemedRoot();

  if (!sources.ready) return <SectionSkeleton />;
  if (sources.failed) {
    return <ReadFailed message={sourcesText('read_failed')} retryLabel={sourcesText('retry')} onRetry={sources.retry} />;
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
            {!readOnly && <SourceRowMenu row={row} actions={actions} container={container} />}
          </span>
        </li>
      ))}
    </ul>
  );
};

RepositoryList.displayName = 'RepositoryList';

export const RepositoriesSettings: React.FC<{ projectId: string; readOnly?: boolean }> = ({ projectId, readOnly = false }) => {
  const { t } = useSettingsSectionTranslations();
  const { isLoaded } = useSourcesSectionTranslations();
  const everLoaded = useEverLoaded(isLoaded);
  const sourcesText = useSourcesText();
  const bridge = useMfeBridge();
  const { org, loading: orgLoading } = useOrganization();
  const { workspace, loading: workspaceLoading } = useWorkspace();

  return (
    <Card data-settings-repositories-card>
      <CardContent className={styles.card}>
        <div className={styles.dangerRow}>
          <h3 className={styles.title}>{t('repositories_title')}</h3>
          <div className={styles.actions}>
            <Button size="sm" variant="ghost" onClick={() => openScreen(bridge, SOURCES_ROUTE)} data-settings-open-sources>
              {t('repositories_open_sources')}
            </Button>
            {!readOnly && everLoaded && (
              <Button size="sm" icon={<Plug />} onClick={() => openSourcesConnect(bridge)}>
                {sourcesText('connect_source')}
              </Button>
            )}
          </div>
        </div>
        {!everLoaded || orgLoading || workspaceLoading ? (
          <SectionSkeleton />
        ) : !org ? (
          <p className={styles.note}>{sourcesText('no_org')}</p>
        ) : (
          <RepositoryList projectId={projectId} orgId={org.id} workspaceId={workspace?.id ?? null} readOnly={readOnly} />
        )}
      </CardContent>
    </Card>
  );
};

RepositoriesSettings.displayName = 'RepositoriesSettings';
