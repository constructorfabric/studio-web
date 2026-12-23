/**
 * What every one of this kit's contributions to the project frame shares: the
 * host's theme on its root, the project and organization from the host's
 * properties set on the sync's scope, the organization and workspace read,
 * and the sources' words loaded before anything is drawn.
 */

import React, { useEffect } from 'react';
import { useSharedProperty } from '@gears-frontx/react';
import {
  OrganizationProvider,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  WorkspaceProvider,
  useEverLoaded,
  useHostChrome,
  useOrganizationId,
} from '@constructor-studio/mfe-shared';
import { useSyncTranslations } from '@constructor-studio/project-git-shared/artifacts/sync';
import { useSourcesSectionTranslations } from '../i18n';
import { sourcesScope } from './sourcesInit';
import styles from './SourcesContribution.module.css';

/** The open project's id, as the host publishes it; null outside a project. */
export function useOpenProject(): string | null {
  const published = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  return typeof published === 'string' && published ? published : null;
}

const Loaded: React.FC<{ fallback: React.ReactNode; children: (projectId: string) => React.ReactNode; projectId: string }> = ({
  fallback,
  children,
  projectId,
}) => {
  const { isLoaded, error } = useSourcesSectionTranslations();
  const everLoaded = useEverLoaded(isLoaded);
  // The sync engine's words, for why a repository's sync stopped.
  useSyncTranslations();
  if (!everLoaded && !error) return <>{fallback}</>;
  return <>{children(projectId)}</>;
};

export const SourcesContribution: React.FC<{
  /** Drawn while the words load. */
  fallback?: React.ReactNode;
  children: (projectId: string) => React.ReactNode;
}> = ({ fallback = null, children }) => {
  const projectId = useOpenProject();
  // A project's syncs are filed under its organization, which for a platform
  // administrator is not home: the sync lists that organization's runs too.
  const organizationId = useOrganizationId();
  const { containerRef, dataTheme } = useHostChrome();

  useEffect(() => {
    sourcesScope.set({ projectId, organizationId });
  }, [projectId, organizationId]);

  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme}>
      <OrganizationProvider>
        <WorkspaceProvider>
          {/* Keyed by the project: another project is other sources, from nothing. */}
          {projectId && (
            <Loaded key={projectId} projectId={projectId} fallback={fallback}>
              {children}
            </Loaded>
          )}
        </WorkspaceProvider>
      </OrganizationProvider>
    </div>
  );
};

SourcesContribution.displayName = 'SourcesContribution';
