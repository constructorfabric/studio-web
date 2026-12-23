/**
 * Project › Settings: one card per setting, each reading and changing it
 * through the route its studio-mcp tool calls (General: `project_settings`;
 * Repositories: `project_sources`; CI and build: `organization_ci`, and
 * below it what a kit contributes (`project.settings.build`); Kits:
 * `kits_installed`; the danger zone: `project_archive_set` and deleting the
 * project).
 *
 * An archived project is read only: every card shows what it holds and
 * offers no change, the server refusing one anyway (`PROJECT_ARCHIVED`),
 * until it is restored here.
 */

import React from 'react';
import { useSettingsSectionTranslations } from '../../../../i18n';
import { SectionSkeleton } from '../../../../components/SectionStates';
import { useProjectSettings } from '../../../../shared/useProjectSettings';
import { GeneralSettings } from './GeneralSettings';
import { RepositoriesSettings } from './RepositoriesSettings';
import { CiSettings } from './CiSettings';
import { KitsSettings } from './KitsSettings';
import { ArchiveRow } from './ArchiveRow';
import { DangerZone } from './DangerZone';
import styles from './SettingsSection.module.css';

export interface SettingsSectionProps {
  projectId: string;
  projectName: string;
  /** The project's name changed: the header reads it again. */
  onRenamed: () => void;
  remove: () => Promise<unknown>;
  onDeleted: () => void;
}

export const SettingsSection: React.FC<SettingsSectionProps> = ({ projectId, projectName, onRenamed, remove, onDeleted }) => {
  const { t, loading } = useSettingsSectionTranslations();
  const { settings, setArchived } = useProjectSettings(projectId);
  if (loading) return <SectionSkeleton />;
  const archived = settings?.archived === true;
  return (
    <div className={styles.section} data-project-settings data-project-archived={archived}>
      {archived && (
        <p role="status" className={styles.archived} data-project-archived-banner>
          {t('archived_banner')}
        </p>
      )}
      <GeneralSettings key={projectId} projectId={projectId} onRenamed={onRenamed} readOnly={archived} />
      <RepositoriesSettings projectId={projectId} readOnly={archived} />
      <CiSettings readOnly={archived} />
      <KitsSettings projectId={projectId} readOnly={archived} />
      <DangerZone key={`danger-${projectId}`} name={projectName} remove={remove} onDeleted={onDeleted}>
        {settings && <ArchiveRow archived={archived} setArchived={setArchived} />}
      </DangerZone>
    </div>
  );
};

SettingsSection.displayName = 'SettingsSection';
