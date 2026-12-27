/**
 * The workspace's projects on the kit's DataGrid, the way Specs draws its list
 * (#1076): the mockup's Projects Portfolio columns (Project, Phase, Status,
 * Issues, 7-day movement, Owner, Updated), search by name, a filter by phase,
 * header sort (most recently updated first), pages, the list's empty state,
 * the portal theme. A click on a row (or Enter on it) asks the shell to open
 * the project.
 *
 * The phase, the open findings and the pull requests are columns of the
 * rollup the list already reads (`/rollups?workspace_id=`) that kits fill
 * (`studio_kit_ports::rollups::RowContributor`, ADR-0079): the list draws
 * each only while some row carries it, so a switched-off kit's column is not
 * there, and names no kit. The phase is read-only here, moved on the
 * project's Overview, where its lifecycle's moves are offered.
 *
 * An archived project (the rollup's `archived`) is not listed until the
 * archive filter asks for it, and is marked when it is.
 */

import React, { useCallback, useMemo, useRef, useState } from 'react';
import { FileSpreadsheet, Folder, MoreHorizontal } from 'lucide-react';
import {
  Badge,
  Button,
  DataGridRowClickPlugin,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  filterTagGroup,
  type DataGridFilterEntity,
  type DataGridTableColumn,
} from '@gears-frontx/ui-kit';
import { apiRegistry, useFormatters, useMfeBridge } from '@gears-frontx/react';
import { TenantRemovalApiService, type Tenant } from '@constructor-studio/mfe-shared';
import { DeleteTenantDialog } from '@constructor-studio/mfe-shared/page';
import {
  GridClearFilters,
  GridEmpty,
  GridFooter,
  ListGrid,
  createGridCells,
  listChoices,
  useLocalGridLoad,
} from '@constructor-studio/mfe-shared/grid';
import { requestOpenProject } from '../../../actions/projectsActions';
import { useWorkspaceProjects } from '../../../shared/workspaceProjects';
import { useProjectConfig } from '@constructor-studio/mfe-shared';
import { useProjectListText } from '../../../i18n';
import { OwnerInline } from './OwnerInline';
import { ProjectIcon } from '../../../components/ProjectIcon';
import { projectIcon, type ProjectIconChoice } from '../../../model/projectIcon';
import { ProjectStatusInline } from './StatusInline';
import type { ProjectRollup } from '../../../api/ProjectStatusApiService';
import { PROJECT_PHASES, phaseLabel, phaseRank, phaseVariant } from '../../../shared/projectPhase';
import styles from '../ProjectListScreen.module.css';

/** A project of the list: its tenant, and the phase, description, icon and archive its rollup row says (`null` for none). */
export type ProjectRow = Tenant & {
  phase: string | null;
  description?: string | null;
  icon?: ProjectIconChoice | null;
  archived?: boolean;
};

/**
 * The ids of the rollup's columns a kit fills (`ROW_COLUMNS`): the phase's
 * is also its filter's key in the grid's filters.
 */
export const PHASE_COLUMN = 'row_phase';
export const FINDINGS_COLUMN = 'row_findings';
export const PULLS_COLUMN = 'row_pulls';

/** The phase filter's key in the grid's filters, and its choice for a project with no phase. */
export const PHASE_FILTER_KEY = PHASE_COLUMN;
export const NO_PHASE = 'none';

/** The archive filter's key, and its one choice: show the archived projects too. */
export const ARCHIVE_FILTER_KEY = 'archive';
export const SHOW_ARCHIVED = 'archived';

/**
 * Whether a project passes the filters: an archived one only when the
 * archive filter asks for it, then any chosen phase, or every project with
 * none chosen.
 */
export function keepsProject(row: ProjectRow, filters: Record<string, unknown>): boolean {
  if (row.archived) {
    const archive = listChoices(filters[ARCHIVE_FILTER_KEY] as { value?: unknown } | undefined);
    if (!archive.includes(SHOW_ARCHIVED)) return false;
  }
  const chosen = listChoices(filters[PHASE_FILTER_KEY] as { value?: unknown } | undefined);
  return chosen.length === 0 || chosen.includes(row.phase ?? NO_PHASE);
}

/** How the grid searches, filters and sorts the projects in memory. */
export const PROJECT_GRID_OPTIONS = {
  search: (row: ProjectRow) => (row.description ? `${row.name} ${row.description}` : row.name),
  filter: keepsProject,
  compare: {
    project: (a: ProjectRow, b: ProjectRow) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }),
    // The lifecycle's order, a project with no phase last.
    [PHASE_COLUMN]: (a: ProjectRow, b: ProjectRow) => phaseRank(a.phase) - phaseRank(b.phase),
    updated: (a: ProjectRow, b: ProjectRow) => a.updated_at.localeCompare(b.updated_at),
  },
};

