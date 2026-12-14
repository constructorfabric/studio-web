/**
 * Project › Shared with, the Vendor product kit's tab (Glasshouse): the
 * companies this vendor's product is shared with. Per company repository,
 * the newest snapshot into it and the one the company has; "Share with a
 * company" opens the same Publish picture as Organization › Vendor
 * snapshots, its source one of the project's repositories (Sources), and
 * the run records the project (`project_id`).
 *
 * The snapshots are the organization's (`GET /studio-vendor-code/v1/snapshots
 * ?tenant=<org>`, every page), kept to this product's (`model/sharedWith.ts`).
 * Nothing is published here that the gear does not publish: the dialog sends
 * `POST /studio-vendor-code/v1/snapshots`.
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
  selfQuery,
  useHostChrome,
  useOrganization,
  useScreenLanguage,
  type ProjectSource,
} from '@constructor-studio/mfe-shared';
import { VendorCodeApiService } from '../../api/VendorCodeApiService';
import type { VendorSnapshot } from '../../api/types';
import { readAll } from '../../model/list';
import {
  defaultRefOf,
  productRepositories,
  sharedCompanies,
  type ProductScope,
  type SharedCompany,
} from '../../model/sharedWith';
import { shortCommit, statusVariant } from '../../model/snapshots';
import { useVendorSnapshotsTranslations } from '../../i18n';
import { PublishSnapshotDialog } from '../vendor-snapshots/PublishSnapshotDialog';
import { useOrganizations } from '../vendor-snapshots/VendorSnapshotsScreen';
import { errText, type Text } from '../vendor-snapshots/text';
import styles from '../vendor-snapshots/VendorSnapshotsScreen.module.css';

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
        <ProductSharing key={`${org.id}/${projectId}`} org={org} projectId={projectId} t={t} container={containerRef} />
      )}
    </div>
  );
};

SharedWithScreen.displayName = 'SharedWithScreen';

/** What the tab reads: the project's repositories and default ref, and the organization's snapshots. */
interface Read {
  repositories: ProjectSource[];
  defaultRef: string | null;
  snapshots: VendorSnapshot[];
}

function ProductSharing({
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
  /** The dialog, open: a new share, or one again into a company already shared with. */
  const [sharing, setSharing] = useState<{ again?: SharedCompany } | null>(null);
  const reload = useCallback(() => setReads((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const [config, snapshots, defaultRef] = await Promise.all([
          api.projectConfig({ projectId }).fetch({ staleTime: 0 }),
          readAll((offset, limit) => api.snapshots({ tenantId: org.id, offset, limit }).fetch({ staleTime: 0 })),
          // The type's default ref is a nicety: a model that cannot be read leaves each repository's branch.
          api
            .projectObject(org.id)
            .fetch(selfQuery('project', projectId))
            .then((r) => defaultRefOf(r?.items?.[0]))
            .catch(() => null),
        ]);
        if (!live) return;
        setError(null);
        setRead({ repositories: productRepositories(config?.value), defaultRef, snapshots });
      } catch (e) {
        if (live) setError(errText(e));
      }
    })();
    return () => {
      live = false;
    };
  }, [api, org.id, projectId, reads]);

  const companies = useMemo(
    () => (read ? sharedCompanies(read.snapshots, projectId, read.repositories) : []),
    [read, projectId]
  );
  const orgName = (id: string, company?: string | null) =>
    orgs?.find((o) => o.id === id)?.name ?? company ?? id.slice(0, 8);
  const product: ProductScope | null = read
    ? {
        projectId,
        repositories: read.repositories,
        defaultRef: read.defaultRef,
        again: sharing?.again
          ? {
              targetOrgId: sharing.again.targetTenant,
              targetConnectionId: sharing.again.targetConnectionId,
              targetRepository: sharing.again.targetRepository,
              sourceConnectionId: sharing.again.latest.source_connection_id,
              sourceRepository: sharing.again.latest.source_repository,
            }
          : undefined,
      }
    : null;

  return (
    <>
      <header className={styles.header}>
        <h1 className={styles.title}>{t('shared_title')}</h1>
        <Button
          className={styles.headerAction}
          onClick={() => setSharing({})}
          disabled={!read || read.repositories.length === 0}
          data-share-with-company
        >
          {t('share_with_company')}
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
          {companies.length === 0 ? (
            <p className={styles.muted} data-shared-empty>
              {t('shared_empty')}
            </p>
          ) : (
            <Table data-shared-companies>
              <TableHeader>
                <TableRow>
                  <TableHead>{t('col_company')}</TableHead>
                  <TableHead>{t('col_company_repository')}</TableHead>
                  <TableHead>{t('col_latest')}</TableHead>
                  <TableHead>{t('col_delivered')}</TableHead>
                  <TableHead />
                </TableRow>
              </TableHeader>
              <TableBody>
                {companies.map((c) => (
                  <TableRow key={c.key} data-shared-company={c.targetTenant}>
                    <TableCell>{orgName(c.targetTenant, c.company)}</TableCell>
                    <TableCell>
                      <code className={styles.code}>{c.targetRepository}</code>
                    </TableCell>
                    <TableCell>
                      <span className={styles.cellStack}>
                        <code className={styles.code}>
                          {c.latest.source_repository}@{c.latest.git_ref}
                        </code>
                        <span>
                          <Badge variant={statusVariant(c.latest.status)}>{t(`status_${c.latest.status}`)}</Badge>{' '}
                          <span className={styles.muted}>
                            {t('ago', { ago: agoText(c.latest.created_at, undefined, language) ?? c.latest.created_at })}
                          </span>
                        </span>
                        {c.latest.status === 'failed' && c.latest.error && (
                          <span className={styles.rowError}>{c.latest.error}</span>
                        )}
                      </span>
                    </TableCell>
                    <TableCell>
                      {c.delivered?.commit ? (
                        <code className={styles.code} title={c.delivered.commit}>
                          {shortCommit(c.delivered.commit)}
                          {c.delivered.branch ? ` (${c.delivered.branch})` : ''}
                        </code>
                      ) : (
                        <span className={styles.muted}>{t('no_commit')}</span>
                      )}
                    </TableCell>
                    <TableCell>
                      <Button
                        variant="outline"
                        size="sm"
                        onClick={() => setSharing({ again: c })}
                        disabled={read.repositories.length === 0}
                        data-share-again={c.key}
                      >
                        {t('share_again')}
                      </Button>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </>
      )}
      {product && (
        <PublishSnapshotDialog
          // Keyed by what it opens with: sharing again elsewhere starts from that company.
          key={sharing?.again?.key ?? 'new'}
          open={sharing !== null}
          org={org}
          orgs={orgs}
          t={t}
          container={container}
          product={product}
          onClose={() => setSharing(null)}
          onChanged={reload}
        />
      )}
    </>
  );
}
