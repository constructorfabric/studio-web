import React, { useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { useAppDispatch, useAppSelector, useMfeBridge } from '@gears-frontx/react';
import {
  Alert,
  AlertDescription,
  Button,
  DataGrid,
  DataGridEmptyStatePlugin,
  DataGridFiltersPlugin,
  DataGridOrderPlugin,
  DataGridPaginationPlugin,
  DataGridRowSelectPlugin,
  DataGridTextSearchPlugin,
  filterTagGroup,
  useDataGrid,
  type DataGridFiltersPluginApi,
  type DataGridTextSearchPluginApi,
} from '@gears-frontx/ui-kit';
import { FileText, Plug } from 'lucide-react';
import { useSpecsText } from '../../i18n';
import { requestOpenSpec } from '../../actions/specActions';
import { documentTypeOptions, specsFooter, type SpecRow } from '../../model/specRows';
import { isSpecsFilter, sourceSpecsFilter, SPECS_FILTERS, type SpecsFilterSeed } from '../../model/specsFilter';
import { useSpecsHandoff } from '@constructor-studio/project-specs-shared/documents/specs-handoff';
import {
  GRID_PAGE_LIMITS,
  GridEmpty,
  GridFailed,
  GridFooter,
  tagGroupChoice,
  useThemedRoot,
} from '@constructor-studio/mfe-shared/grid';
import { SPECS_FILTER_KEYS, useSpecsLoad } from '../../shared/useSpecsLoad';
import { specsSelected, specsShown } from '../../slices/specsCheckSlice';
import { proposedTypes } from '../../slices/typeDecisionSlice';
import { proposedTargets } from '../../model/specsConfirm';
import {
  SPECS_FILTER_SLICE_KEY,
  setSpecsDocumentType,
  setSpecsFilter,
  setSpecsSearch,
} from '../../slices/specsFilterSlice';
import {
  STUDIO_EXTENSION_PROJECT_SOURCES_CONNECT,
  openOverlay,
  screenView,
} from '@constructor-studio/mfe-shared';
import { UploadDocumentsButton, UploadPanel } from '@constructor-studio/project-specs-shared/documents/upload';
import { SpecsCellsContext, specsColumns, type SpecsCells } from './specsColumns';
import styles from './SpecsTable.module.css';

/** Only a row Check can send gets a checkbox (#879). */
const checkable = (row: SpecRow): boolean => row.checkable;

/**
 * The search and both filters start from what Sources' "Open specs" left in the
 * shared query cache, so it can open the list on one repository (#686) from any
 * realm, or else from #683's slice; every change is written back to the slice,
 * so they survive a switch of section. The kit's plugins take no initial value: seeding them is
 * more loads. Those wait for the first good read and answer from memory: a load
 * the search starts that fails escapes the kit as an unhandled rejection. Until
 * the seed is in, the plugins' changes are not written back, so a Retry starts
 * from the slice again. The hand-off leaves the cache once taken, so it is
 * written to the slice at once: a Retry after a failed first read starts from it.
 */
const FiltersFromSlice: React.FC<{ projectId: string; read: boolean }> = ({ projectId, read }) => {
  const grid = useDataGrid();
  const search = grid.getPlugin<DataGridTextSearchPluginApi>('textSearch');
  const filters = grid.getPlugin<DataGridFiltersPluginApi>('filters');
  if (!search || !filters) {
    throw new Error('FiltersFromSlice must come after DataGridTextSearchPlugin and DataGridFiltersPlugin');
  }
  const dispatch = useAppDispatch();
  const saved = useAppSelector((state) => state[SPECS_FILTER_SLICE_KEY]);
  // Sources' "Open specs" left its source in the shared query cache: it wins over what this realm kept.
  const handoff = useSpecsHandoff(projectId);
  const [{ seed, handedOff }] = useState((): { seed: SpecsFilterSeed; handedOff: boolean } => {
    if (screenView(window.location.search) === 'failing-specs') {
      return { seed: { search: '', filter: 'failing', documentType: null }, handedOff: false };
    }
    return handoff
      ? { seed: sourceSpecsFilter(handoff.source), handedOff: true }
      : { seed: saved, handedOff: false };
  });
  const seeding = useRef(seed.search !== '' || seed.filter !== 'all' || seed.documentType !== null);
  useEffect(() => {
    if (!handedOff) return;
    dispatch(setSpecsSearch(seed.search));
    dispatch(setSpecsFilter(seed.filter));
    dispatch(setSpecsDocumentType(seed.documentType));
  }, [dispatch, handedOff, seed]);
  const query = search.useQuery();
  const filter = tagGroupChoice(filters.useState(SPECS_FILTER_KEYS.filter));
  const documentType = tagGroupChoice(filters.useState(SPECS_FILTER_KEYS.documentType));
  useEffect(() => {
    if (!read || !seeding.current) return;
    seeding.current = false;
    if (seed.filter !== 'all') filters.setState(SPECS_FILTER_KEYS.filter, { value: [seed.filter] });
    if (seed.documentType !== null) {
      filters.setState(SPECS_FILTER_KEYS.documentType, { value: [seed.documentType] });
    }
    if (seed.search) search.setSearch(seed.search);
  }, [read, search, filters, seed]);
  useEffect(() => {
    if (!seeding.current) dispatch(setSpecsSearch(query));
  }, [dispatch, query]);
  useEffect(() => {
    if (seeding.current) return;
    // *All specs* is no filter: kept as the choice, it marks the chip and reads as a filtered empty list.
    if (filter === 'all') filters.removeState(SPECS_FILTER_KEYS.filter);
    dispatch(setSpecsFilter(isSpecsFilter(filter) ? filter : 'all'));
  }, [dispatch, filters, filter]);
  useEffect(() => {
    if (!seeding.current) dispatch(setSpecsDocumentType(documentType));
  }, [dispatch, documentType]);
  return null;
};

const SpecsEmpty: React.FC = () => {
  const t = useSpecsText();
  const bridge = useMfeBridge();
  const cells = useContext(SpecsCellsContext);
  return (
    <GridEmpty
      noMatches={t('no_matches')}
      icon={<FileText />}
      title={t('empty_title')}
      note={t('empty_note')}
      actions={
        <>
          {cells && <UploadDocumentsButton projectId={cells.projectId} section="specs" />}
          {/* The project frame's Connect source, through the shell: this realm does not draw it. */}
          <Button
            size="sm"
            icon={<Plug />}
            onClick={() => openOverlay(bridge, STUDIO_EXTENSION_PROJECT_SOURCES_CONNECT)}
          >
            {t('empty_connect')}
          </Button>
        </>
      }
    />
  );
};

interface SpecsTableProps {
  projectId: string;
  projectName: string;
  workspaceId: string;
  /** Starts the table over: a new grid and a new read. */
  onRetry: () => void;
}

/** The Specs list (#692) on the kit's DataGrid, over #689's `load`. */
export const SpecsTable: React.FC<SpecsTableProps> = ({
  projectId,
  projectName,
  workspaceId,
  onRetry,
}) => {
  const t = useSpecsText();
  const bridge = useMfeBridge();
  const dispatch = useAppDispatch();
  const [container, findThemedRoot] = useThemedRoot();
  const { load, snapshot, reloadBridge } = useSpecsLoad(projectId, workspaceId);
  const columns = useMemo(() => specsColumns(t), [t]);
  const rows = snapshot?.rows;
  const filterEntities = useMemo(
    () => [
      filterTagGroup({
        id: SPECS_FILTER_KEYS.filter,
        label: t('filter_specs'),
        mode: 'radio',
        options: SPECS_FILTERS.map((value) => ({ value, label: t(`filter_${value}`) })),
      }),
      filterTagGroup({
        id: SPECS_FILTER_KEYS.documentType,
        label: t('filter_document_type'),
        mode: 'radio',
        options: documentTypeOptions(rows ?? []).map((type) => ({ value: type.key, label: type.name })),
      }),
    ],
    [t, rows]
  );

  // Check (#691) takes the rows the filters and the search show; it stays hidden until the first load writes them.
  // A failed read shows none, so Check cannot send rows the table no longer shows.
  useEffect(() => {
    if (snapshot) dispatch(specsShown(snapshot.shown));
  }, [dispatch, snapshot]);

  // Bulk *Confirm* counts every proposed type of the project, whatever the filters show.
  useEffect(() => {
    if (rows) dispatch(proposedTypes(proposedTargets(rows)));
  }, [dispatch, rows]);
  useEffect(
    () => () => {
      dispatch(proposedTypes(null));
    },
    [dispatch]
  );

  // Check takes the ticked rows when there are any (#879). Every load clears them, and the kit says
  // so only while the grid is mounted: ticks left behind by a switch of section would be checked unseen.
  const select = useCallback(
    (rows: SpecRow[]) => dispatch(specsSelected(rows.map((row) => row.id))),
    [dispatch]
  );
  useEffect(
    () => () => {
      dispatch(specsSelected([]));
    },
    [dispatch]
  );

  const types = snapshot?.types;
  const cells = useMemo<SpecsCells>(
    () => ({
      projectId,
      workspaceId,
      types: types ?? [],
      container,
      open: (row) => requestOpenSpec(bridge, projectId, row),
    }),
    [projectId, workspaceId, types, container, bridge]
  );

  // The kit's own error view is English and has no retry, and a failed reload has none at all.
  if (snapshot?.failed) {
    return <GridFailed message={t('read_failed')} retry={t('retry')} onRetry={onRetry} />;
  }

  const footer =
    snapshot && specsFooter(snapshot.rows, snapshot.sources.reviews_known, snapshot.filter);
  return (
    <div ref={findThemedRoot} className={styles.section}>
      <UploadPanel projectId={projectId} projectName={projectName} section="specs" />
      {snapshot && !snapshot.sources.files_known && (
        <Alert className={styles.notice}>
          <AlertDescription>{t('files_unknown')}</AlertDescription>
        </Alert>
      )}
      <SpecsCellsContext.Provider value={cells}>
        <DataGrid
          name="specs"
          persistent="memory"
          columns={columns}
          load={load}
          portalContainer={container ?? undefined}
        >
          <DataGridTextSearchPlugin placeholder={t('search')} />
          <DataGridFiltersPlugin entities={filterEntities} isAllFiltersOptionVisible={false} />
          <FiltersFromSlice projectId={projectId} read={snapshot !== null && !snapshot.failed} />
          <DataGridRowSelectPlugin<SpecRow> visible={checkable} onSelectionChange={select} />
          <DataGridOrderPlugin />
          <DataGridPaginationPlugin defaultLimit={GRID_PAGE_LIMITS[0]} limits={[...GRID_PAGE_LIMITS]} />
          <DataGridEmptyStatePlugin component={SpecsEmpty} />
          {reloadBridge}
        </DataGrid>
      </SpecsCellsContext.Provider>
      {snapshot && footer && footer.total > 0 && (
        <GridFooter
          parts={[
            t.count('footer_of', footer.total, { shown: snapshot.shown.length }),
            footer.history > 0 && t.count('footer_history', footer.history),
            footer.findings !== null && t.count('footer_findings', footer.findings),
            projectName,
          ]}
        />
      )}
    </div>
  );
};

SpecsTable.displayName = 'SpecsTable';
