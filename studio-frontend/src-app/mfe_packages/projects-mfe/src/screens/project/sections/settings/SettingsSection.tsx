/**
 * Project › Settings: one card per setting, each reading and changing it
 * through the route its studio-mcp tool calls (General: `project_settings`;
 * the danger zone: deleting the project).
 */

import React from 'react';
import { useSettingsSectionTranslations } from '../../../../i18n';
import { SectionSkeleton } from '../../../../components/SectionStates';
import { GeneralSettings } from './GeneralSettings';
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
  const { loading } = useSettingsSectionTranslations();
  if (loading) return <SectionSkeleton />;
  return (
    <div className={styles.section} data-project-settings>
      <GeneralSettings key={projectId} projectId={projectId} onRenamed={onRenamed} />
      <DangerZone key={`danger-${projectId}`} name={projectName} remove={remove} onDeleted={onDeleted} />
    </div>
  );
};

SettingsSection.displayName = 'SettingsSection';
