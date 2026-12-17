/**
 * Archive the project, or restore it (`project_archive_set`): an archived
 * project stays as it is but is read only, and its workspace's list hides it
 * by default. Who may is the gear's to say (an administrator of the
 * organization, as for deleting it), and its refusal is shown.
 */

import React, { useState } from 'react';
import { Button } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import { useSettingsSectionTranslations } from '../../../../i18n';
import styles from './SettingsSection.module.css';

export const ArchiveRow: React.FC<{
  archived: boolean;
  setArchived: (archived: boolean) => Promise<void>;
}> = ({ archived, setArchived }) => {
  const { t } = useSettingsSectionTranslations();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const change = async () => {
    setBusy(true);
    setError(null);
    try {
      await setArchived(!archived);
    } catch (failure) {
      setError(refusalText(failure) ?? String(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div data-project-archive={archived ? 'archived' : 'active'}>
      <div className={styles.dangerRow}>
        <div>
          <div className={styles.dangerName}>{t(archived ? 'unarchive_project' : 'archive_project')}</div>
          <div className={styles.note}>{t(archived ? 'unarchive_project_about' : 'archive_project_about')}</div>
        </div>
        <Button variant="outline" disabled={busy} onClick={() => void change()} data-project-archive-toggle>
          {busy ? t('archive_working') : t(archived ? 'unarchive_project' : 'archive_project')}
        </Button>
      </div>
      {error && (
        <p role="alert" className={styles.failure}>
          {t('archive_failed', { reason: error })}
        </p>
      )}
    </div>
  );
};

ArchiveRow.displayName = 'ArchiveRow';
