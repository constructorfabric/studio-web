/**
 * Admin › Organizations' list on the kit's DataGrid, the way Specs draws its
 * list (#1076): every organization the caller sees, with what tells two of the
 * same name apart (id, workspaces, owners, members), and which are vendors
 * (ADR-0073 Amendment 4); a search by name, id and
 * workspace; sorted by name. The organization shown below is marked: the
 * path bar's, until a row's name is clicked, which shows that one below
 * instead. A row's Open switches the shell to the organization (the shell's
 * place-open action), so a platform administrator reaches one they are not a
 * member of.
 */

import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { Building2 } from 'lucide-react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, type DataGridTableColumn } from '@gears-frontx/ui-kit';
import { openPlace, type ScreenText, type Tenant } from '@constructor-studio/mfe-shared';
import {
  GridClearFilters,
  GridEmpty,
  ListGrid,
  createGridCells,
  useLocalGridLoad,
} from '@constructor-studio/mfe-shared/grid';
import { AdminApiService } from '../../api/AdminApiService';
import type { OrgMember } from '../../api/types';
import { duplicateNames, memberName } from '../../model/members';
import { shortId, useAdmin } from './common';
import styles from './Admin.module.css';

type Room = OrgMember[] | 'denied';

/** What a cell needs beyond its row. */
interface OrganizationCells {
  t: ScreenText;
  members: Record<string, Room>;
  workspaces: Record<string, Tenant[]>;
  vendors: Record<string, boolean>;
  duplicates: Set<string>;
  selectedId: string | null;
  /** Show this organization below the list. */
  onSelect: (id: string) => void;
  /** Switch the shell to this organization. */
  onOpen: (id: string) => void;
}

const [OrganizationCellsProvider, useOrganizationCells] = createGridCells<OrganizationCells>('Organizations');

const NameCell: React.FC<{ item: Tenant }> = ({ item }) => {
  const { t, duplicates, vendors, selectedId, onSelect } = useOrganizationCells();
  return (
    <div className={selectedId === item.id ? styles.selected : undefined} data-org-row={item.id}>
      <div className={styles.name}>
        <button
          type="button"
          className={styles.rowName}
          title={t('org_show')}
          aria-pressed={selectedId === item.id}
          onClick={() => onSelect(item.id)}
          data-org-select={item.id}
        >
          {item.name}
        </button>{' '}
        {vendors[item.id] && (
          <Badge variant="info" data-org-vendor-badge={item.id}>
            {t('org_vendor_badge')}
          </Badge>
        )}{' '}
        {duplicates.has(item.name.trim().toLowerCase()) && (
          <Badge variant="warning" title={t('org_same_name_hint')}>
            {t('org_same_name')}
          </Badge>
        )}
      </div>
      <div className={`${styles.sub} ${styles.mono}`} title={item.id}>
        {shortId(item.id)}
      </div>
    </div>
  );
};

const WorkspacesCell: React.FC<{ item: Tenant }> = ({ item }) => {
  const ws = useOrganizationCells().workspaces[item.id] ?? [];
  return <span className={styles.sub}>{ws.length ? ws.map((w) => w.name).join(', ') : '—'}</span>;
};

const OwnersCell: React.FC<{ item: Tenant }> = ({ item }) => {
  const { t, members } = useOrganizationCells();
  const room = members[item.id];
  if (room === undefined) return <span className={styles.sub}>…</span>;
  if (room === 'denied') return <span className={styles.sub}>{t('org_not_yours')}</span>;
  const owners = room.filter((m) => m.role === 'owner' && m.status === 'active');
  return owners.length ? (
    <span className={styles.sub}>{owners.map(memberName).join(', ')}</span>
  ) : (
    <Badge variant="warning">{t('no_owner')}</Badge>
  );
};

