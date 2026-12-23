import React, { useEffect } from 'react';
import { useSharedProperty } from '@gears-frontx/react';
import {
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  useHostChrome,
  useOrganizationId,
} from '@constructor-studio/mfe-shared';
import { PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { projectScope } from './init';
import { usePullText } from './i18n';
import { PullScreen } from './screens/pulls/PullScreen';
import styles from './screens/pulls/pulls.module.css';

export const PullRoot: React.FC = () => {
  const current = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const projectId = typeof current === 'string' && current ? current : null;
  const organizationId = useOrganizationId();
  const { containerRef, dataTheme } = useHostChrome();
  const { loading, t } = usePullText();
  useEffect(() => {
    projectScope.set({ projectId, organizationId });
  }, [projectId, organizationId]);
  return (
    <div ref={containerRef} data-theme={dataTheme} className={styles.screen}>
      <ProjectPage title={loading ? null : t('title')} section="pull-requests">
        {loading || !projectId ? <PageLoading /> : <PullScreen key={projectId} project={projectId} />}
      </ProjectPage>
    </div>
  );
};
PullRoot.displayName = 'PullRoot';
