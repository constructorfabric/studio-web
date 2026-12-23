/**
 * Admin › Git spaces (ADR-0087, its own tab since Amendment 1): the
 * platform's installation Git and where it came from, whether requests are
 * approved automatically, and every organization with its Git space — none,
 * pending, provisioning, ready (with its Gitea organization), failed (with
 * the error) or rejected (with the reason) — and what can be done about it:
 * Create (for one with none, or rejected: a platform administrator's ask is
 * approved at once, owner or not), Approve, Retry, Reject (a reason
 * required).
 *
 * A platform administrator's alone: the tab is offered to nobody else, and
 * the gear refuses the reads to anybody else; the section shows the refusal.
 *
 * Below the installation Git's settings is an anchor (`admin.git-spaces.content`)
 * a kit draws its own section into (the runners organizations' CI runs on);
 * once the list is read again after a change, the anchor's `revision` tells it
 * to read again too.
 */

import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { GitBranch } from 'lucide-react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, Checkbox, Input, type DataGridTableColumn } from '@gears-frontx/ui-kit';
import {
  AccountsApiService,
  KitContentSlot,
  TENANT_TYPES,
  type GitSpaceRequestDto,
  type GitSpaceSettingsDto,
  type ScreenText,
} from '@constructor-studio/mfe-shared';
import { GridClearFilters, GridEmpty, ListGrid, createGridCells, useLocalGridLoad } from '@constructor-studio/mfe-shared/grid';
import { AdminApiService } from '../../api/AdminApiService';
import { PLATFORM_ROOT_TENANT_ID } from '../../model/members';
import { ErrorLine, Header, errText, shortId, useAdmin } from './common';
import styles from './Admin.module.css';

type Tone = 'info' | 'secondary' | 'success' | 'danger' | 'outline';

const TONE: Record<GitSpaceRequestDto['status'], Tone> = {
  pending: 'info',
  provisioning: 'secondary',
  ready: 'success',
  failed: 'danger',
  rejected: 'outline',
};

/** One organization and its Git space request, if it has one. */
export interface GitSpaceRow {
  id: string;
  name: string;
  request: GitSpaceRequestDto | null;
}

/** What a row takes: Create, Approve (or Retry), Reject. */
export const actionsOf = (r: GitSpaceRequestDto | null) => ({
  create: r === null || r.status === 'rejected',
  approve: r?.status === 'pending' || r?.status === 'failed',
  reject: r?.status === 'pending' || r?.status === 'failed',
});

/** Every organization, each with its request; a request of an organization not listed keeps its row. */
export function rowsOf(orgs: { id: string; name: string }[], requests: GitSpaceRequestDto[]): GitSpaceRow[] {
  const byOrg = new Map(requests.map((r) => [r.organization_id, r]));
  const rows: GitSpaceRow[] = orgs.map((o) => ({ id: o.id, name: o.name, request: byOrg.get(o.id) ?? null }));
  const listed = new Set(orgs.map((o) => o.id));
  for (const r of requests) {
    if (!listed.has(r.organization_id)) rows.push({ id: r.organization_id, name: r.organization_name, request: r });
  }
  return rows;
}

/** The Gitea organization's page, when the installation's address is known. */
const giteaLink = (base: string | null | undefined, org: string) =>
  base ? `${base.replace(/\/+$/, '')}/${encodeURIComponent(org)}` : null;

interface GitSpaceCells {
  t: ScreenText;
  /** The platform has an installation Git: without one nothing can be created. */
  available: boolean;
  baseUrl: string | null;
  busy: string | null;
  rejecting: string | null;
  reason: string;
  setReason: (v: string) => void;
  setRejecting: (id: string | null) => void;
  create: (id: string) => void;
  approve: (id: string) => void;
  reject: (id: string) => void;
}

const [GitSpaceCellsProvider, useGitSpaceCells] = createGridCells<GitSpaceCells>('GitSpaces');

const NameCell: React.FC<{ item: GitSpaceRow }> = ({ item }) => (
  <div data-git-space-row={item.id}>
    <div className={styles.name}>{item.name}</div>
    <div className={`${styles.sub} ${styles.mono}`} title={item.id}>
      {shortId(item.id)}
    </div>
  </div>
);

