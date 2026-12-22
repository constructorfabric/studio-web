/**
 * Project › Timeline (ADR-0066), the project-lifecycle kit's section: the
 * project's milestones, the `milestone` type this kit brings (ADR-0070 §2).
 * It was a section of activity-mfe's entry beside Activity; it is an entry
 * of its own here, and the shell still relays it as the `timeline` section.
 */

import React from 'react';
import { useSharedProperty } from '@gears-frontx/react';
import {
  OrganizationProvider,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  useHostChrome,
} from '@constructor-studio/mfe-shared';
import { PageEmpty, PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { useTimelineTranslations } from './i18n';
import { TimelineScreen } from './screens/timeline/TimelineScreen';
import styles from './screens/Screen.module.css';

export const TimelineRoot: React.FC = () => {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const projectId = typeof project === 'string' && project ? project : null;
  const { containerRef, dataTheme } = useHostChrome();
  const { t, loading } = useTimelineTranslations();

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
        <ProjectPage title={t('timeline_title')}>
          <PageEmpty title={t('no_project')} />
        </ProjectPage>
      );
    }
    // Keyed by the project: another project is another read, from nothing.
    return <TimelineScreen key={projectId} projectId={projectId} t={t} container={containerRef} />;
  };

  return (
    <OrganizationProvider>
      <div ref={containerRef} className={styles.screen} data-theme={dataTheme}>
        {body()}
      </div>
    </OrganizationProvider>
  );
};

TimelineRoot.displayName = 'TimelineRoot';
