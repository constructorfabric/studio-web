/**
 * Project › Shared with, the Vendor code kit's tab of every project of a
 * vendor organization (Glasshouse, ADR-0073 Amendment 4: the shell shows it
 * only where the organization is a vendor): the companies this project is
 * shared with, as a whole (ADR-0086 Amendment 1).
 *
 * One entry per company: the share's state (waiting for the company, or
 * accepted), the company's "Work on vendor code" project once made, and the
 * newest version with a row per repository (the product's repository → the
 * company's, copying, copied with its commit, or failed with why). "Share
 * project" and "Share again" open the same dialog (`ShareProjectDialog`):
 * every repository of the project into the company's Git space, as one
 * version.
 *
 * Read from the gear only (`GET /studio-vendor-code/v1/shares?project_id=`),
 * and again while a version is being published.
 */

import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { apiRegistry, useSharedProperty } from '@gears-frontx/react';
import {
  Badge,
  Button,
  Skeleton,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@gears-frontx/ui-kit';
import {
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  agoText,
  useHostChrome,
  useOrganization,
  useScreenLanguage,
  type ProjectSource,
} from '@constructor-studio/mfe-shared';
import { VendorCodeApiService } from '../../api/VendorCodeApiService';
import type { ProjectShare } from '../../api/types';
import {
  anyPublishing,
  companyShares,
  partStateVariant,
  productRepositories,
  shareRepositories,
  shareStateVariant,
} from '../../model/sharedWith';
import { shortCommit } from '../../model/snapshots';
import { useVendorSnapshotsTranslations } from '../../i18n';
import { useOrganizations } from '../vendor-snapshots/VendorSnapshotsScreen';
import { errText, type Text } from '../vendor-snapshots/text';
import styles from '../vendor-snapshots/VendorSnapshotsScreen.module.css';
import { ShareProjectDialog } from './ShareProjectDialog';

/** How often the list is read while a version is being published. */
export const SHARES_POLL_MS = 3000;

export const SharedWithScreen: React.FC = () => {
  const { org, loading: orgLoading } = useOrganization();
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const projectId = typeof project === 'string' && project ? project : null;
  const { containerRef, dataTheme } = useHostChrome();
  const { t, loading } = useVendorSnapshotsTranslations();
  return (
    <div ref={containerRef} className={styles.screen} data-theme={dataTheme} data-shared-with>
      {loading || orgLoading ? (
        <Skeleton className={styles.skeleton} />
      ) : !org || !projectId ? (
        <p className={styles.muted}>{t('shared_no_project')}</p>
      ) : (
        // Keyed by the project: another project is another read, from nothing.
        <ProjectSharing key={`${org.id}/${projectId}`} org={org} projectId={projectId} t={t} container={containerRef} />
      )}
    </div>
  );
};

SharedWithScreen.displayName = 'SharedWithScreen';

interface Read {
  repositories: ProjectSource[];
  shares: ProjectShare[];
}

function ProjectSharing({
  org,
  projectId,
  t,
  container,
}: {
  org: { id: string; name: string };
  projectId: string;
  t: Text;
  container: React.RefObject<HTMLDivElement | null>;
}) {
  const api = apiRegistry.getService(VendorCodeApiService);
  const { orgs } = useOrganizations(api);
  const language = useScreenLanguage();
  const [read, setRead] = useState<Read | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reads, setReads] = useState(0);
  /** The dialog, open: a new share, or the project again with a company it is shared with. */
  const [sharing, setSharing] = useState<{ companyId?: string } | null>(null);
  const reload = useCallback(() => setReads((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const [config, shares] = await Promise.all([
          api.projectConfig({ projectId }).fetch({ staleTime: 0 }),
          api.shares({ projectId }).fetch({ staleTime: 0 }),
        ]);
        if (!live) return;
        setError(null);
        setRead({ repositories: productRepositories(config?.value), shares: shares?.items ?? [] });
      } catch (e) {
        if (live) setError(errText(e));
      }
    })();
    return () => {
      live = false;
    };
  }, [api, projectId, reads]);

  // Read again while a version is being copied.
  const publishing = read ? anyPublishing(read.shares) : false;
  useEffect(() => {
    if (!publishing) return;
    const timer = setTimeout(reload, SHARES_POLL_MS);
    return () => clearTimeout(timer);
  }, [publishing, reads, reload]);

  const entries = useMemo(() => (read ? companyShares(read.shares) : []), [read]);
  const orgName = (s: ProjectShare) =>
    orgs?.find((o) => o.id === s.company_organization_id)?.name ??
    s.company_name ??
    s.company_organization_id.slice(0, 8);
  const ago = (at: string) => t('ago', { ago: agoText(at, undefined, language) ?? at });
  const noRepositories = !read || read.repositories.length === 0;

  return (
    <>
      <header className={styles.header}>
        <h1 className={styles.title}>{t('shared_title')}</h1>
        <Button
          className={styles.headerAction}
          onClick={() => setSharing({})}
          disabled={noRepositories}
          data-share-project
        >
          {t('share_project')}
        </Button>
      </header>
      <p className={styles.about}>{t('shared_about', { org: org.name })}</p>
      {error && (
        <p role="alert" className={styles.error}>
          {error}
        </p>
      )}
      {!read ? (
        !error && <Skeleton className={styles.skeleton} />
      ) : (
        <>
          {read.repositories.length === 0 ? (
            <p className={styles.muted} data-product-no-repositories>
              {t('shared_no_repositories')}
            </p>
          ) : (
            <p className={styles.muted} data-product-repositories>
              {t('shared_repositories')}{' '}
              {read.repositories.map((r, i) => (
                <React.Fragment key={`${r.connection_id}/${r.full_path}`}>
                  {i > 0 && ', '}
                  <code className={styles.code}>{r.full_path}</code>
                </React.Fragment>
              ))}
            </p>
          )}
          {entries.length === 0 ? (
            <p className={styles.muted} data-shared-empty>
              {t('shared_empty')}
            </p>
          ) : (
            entries.map((s) => {
              const v = s.newest_version;
              const live = s.state === 'invited' || s.state === 'accepted';
              return (
                <section key={s.id} className={styles.shareEntry} data-share={s.id} data-shared-company={s.company_organization_id}>
                  <div className={styles.shareHead}>
                    <h2 className={styles.strong}>{orgName(s)}</h2>
                    <Badge variant={shareStateVariant(s.state)} data-share-state={s.state}>
                      {t(`share_state_${s.state}`)}
                    </Badge>
                    {v ? (
                      <span className={styles.muted} data-share-version={v.number}>
                        {t('version_label', { number: v.number })}{' '}
                        <Badge variant={partStateVariant(v.state)}>{t(`version_state_${v.state}`)}</Badge>{' '}
                        {ago(v.finished_at ?? v.created_at)}
                      </span>
                    ) : (
                      <span className={styles.muted}>{t('no_version')}</span>
                    )}
                    {live && (
                      <Button
                        className={styles.headerAction}
                        variant="outline"
                        size="sm"
                        onClick={() => setSharing({ companyId: s.company_organization_id })}
                        disabled={noRepositories || v?.state === 'publishing'}
                        data-share-again={s.company_organization_id}
                      >
                        {t('share_again')}
                      </Button>
                    )}
                  </div>
                  <p className={styles.muted} data-company-project={s.linked_project_id ?? ''}>
                    {s.linked_project_id
                      ? t('company_project_made', { version: s.linked_version ?? '' })
                      : s.state === 'accepted'
                        ? t('company_project_after_version')
                        : s.state === 'invited'
                          ? t('company_project_after_accept')
                          : t('company_project_none')}
                  </p>
                  {v?.state === 'failed' && v.error && <p className={styles.rowError}>{v.error}</p>}
                  <Table data-share-repositories>
                    <TableHeader>
                      <TableRow>
                        <TableHead>{t('col_vendor_repository')}</TableHead>
                        <TableHead>{t('col_company_repository')}</TableHead>
                        <TableHead>{t('col_state')}</TableHead>
                        <TableHead>{t('col_commit')}</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {shareRepositories(s).map((r) => (
                        <TableRow key={r.source} data-share-repository={r.source}>
                          <TableCell>
                            <code className={styles.code}>{r.source}</code>
                          </TableCell>
                          <TableCell>
                            {r.target ? <code className={styles.code}>{r.target}</code> : <span className={styles.muted}>—</span>}
                          </TableCell>
                          <TableCell>
                            <span className={styles.cellStack}>
                              <Badge variant={partStateVariant(r.state)}>{t(`part_state_${r.state}`)}</Badge>
                              {r.state === 'failed' && r.error && <span className={styles.rowError}>{r.error}</span>}
                            </span>
                          </TableCell>
                          <TableCell>
                            {r.commit ? (
                              <code className={styles.code} title={r.commit}>
                                {shortCommit(r.commit)}
                                {r.branch ? ` (${r.branch})` : ''}
                              </code>
                            ) : (
                              <span className={styles.muted}>{t('no_commit')}</span>
                            )}
                          </TableCell>
                        </TableRow>
                      ))}
                    </TableBody>
                  </Table>
                </section>
              );
            })
          )}
        </>
      )}
      <ShareProjectDialog
        // Mounted per opening and company: another company starts from its own plan.
        key={sharing ? `open/${sharing.companyId ?? ''}` : 'closed'}
        open={sharing !== null}
        org={org}
        orgs={orgs}
        projectId={projectId}
        companyId={sharing?.companyId}
        t={t}
        container={container}
        onClose={() => setSharing(null)}
        onShared={reload}
      />
    </>
  );
}