/** What a cell needs beyond its row. */
interface ProjectCells {
  t: ReturnType<typeof useProjectListText>;
  formatRelative: (value: string) => string;
  /** Each project's portfolio rollup (`/rollups?workspace_id=`), by id: its Issues and 7-day movement. */
  rollups: Record<string, ProjectRollup>;
  /** Which "nothing here yet" the list says: no organization, no workspace, or no project. */
  emptyNote: string;
  /** "Delete project…" from a row's menu: the confirmation opens. */
  onDelete: (row: ProjectRow) => void;
  /** Where the row menu portals: inside this screen's themed root. */
  container: React.RefObject<HTMLDivElement | null>;
}

const [ProjectCellsProvider, useProjectCells] = createGridCells<ProjectCells>('Projects');

/**
 * Every row is a project: the list is rooted at a workspace, and the tenant
 * type registry puts nothing else under one, so there are no container rows.
 */
const ProjectCell: React.FC<{ item: ProjectRow }> = ({ item }) => (
  <span className={styles.nameCell} data-project-row={item.id} data-project-archived={item.archived ? true : undefined}>
    {item.icon ? (
      <ProjectIcon icon={item.icon} size="small" />
    ) : (
      <span className={styles.rowGlyph} aria-hidden>
        <FileSpreadsheet size={16} strokeWidth={1.3} />
      </span>
    )}
    <span className={styles.nameText}>
      <span className={styles.name}>
        {item.name} {item.archived && <ArchivedBadge />}
      </span>
      {item.description && (
        <span className={styles.description} title={item.description} data-project-description>
          {item.description}
        </span>
      )}
    </span>
  </span>
);

const ArchivedBadge: React.FC = () => {
  const { t } = useProjectCells();
  return (
    <Badge variant="secondary" data-project-archived-badge>
      {t('archived_badge')}
    </Badge>
  );
};

/** The project's phase as a badge in the lifecycle's colour; a dash where it has none. */
const PhaseCell: React.FC<{ item: ProjectRow }> = ({ item }) => {
  const { t } = useProjectCells();
  return item.phase ? (
    <Badge variant={phaseVariant(item.phase)} className={styles.phase} data-project-phase={item.phase}>
      {phaseLabel(item.phase, t)}
    </Badge>
  ) : (
    <span className={styles.noPhase} data-project-phase="none" title={t('phase_none')}>
      —
    </span>
  );
};

/** One metadata read per project, deduped by React Query between the Status and Owner cells. */
const StatusCell: React.FC<{ item: ProjectRow }> = ({ item }) => {
  const state = useProjectConfig(item.id);
  return <ProjectStatusInline tenant={item} state={state} />;
};

const OwnerCell: React.FC<{ item: ProjectRow }> = ({ item }) => {
  const state = useProjectConfig(item.id);
  return <OwnerInline state={state} />;
};

/** The open detector findings the rollup counts; null is "not asked", not zero. */
const IssuesCell: React.FC<{ item: ProjectRow }> = ({ item }) => {
  const { t, rollups } = useProjectCells();
  const rollup = rollups[item.id];
  return rollup?.open_findings == null ? (
    <span>{t('data_unavailable')}</span>
  ) : (
    <span data-project-issues>{t.count('issues_open', rollup.open_findings)}</span>
  );
};

/** The pull requests merged and open over the rollup's window; a count it could not read stays a dash. */
const MovementCell: React.FC<{ item: ProjectRow }> = ({ item }) => {
  const { t, rollups } = useProjectCells();
  const rollup = rollups[item.id];
  return rollup?.pulls_merged == null && rollup?.pulls_open == null ? (
    <span>{t('data_unavailable')}</span>
  ) : (
    <span data-project-movement>
      {t('movement_pulls', { merged: rollup.pulls_merged ?? '—', open: rollup.pulls_open ?? '—' })}
    </span>
  );
};

const UpdatedCell: React.FC<{ item: ProjectRow }> = ({ item }) => {
  const { formatRelative } = useProjectCells();
  return <span className={styles.updated}>{formatRelative(item.updated_at)}</span>;
};

/**
 * A row's menu: "Delete project…", as Project › Settings' danger zone does it.
 * Who may is the gear's to say (an administrator of the organization), as
 * there: its refusal is shown in the dialog. A click here never opens the row.
 */
