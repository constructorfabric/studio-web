/**
 * Organization settings › Connections, and platform administration's
 * Connections (the platform root's, shared with every organization) — the prototype's
 * `ConnectorsView` (`App.tsx` at 00828880) with the organization as its tenant,
 * which is how the prototype rendered both. What the organization connects to
 * and shares with its projects: the connections as a table with their health
 * (asked once, kept five minutes), the provider picker and the credential form,
 * a connection made by signing in, the editor that keeps the connection's id,
 * and the repository browser of a source-code connection. A person's own
 * connections are not listed here; they are on the profile, which renders this
 * same screen with `personal` (the prototype's `ConnectorsView owner="personal"`).
 *
 * What a kit says of the organization's connections — which environments
 * deploy with a cluster or a registry — the kit draws below the list
 * (`admin.connections.content`), so the screen names no kit. Once the list is
 * read again after a connection was added, edited or removed, the anchor
 * tells it to read again too (`revision`), so the two never disagree.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Card, CardContent } from '@gears-frontx/ui-kit';
import { KitContentSlot, responseStatus, useOrganization, type OrganizationRef } from '@constructor-studio/mfe-shared';
import { AdminApiService } from '../../../api/AdminApiService';
import type { ConnectorProvider, StoredConnection } from '../../../api/types';
import { personalConnections, personalProviders, sharedConnections } from '../../../model/connections';
import { PLATFORM_ROOT_TENANT_ID } from '../../../model/members';
import { ErrorLine, Header, errText, useAdmin } from '../common';
import { AddConnection } from './AddConnection';
import { ConnectionTable } from './ConnectionTable';
import styles from '../Admin.module.css';

const NONE: StoredConnection[] = [];

export function IntegrationsSection() {
  const { t } = useAdmin();
  const { org, loading } = useOrganization();
  if (loading) return <p className={styles.muted}>{t('reading')}</p>;
  if (!org) {
    return (
      <>
        <Header title={t('int_title')} />
        <p className={styles.muted}>{t('int_no_org')}</p>
      </>
    );
  }
  return <Integrations key={org.id} org={org} />;
}

/**
 * Platform administration › Connections: the platform root's own, which every
 * organization reads with its ancestors. Only a platform administrator reaches
 * the root (the gears' tenant clamp), so no organization is in scope here.
 */
export function PlatformIntegrationsSection() {
  const { t } = useAdmin();
  const root = useMemo(() => ({ id: PLATFORM_ROOT_TENANT_ID, name: t('int_platform_name') }), [t]);
  return <Integrations org={root} platform />;
}

/**
 * One organization's connections: the shared ones (Admin › Integrations), or with
 * `personal` the caller's own there (Profile), which are added only as the caller's.
 */
export function Integrations({
  org,
  personal = false,
  platform = false,
}: {
  org: OrganizationRef;
  personal?: boolean;
  /** The platform root's connections (platform administration), not an organization's. */
  platform?: boolean;
}) {
  const { t } = useAdmin();
  const api = apiRegistry.getService(AdminApiService);
  const [providers, setProviders] = useState<ConnectorProvider[] | null>(null);
  const [connections, setConnections] = useState<StoredConnection[] | null>(null);
  const [disabled, setDisabled] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  /** The provider picker: closed (null), open on every kind (''), or open on one kind. */
  const [adding, setAdding] = useState<string | null>(null);
  /** Bumped when a repository is attached, so the browsers' "attached" marks follow. */
  const [sourcesTick, setSourcesTick] = useState(0);
  /** Bumped once the list is read again after a change, so a kit's section below reads again too. */
  const [changes, setChanges] = useState(0);

  const reload = useCallback(
    () =>
      Promise.all([
        api.connectorProviders.fetch({ staleTime: 0 }),
        api.storedConnections({ tenant: org.id, withAncestors: true }).fetch({ staleTime: 0 }),
      ]).then(
        ([p, c]) => {
          setProviders(p.items ?? []);
          setConnections(c.items ?? []);
          setDisabled(null);
          setErr(null);
        },
        (e: unknown) => {
          // 503: no driver plugin is registered in this build. Said plainly, not as an
          // empty list that reads as "nothing connected".
          if (responseStatus(e) === 503) {
            setDisabled(errText(e));
            setProviders([]);
            setConnections([]);
          } else {
            setErr(errText(e));
          }
        }
      ),
    [api, org.id]
  );

  useEffect(() => {
    void reload();
  }, [reload]);

  /** A connection was added, edited or removed: the list, then what a kit says of it below. */
  const changed = useCallback(() => reload().then(() => setChanges((n) => n + 1)), [reload]);

  // The grid reloads on a new array: kept the same while nothing was read again.
  const listed = useMemo(
    () => (connections === null ? null : personal ? personalConnections(connections) : sharedConnections(connections)),
    [connections, personal]
  );
  const offered = useMemo(
    () => (personal ? personalProviders(providers ?? []) : (providers ?? [])),
    [providers, personal]
  );

  return (
    <>
      {personal ? (
        <h3 className={styles.subtitle} data-my-connections={org.id}>
          {t('prof_connections_in', { name: org.name })}
        </h3>
      ) : (
        <Header
          title={platform ? t('int_platform_title') : t('int_organization_title')}
          info={
            <>
              <p>{platform ? t('int_platform_about') : t('int_about', { name: org.name })}</p>
              <p>{t('int_about_tokens')}</p>
            </>
          }
        />
      )}
      {err && <ErrorLine>{err}</ErrorLine>}
      {note && (
        <p className={styles.notice} role="status" data-integrations-note>
          {note}
        </p>
      )}
      {disabled && (
        <Card data-integrations-disabled>
          <CardContent className={styles.cardBody}>
            <h3 className={styles.subtitle}>{t('int_unavailable')}</h3>
            <p className={styles.muted}>{disabled}</p>
          </CardContent>
        </Card>
      )}

      {/* What is connected comes first; the picker opens above the list only when someone adds one. */}
      {!disabled && adding !== null && (
        <AddConnection
          org={org}
          providers={providers ?? []}
          category={adding || undefined}
          personal={personal}
          onClose={() => setAdding(null)}
          onAdded={(r) => {
            setNote(
              r.display_name
                ? t('int_connected_as_named', { account: r.account, name: r.display_name })
                : t('int_connected_as', { account: r.account })
            );
            setAdding(null);
            void changed();
          }}
        />
      )}

      {!disabled && (
        <ConnectionTable
          org={org}
          personal={personal}
          platform={platform}
          providers={offered}
          connections={listed ?? NONE}
          // A failed read stays "reading" under its error, never "nothing connected".
          loading={listed === null}
          sourcesTick={sourcesTick}
          adding={adding !== null}
          onAdd={(category) => setAdding(category ?? '')}
          onSourcesChanged={() => setSourcesTick((n) => n + 1)}
          onChanged={() => void changed()}
          onNote={setNote}
        />
      )}
      {/* What a kit says of the organization's connections (`admin.connections.content`); never on the profile. */}
      {!disabled && !personal && !platform && (
        <div data-connections-content>
          <KitContentSlot name="admin.connections.content" revision={changes} />
        </div>
      )}
    </>
  );
}
