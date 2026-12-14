/**
 * Organization › Vendor snapshots (Glasshouse): the snapshots of the vendor's
 * code this organization published into companies' repositories, newest
 * first on the portal's grid, and "Publish a snapshot" — what
 * `scripts/glasshouse/publish-snapshot` does, from the portal
 * (docs/glasshouse/learn-demo.md, "Vendor snapshot").
 *
 * The vendor's organization holds the source connection; the company's
 * organization holds the installation Git's. The caller picks both, each in
 * its own tenant, and the run is filed under this organization, so the list
 * below is what it published.
 */

import React, { useCallback, useEffect, useRef, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Button, Skeleton } from '@gears-frontx/ui-kit';
import { useHostChrome, useOrganization, type Tenant } from '@constructor-studio/mfe-shared';
import { VendorCodeApiService } from '../../api/VendorCodeApiService';
import { PLATFORM_ROOT_TENANT_ID, organizationChoices } from '../../model/snapshots';
import { useVendorSnapshotsTranslations } from '../../i18n';
import { PublishSnapshotDialog } from './PublishSnapshotDialog';
import { SnapshotsGrid } from './SnapshotsGrid';
import type { Text } from './text';
import styles from './VendorSnapshotsScreen.module.css';

export const VendorSnapshotsScreen: React.FC = () => {
  const { org, loading: orgLoading } = useOrganization();
  const { containerRef, dataTheme } = useHostChrome();
  const { t, loading } = useVendorSnapshotsTranslations();
  return (
    <div ref={containerRef} className={styles.screen} data-theme={dataTheme} data-vendor-snapshots>
      {loading || orgLoading ? (
        <Skeleton className={styles.skeleton} />
      ) : !org ? (
        <p className={styles.muted}>{t('no_org')}</p>
      ) : (
        // Keyed by the organization: another organization is another read, from nothing.
        <OrgSnapshots key={org.id} org={org} t={t} container={containerRef} />
      )}
    </div>
  );
};

VendorSnapshotsScreen.displayName = 'VendorSnapshotsScreen';

/**
 * Who the caller is, and the organizations they may publish into: every
 * organization for the platform administrator, else the ones they are a
 * member of — the shell's own rule for its switcher. Project › Shared with
 * reads them the same way.
 */
export function useOrganizations(api: VendorCodeApiService): { me: string | null; orgs: Tenant[] | null } {
  const [state, setState] = useState<{ me: string | null; orgs: Tenant[] | null }>({ me: null, orgs: null });
  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const me = await api.me.fetch();
        const home = me?.subject_tenant_id;
        let tenants: (Tenant | null)[];
        if (home === PLATFORM_ROOT_TENANT_ID) {
          tenants = (await api.organizations({ tenantId: home }).fetch())?.items ?? [];
        } else {
          const memberships = (await api.memberships.fetch())?.items ?? [];
          tenants = await Promise.all(
            memberships.map((m) =>
              api
                .tenant({ tenantId: m.org_id })
                .fetch()
                .catch(() => null)
            )
          );
        }
        if (live) setState({ me: me?.subject_id ?? null, orgs: organizationChoices(tenants) });
      } catch {
        // No list of organizations: the dialog says so; the list still shows ids.
        if (live) setState((s) => ({ ...s, orgs: [] }));
      }
    })();
    return () => {
      live = false;
    };
  }, [api]);
  return state;
}

function OrgSnapshots({
  org,
  t,
  container,
}: {
  org: { id: string; name: string };
  t: Text;
  /** Where the dialog portals: inside this screen's themed shadow root. */
  container: React.RefObject<HTMLDivElement | null>;
}) {
  const api = apiRegistry.getService(VendorCodeApiService);
  const { me, orgs } = useOrganizations(api);
  const [open, setOpen] = useState(false);
  /** Reads the grid again: set by the grid, called when a publish was queued or ended. */
  const reloadRef = useRef<(() => void) | null>(null);
  const reload = useCallback(() => reloadRef.current?.(), []);

  const orgName = useCallback(
    (id: string, company?: string | null) => orgs?.find((o) => o.id === id)?.name ?? company ?? id.slice(0, 8),
    [orgs]
  );

  return (
    <>
      <header className={styles.header}>
        <h1 className={styles.title}>{t('title')}</h1>
        <Button className={styles.headerAction} onClick={() => setOpen(true)} data-snapshot-publish>
          {t('publish')}
        </Button>
      </header>
      <p className={styles.about}>{t('about', { org: org.name })}</p>
      <SnapshotsGrid orgId={org.id} t={t} me={me} orgName={orgName} reloadRef={reloadRef} />
      <PublishSnapshotDialog
        open={open}
        org={org}
        orgs={orgs}
        t={t}
        container={container}
        onClose={() => setOpen(false)}
        onChanged={reload}
      />
    </>
  );
}