const ActionsCell: React.FC<{ item: ProjectRow }> = ({ item }) => {
  const { t, onDelete, container } = useProjectCells();
  return (
    <span
      className={styles.actionsCell}
      onClick={(event) => event.stopPropagation()}
      onKeyDown={(event) => event.stopPropagation()}
    >
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button
              variant="ghost"
              size="sm"
              aria-label={t('row_actions', { name: item.name })}
              icon={<MoreHorizontal size={16} strokeWidth={1.5} />}
              data-project-menu={item.id}
            />
          }
        />
        <DropdownMenuContent align="end" container={container.current ?? undefined}>
          <DropdownMenuItem variant="destructive" onClick={() => onDelete(item)} data-project-delete={item.id}>
            {t('row_delete')}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </span>
  );
};

const ProjectsEmpty: React.FC = () => {
  const { t, emptyNote } = useProjectCells();
  return (
    <GridEmpty
      icon={<Folder />}
      title={t('empty_title')}
      note={emptyNote}
      noMatches={t('empty_no_match')}
      noMatchesActions={<GridClearFilters label={t('clear_search')} />}
    />
  );
};

export interface ProjectsGridProps {
  /** Each project's portfolio rollup (`/rollups?workspace_id=`), by id: its counts and its phase; empty while unread or refused. */
  rollups?: Record<string, ProjectRollup>;
}

const NO_ROLLUPS: Record<string, ProjectRollup> = {};

/**
 * The rollup's columns a kit fills, by column id, each with whether a row
 * carries it: a column no running kit fills is null on every row.
 */
const ROW_COLUMNS: Record<string, (rollup: ProjectRollup) => boolean> = {
  [PHASE_COLUMN]: (rollup) => rollup.phase != null,
  [FINDINGS_COLUMN]: (rollup) => rollup.open_findings != null,
  [PULLS_COLUMN]: (rollup) => rollup.pulls_merged != null || rollup.pulls_open != null,
};

/**
 * Which of the rollup's kit columns the list draws: every one while the rollup
 * is unread (nothing in it yet, or refused), as before it is read; once read,
 * those some row carries.
 */
export function shownRowColumns(rollups: Record<string, ProjectRollup>): Set<string> {
  const rows = Object.values(rollups);
  return new Set(
    Object.entries(ROW_COLUMNS)
      .filter(([, carried]) => rows.length === 0 || rows.some(carried))
      .map(([id]) => id)
  );
}

