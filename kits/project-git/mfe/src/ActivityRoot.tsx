/**
 * Project › Activity, the Git collaboration kit's (`project-git`) project
 * section. The Timeline (ADR-0066), which shared this entry, is the Project
 * lifecycle kit's own MFE's (`kits/project-lifecycle/mfe`).
 */

import React from 'react';
import { useSharedProperty } from '@gears-frontx/react';
import {
  OrganizationProvider,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  useHostChrome,
} from '@constructor-studio/mfe-shared';
import { PageEmpty, PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { useActivityTranslations } from './i18n';
import { ActivityScreen } from './screens/activity/ActivityScreen';
import styles from './screens/Screen.module.css';

export const ActivityRoot: React.FC = () => {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const projectId = typeof project === 'string' && project ? project : null;
  const { containerRef, dataTheme, language } = useHostChrome();
  const { t, loading } = useActivityTranslations();

  const body = () => {
    if (loading) {
      return (
        <ProjectPage title={null} busy>
          <PageLoading />
        </ProjectPage>
      );
    }
    if (!projectId) {
      return (
        <ProjectPage title={t('activity_title')}>
          <PageEmpty title={t('no_project')} />
        </ProjectPage>
      );
    }
    // Keyed by the project: another project is another read, from nothing.
    return <ActivityScreen key={projectId} projectId={projectId} t={t} language={language} />;
  };

  return (
    <OrganizationProvider>
      <div ref={containerRef} className={styles.screen} data-theme={dataTheme}>
        {body()}
      </div>
    </OrganizationProvider>
  );
};

ActivityRoot.displayName = 'ActivityRoot';
