import React from 'react';
import { Plug } from 'lucide-react';
import { useAppSelector, useMfeBridge } from '@gears-frontx/react';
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
import { useSourcesText } from '../../../../i18n';
import { openSourcesConnect } from '../../../../actions/sourcesConnectActions';
import { ReadFailed, SectionSkeleton } from '../../../../components/SectionStates';
import { activityScale, cloneFailures, neverSynced, syncingNow, type SourcesTableRow } from '../../../../model/sourceRows';
import { SOURCE_SHARE_SLICE_KEY } from '../../../../slices/sourceShareSlice';
import { useSourcesLoad } from '../../../../shared/useSourcesLoad';
import { useSourceRowActions } from '../../../../shared/useSourceRowActions';
import { useThemedRoot } from '@constructor-studio/mfe-shared/grid';
import { NAV_SLICE_KEY } from '../../../../slices/navSlice';
import { UploadDocumentsButton, UploadPanel } from '@constructor-studio/project-specs-shared/documents/upload';
import { sourceColumns } from './sourceColumns';
import { SourcesFooter } from './SourcesFooter';
import styles from './SourcesSection.module.css';
import empty from '../../../../components/EmptyState.module.css';

const PAGE_LIMITS = [25, 50, 100];

const SourcesEmpty: React.FC = () => {
  const t = useSourcesText();
  const bridge = useMfeBridge();
  const grid = useDataGrid<SourcesTableRow>();
  const filtered = grid.useStore((state) => state.hasActiveFilters);
  const projectId = useAppSelector((state) => state[NAV_SLICE_KEY].projectId);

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
        {projectId && <UploadDocumentsButton projectId={projectId} section="sources" />}
        <Button size="sm" icon={<Plug />} onClick={() => openSourcesConnect(bridge)}>
          {t('connect_source')}
        </Button>
      </EmptyActions>
    </Empty>
  );
};

SourcesEmpty.displayName = 'SourcesEmpty';

interface SourcesTableProps {
  projectId: string;
  projectName: string;
  orgId: string;
  workspaceId: string | null;
}

export const SourcesTable: React.FC<SourcesTableProps> = ({
  projectId,
  projectName,
  orgId,
  workspaceId,
}) => {
  const t = useSourcesText();
  const sources = useSourcesLoad(projectId, workspaceId, t('uploads_name'), orgId);
  const actions = useSourceRowActions(projectId, workspaceId, orgId);
  const [container, findThemedRoot] = useThemedRoot();

  const shareSaves = useAppSelector((state) => state[SOURCE_SHARE_SLICE_KEY].saves);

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
    () => sourceColumns({ t, windowDays: sources.windowDays, actions, scale, container, shareSaves }),
    [t, sources.windowDays, actions, scale, container, shareSaves]
  );

  if (!sources.ready) return <SectionSkeleton />;

  if (sources.failed) {
    return (
      <ReadFailed message={t('read_failed')} retryLabel={t('retry')} onRetry={sources.retry} />
    );
  }

  return (
    <div ref={findThemedRoot} className={styles.section}>
      <UploadPanel projectId={projectId} projectName={projectName} section="sources" className={styles.upload} />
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
