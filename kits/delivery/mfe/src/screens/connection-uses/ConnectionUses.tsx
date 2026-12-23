/**
 * The delivery kit's section of Admin › Connections (the shell's
 * `admin.connections.content` slot): which environments deploy with each of
 * the organization's clusters and registries, below the connections list. The
 * list used to say it in its Used by column; the screen now names no kit, and
 * shows none of this where the kit is not installed.
 *
 * Read when drawn, and again each time the screen says its list changed (a
 * connection added, edited or removed: `useKitContentChanges`), so a removed
 * cluster leaves the section with its row. A read that fails leaves the
 * section out, as the column stayed quiet: no claim nothing checked.
 */

import { useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Card, CardContent } from '@gears-frontx/ui-kit';
import { useHostChrome, useKitContentChanges, useOrganizationId, type ScreenText } from '@constructor-studio/mfe-shared';
import { InfrastructureApiService } from '../../api/InfrastructureApiService';
import { connectionUses, type ConnectionUse } from '../../model/connection-uses';
import { useConnectionUsesTranslations } from '../../i18n';
import styles from './ConnectionUses.module.css';

export function ConnectionUses() {
  const { containerRef, dataTheme } = useHostChrome();
  const { t, loading } = useConnectionUsesTranslations();
  const orgId = useOrganizationId();
  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme} data-connection-uses-root>
      {!loading && orgId && <Uses key={orgId} orgId={orgId} t={t} />}
    </div>
  );
}

function Uses({ orgId, t }: { orgId: string; t: ScreenText }) {
  const api = apiRegistry.getService(InfrastructureApiService);
  const [uses, setUses] = useState<ConnectionUse[] | null>(null);
  const changes = useKitContentChanges('admin.connections.content');

  useEffect(() => {
    let live = true;
    Promise.all([
      api.connections({ tenantId: orgId }).fetch({ staleTime: 0 }),
      api.environments({ organizationId: orgId }).fetch({ staleTime: 0 }),
    ]).then(
      ([connections, environments]) => live && setUses(connectionUses(connections.items ?? [], environments.items ?? [])),
      () => live && setUses([])
    );
    return () => {
      live = false;
    };
  }, [api, orgId, changes]);

  if (!uses?.length) return null;
  return (
    <Card data-connection-uses>
      <CardContent className={styles.cardBody}>
        <h3 className={styles.subtitle}>{t('title')}</h3>
        <ul className={styles.rows}>
          {uses.map(({ connection, environments }) => (
            <li key={connection.id} data-connection-use={connection.id}>
              <span className={styles.name}>{connection.label || connection.provider}</span>
              <span className={styles.sub}>
                {environments.length ? t('used_envs', { names: environments.join(', ') }) : t('used_none')}
              </span>
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}