const StateCell: React.FC<{ item: GitSpaceRow }> = ({ item }) => {
  const { t, baseUrl } = useGitSpaceCells();
  const r = item.request;
  if (!r) {
    return (
      <Badge variant="outline" data-git-space-status="none">
        {t('git_space_status_none')}
      </Badge>
    );
  }
  const href = r.progress.gitea_org ? giteaLink(baseUrl, r.progress.gitea_org) : null;
  return (
    <div>
      <Badge variant={TONE[r.status]} data-git-space-status={r.status}>
        {t(`git_space_status_${r.status}`)}
      </Badge>
      {r.status === 'ready' && r.progress.gitea_org && (
        <div className={styles.sub} data-git-space-gitea={item.id}>
          {href ? (
            <a href={href} target="_blank" rel="noreferrer">
              {r.progress.gitea_org}
            </a>
          ) : (
            r.progress.gitea_org
          )}
        </div>
      )}
      {r.status === 'failed' && r.last_error && (
        <div className={styles.error} data-git-space-error={item.id}>
          {r.last_error}
        </div>
      )}
      {r.status === 'rejected' && r.reason && (
        <div className={styles.sub}>{t('git_space_reason', { reason: r.reason })}</div>
      )}
      {r.note && <div className={styles.sub}>{r.note}</div>}
    </div>
  );
};

const ActionsCell: React.FC<{ item: GitSpaceRow }> = ({ item }) => {
  const c = useGitSpaceCells();
  const { t } = c;
  const id = item.id;
  const can = actionsOf(item.request);
  if (c.rejecting === id) {
    return (
      <form
        className={styles.inline}
        onSubmit={(e) => {
          e.preventDefault();
          c.reject(id);
        }}
      >
        <Input
          autoFocus
          aria-label={t('git_space_reject_reason')}
          placeholder={t('git_space_reject_reason')}
          value={c.reason}
          onChange={(e) => c.setReason(e.target.value)}
          data-git-space-reason={id}
        />
        <Button
          type="submit"
          variant="destructive"
          size="sm"
          disabled={c.busy !== null || !c.reason.trim()}
          data-git-space-reject-submit={id}
        >
          {t('git_space_reject')}
        </Button>
        <Button type="button" variant="ghost" size="sm" onClick={() => c.setRejecting(null)}>
          {t('cancel')}
        </Button>
      </form>
    );
  }
  return (
    <div className={styles.inline}>
      {can.create && (
        <Button
          size="sm"
          variant="outline"
          disabled={c.busy !== null || !c.available}
          onClick={() => c.create(id)}
          data-git-space-create={id}
        >
          {t('git_space_create')}
        </Button>
      )}
      {can.approve && (
        <Button size="sm" disabled={c.busy !== null} onClick={() => c.approve(id)} data-git-space-approve={id}>
          {item.request?.status === 'failed' ? t('git_space_retry') : t('git_space_approve')}
        </Button>
      )}
      {can.reject && (
        <Button
          size="sm"
          variant="ghost"
          disabled={c.busy !== null}
          onClick={() => {
            c.setRejecting(id);
            c.setReason('');
          }}
          data-git-space-reject={id}
        >
          {t('git_space_reject')}
        </Button>
      )}
    </div>
  );
};

const GitSpacesEmpty: React.FC = () => {
  const { t } = useGitSpaceCells();
  return (
    <GridEmpty
      icon={<GitBranch />}
      title={t('org_none')}
      noMatches={t('org_no_match')}
      noMatchesActions={<GridClearFilters label={t('clear_search')} />}
    />
  );
};