/** The workspace in scope's projects, read from `WorkspaceProjectsProvider`. */
export const ProjectsGrid: React.FC<ProjectsGridProps> = ({ rollups = NO_ROLLUPS }) => {
  const t = useProjectListText();
  const { formatRelative } = useFormatters();
  const bridge = useMfeBridge();
  const { org, workspace, projects, retry } = useWorkspaceProjects();
  const removal = apiRegistry.getService(TenantRemovalApiService);
  const container = useRef<HTMLDivElement>(null);
  const [deleting, setDeleting] = useState<ProjectRow | null>(null);
  // The phase rides on the row, so the filter and the sort read it; the rollup arriving reloads the grid.
  const rows = useMemo<ProjectRow[]>(
    () =>
      projects.map((project) => {
        const rollup = rollups[project.id];
        return {
          ...project,
          phase: rollup?.phase ?? null,
          description: rollup?.brief ?? null,
          icon: projectIcon(rollup?.icon_glyph, rollup?.icon_color),
          archived: rollup?.archived === true,
        };
      }),
    [projects, rollups]
  );
  const { load, shown, reloadBridge } = useLocalGridLoad(rows, PROJECT_GRID_OPTIONS);

  const open = useCallback(
    (project: ProjectRow) => {
      if (!workspace) return;
      const siblings = projects.map((sibling) => ({ id: sibling.id, name: sibling.name }));
      requestOpenProject({ id: project.id, name: project.name }, siblings, bridge, workspace.id);
    },
    [bridge, projects, workspace]
  );

  const kitColumns = [...shownRowColumns(rollups)].sort().join(',');
  const columns = useMemo<DataGridTableColumn<ProjectRow>[]>(() => {
    const shown = new Set(kitColumns.split(','));
    const all: DataGridTableColumn<ProjectRow>[] = [
      { id: 'project', label: t('col_project'), component: ProjectCell },
      { id: PHASE_COLUMN, label: t('col_phase'), component: PhaseCell, width: '11%', cellOverflow: 'nowrap' },
      { id: 'status', label: t('col_status'), component: StatusCell, width: '15%' },
      { id: FINDINGS_COLUMN, label: t('col_issues'), component: IssuesCell, width: '11%' },
      { id: PULLS_COLUMN, label: t('col_movement'), component: MovementCell, width: '15%' },
      { id: 'owner', label: t('col_owner'), component: OwnerCell, width: '15%', cellOverflow: 'nowrap' },
      { id: 'updated', label: t('col_updated'), component: UpdatedCell, width: '12%', cellOverflow: 'nowrap' },
      { id: 'actions', label: t('col_actions'), component: ActionsCell, width: '3rem' },
    ];
    return all.filter((column) => !(column.id in ROW_COLUMNS) || shown.has(column.id));
  }, [t, kitColumns]);

  // The phases the projects are in, in the lifecycle's order (one it does not list after), then "no
  // phase": the filter offers only those, and is not there while no project has a phase.
  const known = PROJECT_PHASES.filter((phase) => rows.some((row) => row.phase === phase));
  const other = [...new Set(rows.map((row) => row.phase))]
    .filter((phase): phase is string => !!phase && !(PROJECT_PHASES as readonly string[]).includes(phase))
    .sort();
  const choicesKey = [...known, ...other, ...(rows.some((row) => !row.phase) ? [NO_PHASE] : [])].join(',');
  // The archive filter is there while some project is archived: hidden until it is asked for.
  const anyArchived = rows.some((row) => row.archived);
  const filters = useMemo<DataGridFilterEntity[] | undefined>(() => {
    const choices = choicesKey ? choicesKey.split(',') : [];
    const entities: DataGridFilterEntity[] = [];
    if (choices.some((choice) => choice !== NO_PHASE)) {
      entities.push(
        filterTagGroup({
          id: PHASE_FILTER_KEY,
          label: t('col_phase'),
          options: choices.map((value) => ({
            value,
            label: value === NO_PHASE ? t('phase_none') : phaseLabel(value, t),
          })),
        })
      );
    }
    if (anyArchived) {
      entities.push(
        filterTagGroup({
          id: ARCHIVE_FILTER_KEY,
          label: t('filter_archive'),
          options: [{ value: SHOW_ARCHIVED, label: t('filter_show_archived') }],
        })
      );
    }
    return entities.length > 0 ? entities : undefined;
  }, [t, choicesKey, anyArchived]);

  const emptyNote = !org ? t('empty_no_org') : !workspace ? t('empty_no_workspace') : t('empty_hint');
  const cells = useMemo<ProjectCells>(
    () => ({ t, formatRelative, rollups, emptyNote, onDelete: setDeleting, container }),
    [t, formatRelative, rollups, emptyNote]
  );

  return (
    <ProjectCellsProvider value={cells}>
      <div ref={container} />
      <ListGrid<ProjectRow>
        name="projects"
        label={t('title')}
        columns={columns}
        load={load}
        search={t('search_placeholder')}
        filters={filters}
        empty={ProjectsEmpty}
        unsortable={['status', FINDINGS_COLUMN, PULLS_COLUMN, 'owner', 'actions']}
        defaultOrder={{ id: 'updated', direction: 'desc' }}
        minWidth="62rem"
      >
        <DataGridRowClickPlugin<ProjectRow> click={open} />
        {reloadBridge}
      </ListGrid>
      {shown && shown.length > 0 && workspace && <GridFooter parts={[`${t('in_workspace')} ${workspace.name}`]} />}
      <DeleteTenantDialog
        open={deleting !== null}
        title={t('delete_project_title', { name: deleting?.name ?? '' })}
        body={
          <ul>
            <li>{t('delete_project_sessions')}</li>
            <li>{t('delete_project_data')}</li>
            <li>{t('delete_project_repositories')}</li>
            <li>{t('delete_project_namespaces')}</li>
            <li>{t('delete_project_who')}</li>
          </ul>
        }
        name={deleting?.name ?? ''}
        typePrompt={t('delete_type_name', { name: deleting?.name ?? '' })}
        confirmLabel={t('delete_project')}
        busyLabel={t('deleting')}
        labels={{ cancel: t('cancel'), close: t('close') }}
        container={container}
        onConfirm={async () => {
          if (!deleting) return;
          await removal.deleteProject(deleting.id).fetch(undefined);
          retry?.();
        }}
        onClose={() => setDeleting(null)}
      />
    </ProjectCellsProvider>
  );
};

ProjectsGrid.displayName = 'ProjectsGrid';
