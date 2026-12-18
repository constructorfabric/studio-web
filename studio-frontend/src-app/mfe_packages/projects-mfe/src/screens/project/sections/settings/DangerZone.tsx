/**
 * Settings' danger zone: what the section puts first (archiving the project),
 * then deleting it, after its name is typed back.
 * What goes and what stays is said in the dialog; who may is the gear's to
 * say (an administrator of the organization), and its refusal is shown there.
 */

import React, { useRef, useState } from 'react';
import { Button, Card, CardContent } from '@gears-frontx/ui-kit';
import { DeleteTenantDialog } from '@constructor-studio/mfe-shared/page';
import { useProjectText } from '../../../../i18n';
import styles from './SettingsSection.module.css';

export const DangerZone: React.FC<{
  name: string;
  remove: () => Promise<unknown>;
  onDeleted: () => void;
  /** Rows shown above deleting: archiving the project. */
  children?: React.ReactNode;
}> = ({ name, remove, onDeleted, children }) => {
  const t = useProjectText();
  const container = useRef<HTMLDivElement>(null);
  const [asking, setAsking] = useState(false);
  const [deleted, setDeleted] = useState(false);

  if (deleted) {
    return (
      <p role="status" data-project-deleted>
        {t('delete_project_done', { name })}
      </p>
    );
  }
  return (
    <div ref={container}>
      <Card className={styles.danger} data-project-danger>
        <CardContent className={styles.card}>
          <h3 className={styles.dangerTitle}>{t('danger_zone')}</h3>
          {children}
          <div className={styles.dangerRow}>
            <div>
              <div className={styles.dangerName}>{t('delete_project')}</div>
              <div className={styles.note}>{t('delete_project_about')}</div>
            </div>
            <Button variant="destructive" onClick={() => setAsking(true)} data-project-delete>
              {t('delete_project')}
            </Button>
          </div>
        </CardContent>
      </Card>
      <DeleteTenantDialog
        open={asking}
        title={t('delete_project_title', { name })}
        body={
          <ul>
            <li>{t('delete_project_sessions')}</li>
            <li>{t('delete_project_data')}</li>
            <li>{t('delete_project_repositories')}</li>
            <li>{t('delete_project_namespaces')}</li>
          </ul>
        }
        name={name}
        typePrompt={t('delete_type_name', { name })}
        confirmLabel={t('delete_project')}
        busyLabel={t('deleting')}
        labels={{ cancel: t('cancel'), close: t('close') }}
        container={container}
        onConfirm={async () => {
          await remove();
          setDeleted(true);
          onDeleted();
        }}
        onClose={() => setAsking(false)}
      />
    </div>
  );
};

DangerZone.displayName = 'DangerZone';
