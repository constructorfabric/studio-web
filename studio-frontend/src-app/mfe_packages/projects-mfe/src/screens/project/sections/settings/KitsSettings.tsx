/**
 * Settings › Kits: the kits that apply to this project and the tabs they add,
 * and the kits that may be installed for it alone (`kits_installed`,
 * `kits_catalog`). A kit installed for this project is turned on and off here
 * (`kit_project_install`, `kit_project_uninstall`); one the organization or
 * the platform installed is shown on, and theirs to remove; one the
 * organization's edition requires is never turned off. Who may change them
 * is the gear's to say (the organization's administrators), and its refusal
 * is shown.
 */

import React, { useState } from 'react';
import { apiRegistry, useApiQuery, useMfeBridge, useQueryCache } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, Switch } from '@gears-frontx/ui-kit';
import { openScreen, refusalText } from '@constructor-studio/mfe-shared';
import { KITS_ROUTE } from '@constructor-studio/mfe-shared/page';
import { ProjectSettingsApiService } from '../../../../api/ProjectSettingsApiService';
import { useSettingsSectionTranslations } from '../../../../i18n';
import { ReadFailed, SectionSkeleton } from '../../../../components/SectionStates';
import { projectKitRows, type ProjectKitRow } from '../../../../model/projectKits';
import styles from './SettingsSection.module.css';

export const KitsSettings: React.FC<{ projectId: string; readOnly?: boolean }> = ({ projectId, readOnly = false }) => {
  const { t } = useSettingsSectionTranslations();
  const bridge = useMfeBridge();
  const cache = useQueryCache();
  const api = apiRegistry.getService(ProjectSettingsApiService);
  const installed = useApiQuery(api.installedKits({ projectId }));
  // The names and tabs only: without the catalogue each kit is named by its slug.
  const catalog = useApiQuery(api.kitCatalog);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const toggle = async (row: ProjectKitRow) => {
    if (!row.toggle || busy) return;
    setBusy(row.slug);
    setError(null);
    try {
      if (row.toggle === 'install') await api.installKit(row.slug, projectId).fetch({});
      else await api.removeKit(row.slug, projectId).fetch(undefined);
      void cache.invalidate(api.installedKits({ projectId }));
    } catch (failure) {
      setError(t('kits_change_failed', { name: row.name, reason: refusalText(failure) ?? String(failure) }));
    } finally {
      setBusy(null);
    }
  };

  const lockedNote = (row: ProjectKitRow) => {
    switch (row.locked) {
      case 'required':
        return t('kits_locked_required');
      case 'organization':
        return t('kits_locked_organization');
      case 'base':
        return t('kits_locked_base');
      default:
        return null;
    }
  };

  const body = () => {
    if (installed.isLoading) return <SectionSkeleton />;
    if (installed.isError || !installed.data) {
      return <ReadFailed message={t('kits_read_failed')} retryLabel={t('retry')} onRetry={() => void installed.refetch()} />;
    }
    const rows = projectKitRows(installed.data, catalog.data ?? null);
    if (rows.length === 0) return <p className={styles.note}>{t('kits_none')}</p>;
    return (
      <ul className={styles.list} data-settings-kits>
        {rows.map((row) => {
          const note = lockedNote(row);
          return (
            <li key={row.slug} className={styles.row} data-settings-kit={row.slug} data-settings-kit-on={row.on}>
              <span className={styles.rowMain}>
                <span className={styles.rowName}>
                  {row.name} {row.from && <Badge variant="secondary">{t(`kits_from_${row.from}`)}</Badge>}
                </span>
                <span className={styles.note}>
                  {row.tabs.length > 0 ? t('kits_tabs', { tabs: row.tabs.join(', ') }) : t('kits_no_tabs')}
                </span>
                {note && <span className={styles.note}>{note}</span>}
              </span>
              <span className={styles.rowEnd}>
                <Switch
                  checked={row.on}
                  disabled={readOnly || row.toggle === null || busy !== null}
                  aria-label={t(row.on ? 'kits_turn_off' : 'kits_turn_on', { name: row.name })}
                  onCheckedChange={() => void toggle(row)}
                />
              </span>
            </li>
          );
        })}
      </ul>
    );
  };

  return (
    <Card data-settings-kits-card>
      <CardContent className={styles.card}>
        <div className={styles.dangerRow}>
          <h3 className={styles.title}>{t('kits_title')}</h3>
          <Button size="sm" variant="ghost" onClick={() => openScreen(bridge, KITS_ROUTE.project)} data-settings-open-kits>
            {t('kits_open')}
          </Button>
        </div>
        {body()}
        {error && (
          <p role="alert" className={styles.failure}>
            {error}
          </p>
        )}
      </CardContent>
    </Card>
  );
};

KitsSettings.displayName = 'KitsSettings';
