/**
 * Project › Sources' list, the Git collaboration kit's (`project-git`): the
 * project's repositories with their pull requests, commits, syncs and clones,
 * the columns other kits publish of them (`useSourceFacts`, such as the
 * Specs kit's specs) and the rows those kits add. The project frame draws the
 * section and its header; this fills the anchor under them
 * (`project.sources.list`).
 */

import React from 'react';
import { Plug } from 'lucide-react';
import { useMfeBridge, type FrontXApp } from '@gears-frontx/react';
import { STUDIO_EXTENSION_PROJECT_SOURCES_CONNECT, openOverlay, useSourceFacts } from '@constructor-studio/mfe-shared';
import {
  Button,
  DataGrid,
  DataGridEmptyStatePlugin,
  DataGridPaginationPlugin,
  DataGridTextSearchPlugin,
  Empty,
  EmptyActions,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  useDataGrid,
  type DataGridTextSearchPluginApi,
} from '@gears-frontx/ui-kit';
import { useSourcesText } from '../../i18n';
import { ReadFailed, SectionSkeleton } from '../../screens/artifacts/SectionStates';
import { activityScale, cloneFailures, neverSynced, syncingNow, type SourcesTableRow } from '../model/sourceRows';
import { useSourcesLoad } from '../hooks/useSourcesLoad';
import { useSourceRowActions } from '../hooks/useSourceRowActions';
import { useThemedRoot } from '@constructor-studio/mfe-shared/grid';
import { sourceColumns } from './sourceColumns';
import { SourcesFooter } from './SourcesFooter';
import styles from './SourcesTable.module.css';
import empty from '../shared/EmptyState.module.css';

const PAGE_LIMITS = [25, 50, 100];

const SourcesEmpty: React.FC = () => {
  const t = useSourcesText();
  const bridge = useMfeBridge();
  const grid = useDataGrid<SourcesTableRow>();
  const filtered = grid.useStore((state) => state.hasActiveFilters);

  if (filtered) {
    return (
      <Empty className={styles.empty}>
        <EmptyHeader>
          <EmptyDescription>{t('no_match')}</EmptyDescription>
        </EmptyHeader>
        <EmptyActions>
          <Button
            variant="link"
            onClick={() => grid.getPlugin<DataGridTextSearchPluginApi>('textSearch')?.setSearch('')}
          >
            {t('clear_search')}
          </Button>
        </EmptyActions>
      </Empty>
    );
  }
  return (
    <Empty className={styles.empty}>
      <EmptyHeader>
        <EmptyMedia variant="icon" className={empty.media}>
          <Plug strokeWidth={1.5} />
        </EmptyMedia>
        <EmptyTitle className={empty.title}>{t('empty_title')}</EmptyTitle>
      </EmptyHeader>
      <EmptyActions>
        <Button size="sm" icon={<Plug />} onClick={() => openOverlay(bridge, STUDIO_EXTENSION_PROJECT_SOURCES_CONNECT)}>
          {t('connect_source')}
        </Button>
      </EmptyActions>
    </Empty>
  );
};

SourcesEmpty.displayName = 'SourcesEmpty';

interface SourcesTableProps {
  projectId: string;
  orgId: string;
  workspaceId: string | null;
  /** This realm's app, whose query cache a written config is read again from. */
  app: FrontXApp;
}

export const SourcesTable: React.FC<SourcesTableProps> = ({ projectId, orgId, workspaceId, app }) => {
  const t = useSourcesText();
  const sources = useSourcesLoad(projectId, orgId);
  const actions = useSourceRowActions(projectId, workspaceId, orgId, app);
  const [container, findThemedRoot] = useThemedRoot();
  const facts = useSourceFacts(projectId);

  const scale = React.useMemo(() => activityScale(sources.rows), [sources.rows]);
  const unsynced = React.useMemo(
    () => ({
      repositories: sources.rows.filter((row) => row.kind === 'repository').length,
      neverSynced: neverSynced(sources.rows),
      syncing: syncingNow(sources.rows),
      cloneFailed: cloneFailures(sources.rows),
    }),
    [sources.rows]
  );
  const columns = React.useMemo(
    () => sourceColumns({ t, windowDays: sources.windowDays, actions, scale, container, facts }),
    [t, sources.windowDays, actions, scale, container, facts]
  );

  if (!sources.ready) return <SectionSkeleton />;

  if (sources.failed) {
    return (
      <ReadFailed message={t('read_failed')} retryLabel={t('retry')} onRetry={sources.retry} />
    );
  }

  return (
    <div ref={findThemedRoot} className={styles.section}>
      <div className={styles.grid}>
        <DataGrid<SourcesTableRow>
          key={projectId}
          name="project-sources"
          persistent="memory"
          load={sources.load}
          columns={columns}
        >
          <DataGridTextSearchPlugin placeholder={t('search')} />
          <DataGridPaginationPlugin defaultLimit={PAGE_LIMITS[0]} limits={PAGE_LIMITS} autoHide />
          <DataGridEmptyStatePlugin component={SourcesEmpty} />
          {sources.rowsBridge}
        </DataGrid>
      </div>
      {/* With no sync here, "all synced" or "N never synced" would be a claim about nothing. */}
      <SourcesFooter footer={sources.footer} synced={sources.syncAbsent ? undefined : unsynced} />
    </div>
  );
};

SourcesTable.displayName = 'SourcesTable';
