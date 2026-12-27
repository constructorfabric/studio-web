/**
 * Publishes the Specs kit's column of the project's sources (`specsColumn`)
 * for the list another kit draws of them, while the kit's part of Sources is
 * mounted: the specs per source, read again when a run of the project ends
 * (a sync brings new files), and the project's own documents. Opening what
 * came out of a source hands it to the tab that claims the `source` moment;
 * opening the uploads, the tab that claims `uploads`.
 */

import { useCallback, useMemo } from 'react';
import { apiRegistry, useApiQuery, useMfeBridge, useQueryCache } from '@gears-frontx/react';
import {
  handOffSource,
  isRunEndingFor,
  openScreen,
  useLandingRoute,
  useProjectConfig,
  usePublishSourceFacts,
  useStudioEventRefresh,
} from '@constructor-studio/mfe-shared';
import { DocumentsApiService } from '@constructor-studio/project-specs-shared/documents';
import { useProjectDocuments } from '@constructor-studio/project-specs-shared/documents/read';
import { useSourceFactsText, useSourceFactsTranslations } from '../i18n';
import { specsColumn } from '../model/sourceFacts';

export function usePublishSpecsFacts(projectId: string, workspaceId: string | null): void {
  const { isLoaded } = useSourceFactsTranslations();
  const t = useSourceFactsText();
  const bridge = useMfeBridge();
  const cache = useQueryCache();
  const documents = apiRegistry.getService(DocumentsApiService);
  const specs = useApiQuery(documents.specsPerSource({ scope: projectId }));
  const studio = useProjectDocuments(workspaceId, projectId);
  const config = useProjectConfig(projectId);
  useStudioEventRefresh(isRunEndingFor(projectId), () => void specs.refetch());

  const sourceRoute = useLandingRoute('source');
  const uploadsRoute = useLandingRoute('uploads');
  const openSource = useCallback(
    (fullPath: string) => {
      if (!sourceRoute) return;
      // The tab is another realm: the source goes through the shared query cache, which it reads on mount.
      handOffSource(cache, projectId, fullPath);
      openScreen(bridge, sourceRoute);
    },
    [cache, projectId, bridge, sourceRoute]
  );
  const openUploads = useCallback(() => {
    if (uploadsRoute) openScreen(bridge, uploadsRoute);
  }, [bridge, uploadsRoute]);

  const column = useMemo(
    () =>
      isLoaded && !specs.isLoading && !studio.loading && !config.loading
        ? specsColumn({
            t,
            sources: config.config?.sources ?? [],
            specs: specs.isError ? null : (specs.data ?? null),
            // Without a workspace they cannot be read either.
            uploads: workspaceId === null || studio.failed ? null : studio.own,
            openSource: sourceRoute ? openSource : null,
            openUploads: uploadsRoute ? openUploads : null,
          })
        : null,
    [
      isLoaded,
      t,
      specs.isLoading,
      specs.isError,
      specs.data,
      studio.loading,
      studio.failed,
      studio.own,
      config.loading,
      config.config,
      workspaceId,
      sourceRoute,
      openSource,
      uploadsRoute,
      openUploads,
    ]
  );
  usePublishSourceFacts(projectId, column);
}