export function GitSpacesSection() {
  const { t } = useAdmin();
  const api = apiRegistry.getService(AdminApiService);
  const accounts = apiRegistry.getService(AccountsApiService);
  const [settings, setSettings] = useState<GitSpaceSettingsDto | null>(null);
  const [rows, setRows] = useState<GitSpaceRow[] | null>(null);
  const [readError, setReadError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [rejecting, setRejecting] = useState<string | null>(null);
  const [reason, setReason] = useState('');
  const [tick, setTick] = useState(0);
  /** The read the list is from: the anchor's revision, so a kit's section below reads again once the list did. */
  const [readTick, setReadTick] = useState(0);
  const refresh = useCallback(() => setTick((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    Promise.all([
      api.gitSpaceSettings.fetch({ staleTime: 0 }),
      api.gitSpaceRequests({}).fetch({ staleTime: 0 }),
      accounts.getOrganizations({ tenantId: PLATFORM_ROOT_TENANT_ID }).fetch({ staleTime: 0 }),
    ]).then(
      ([s, list, orgs]) => {
        if (!live) return;
        setSettings(s);
        setRows(
          rowsOf(
            (orgs?.items ?? []).filter((o) => o.tenant_type === TENANT_TYPES.organization),
            list.items ?? []
          )
        );
        setReadError(null);
        setReadTick(tick);
      },
      (e: unknown) => {
        if (!live) return;
        setRows([]);
        setReadError(errText(e));
      }
    );
    return () => {
      live = false;
    };
  }, [api, accounts, tick]);

  const act = useCallback(
    async (key: string, run: () => Promise<unknown>) => {
      setBusy(key);
      setError(null);
      try {
        await run();
        refresh();
      } catch (e) {
        setError(errText(e));
      } finally {
        setBusy(null);
      }
    },
    [refresh]
  );

  const installation = settings?.installation ?? null;
  const baseUrl = installation?.base_url ?? null;
  const seeded = installation?.source === 'deployment_secret';

  const cells = useMemo<GitSpaceCells>(
    () => ({
      t,
      available: installation !== null,
      baseUrl,
      busy,
      rejecting,
      reason,
      setReason,
      setRejecting,
      create: (id) => void act(id, () => api.createGitSpace.fetch({ organization_id: id })),
      approve: (id) => void act(id, () => api.decideGitSpace.fetch({ organization_id: id, decision: 'approve' })),
      reject: (id) =>
        void act(id, async () => {
          await api.decideGitSpace.fetch({ organization_id: id, decision: 'reject', reason: reason.trim() });
          setRejecting(null);
          setReason('');
        }),
    }),
    [t, installation, baseUrl, busy, rejecting, reason, act, api]
  );

  const shown = useMemo(() => rows ?? [], [rows]);
  const { load, reloadBridge } = useLocalGridLoad(shown, {
    search: (r) => [r.name, r.id, r.request?.progress.gitea_org ?? ''],
    compare: { organization: (a, b) => a.name.localeCompare(b.name) },
  });
  const columns = useMemo<DataGridTableColumn<GitSpaceRow>[]>(
    () => [
      { id: 'organization', label: t('org_col_name'), component: NameCell },
      { id: 'state', label: t('git_space_col_state'), component: StateCell },
      { id: 'actions', label: '', component: ActionsCell },
    ],
    [t]
  );

  return (
    <>
      <Header title={t('git_space_title')} info={<p>{t('git_space_about')}</p>} />
      {error && <ErrorLine>{error}</ErrorLine>}
      <Card data-git-spaces>
        <CardContent className={styles.cardBody}>
          {settings && (
            <div className={styles.inline} data-git-space-installation>
              {installation ? (
                <span>
                  {t('git_space_installation', {
                    label: installation.label ?? installation.connection_id,
                    url: installation.base_url ?? '',
                  })}{' '}
                  {seeded && <Badge variant="secondary">{t('git_space_from_secret')}</Badge>}
                </span>
              ) : (
                <span className={styles.muted}>{t('git_space_no_installation')}</span>
              )}
              <label className={styles.check}>
                <Checkbox
                  checked={settings.auto_approve}
                  disabled={busy !== null}
                  onCheckedChange={(v) =>
                    void act('settings', () => api.setGitSpaceSettings.fetch({ auto_approve: v === true }))
                  }
                  data-git-space-auto
                />
                {t('git_space_auto_approve')}
              </label>
            </div>
          )}
        </CardContent>
      </Card>
      {/* What a kit says of the Git spaces (the runners their CI runs on): drawn by the kit, so the screen names none. */}
      {settings && <KitContentSlot name="admin.git-spaces.content" revision={readTick} />}
      <Card data-git-space-table>
        <CardContent className={styles.cardBody}>
          {rows === null ? (
            <p className={styles.muted}>{t('reading')}</p>
          ) : readError ? (
            <div className={styles.inline} data-git-spaces-refused>
              <ErrorLine>{readError}</ErrorLine>
              <Button size="sm" variant="outline" onClick={refresh}>
                {t('retry')}
              </Button>
            </div>
          ) : (
            <GitSpaceCellsProvider value={cells}>
              <ListGrid<GitSpaceRow>
                name="git-spaces"
                label={t('git_space_title')}
                columns={columns}
                load={load}
                search={t('org_search')}
                empty={GitSpacesEmpty}
                unsortable={['state', 'actions']}
                defaultOrder={{ id: 'organization', direction: 'asc' }}
                minWidth="40rem"
              >
                {reloadBridge}
              </ListGrid>
            </GitSpaceCellsProvider>
          )}
        </CardContent>
      </Card>
    </>
  );
}