const MembersCell: React.FC<{ item: Tenant }> = ({ item }) => {
  const room = useOrganizationCells().members[item.id];
  return (
    <div className={`${styles.sub} ${styles.num}`}>
      {room && room !== 'denied' ? room.length : room === 'denied' ? '—' : '…'}
    </div>
  );
};

const OpenCell: React.FC<{ item: Tenant }> = ({ item }) => {
  const { t, onOpen } = useOrganizationCells();
  return (
    <Button size="sm" variant="outline" onClick={() => onOpen(item.id)} title={t('org_open_hint')} data-org-open={item.id}>
      {t('org_open')}
    </Button>
  );
};

const OrganizationsEmpty: React.FC = () => {
  const { t } = useOrganizationCells();
  return (
    <GridEmpty
      icon={<Building2 />}
      title={t('org_none')}
      noMatches={t('org_no_match')}
      noMatchesActions={<GridClearFilters label={t('clear_search')} />}
    />
  );
};

export function OrganizationsGrid({
  orgs,
  workspaces,
  vendors,
  selectedId,
  onSelect,
}: {
  orgs: Tenant[];
  workspaces: Record<string, Tenant[]>;
  /** Whether each organization is a vendor. */
  vendors: Record<string, boolean>;
  selectedId: string | null;
  onSelect: (id: string) => void;
}) {
  const { t, bridge } = useAdmin();
  // The shell opens the organization's entry screen with it in scope.
  const onOpen = useCallback((id: string) => openPlace(bridge, { organizationId: id }), [bridge]);
  const [members, setMembers] = useState<Record<string, Room>>({});

  useEffect(() => {
    let live = true;
    const api = apiRegistry.getService(AdminApiService);
    void Promise.all(
      orgs.map(async (org) => {
        try {
          return [org.id, await api.orgMembers(org.id)] as const;
        } catch {
          // Not an owner of this one: its room is not ours to see.
          return [org.id, 'denied' as const] as const;
        }
      })
    ).then((pairs) => live && setMembers(Object.fromEntries(pairs)));
    return () => {
      live = false;
    };
  }, [orgs]);

  // Same-named organizations are the reason this list exists; flag them.
  const duplicates = useMemo(() => duplicateNames(orgs), [orgs]);
  const { load, reloadBridge } = useLocalGridLoad(orgs, {
    search: (o) => [o.name, o.id, ...(workspaces[o.id] ?? []).map((w) => w.name)],
    compare: { organization: (a, b) => a.name.localeCompare(b.name) },
  });

  const columns = useMemo<DataGridTableColumn<Tenant>[]>(
    () => [
      { id: 'organization', label: t('org_col_name'), component: NameCell },
      { id: 'workspaces', label: t('org_col_workspaces'), component: WorkspacesCell },
      { id: 'owners', label: t('org_col_owners'), component: OwnersCell },
      { id: 'members', label: t('org_col_members'), component: MembersCell, width: 104 },
      { id: 'open', label: '', component: OpenCell, width: 96 },
    ],
    [t]
  );
  const cells = useMemo<OrganizationCells>(
    () => ({ t, members, workspaces, vendors, duplicates, selectedId, onSelect, onOpen }),
    [t, members, workspaces, vendors, duplicates, selectedId, onSelect, onOpen]
  );

  return (
    <Card data-org-table>
      <CardContent className={styles.cardBody}>
        <h3 className={styles.subtitle}>{t('org_all')}</h3>
        <OrganizationCellsProvider value={cells}>
          <ListGrid<Tenant>
            name="organizations"
            label={t('org_all')}
            columns={columns}
            load={load}
            search={t('org_search')}
            empty={OrganizationsEmpty}
            unsortable={['workspaces', 'owners', 'members', 'open']}
            defaultOrder={{ id: 'organization', direction: 'asc' }}
            minWidth="40rem"
          >
            {reloadBridge}
          </ListGrid>
        </OrganizationCellsProvider>
      </CardContent>
    </Card>
  );
}
