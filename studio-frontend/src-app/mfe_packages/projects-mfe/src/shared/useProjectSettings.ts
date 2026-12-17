/**
 * A project's own settings (`project_settings`), and saving a change of them
 * (`project_settings_set`): the read Project › Settings' General card shows,
 * read again after each save.
 */

import { useCallback } from 'react';
import { apiRegistry, useApiQuery, useQueryCache } from '@gears-frontx/react';
import {
  ProjectSettingsApiService,
  type ProjectSettings,
  type ProjectSettingsChange,
} from '../api/ProjectSettingsApiService';

export interface ProjectSettingsState {
  settings: ProjectSettings | null;
  loading: boolean;
  failed: boolean;
  retry: () => void;
  /** Save `change`; rejects with the server's refusal. */
  save: (change: ProjectSettingsChange) => Promise<ProjectSettings>;
}

export function useProjectSettings(projectId: string): ProjectSettingsState {
  const api = apiRegistry.getService(ProjectSettingsApiService);
  const cache = useQueryCache();
  const { data, isLoading, isError, refetch } = useApiQuery(api.settings({ projectId }));

  const save = useCallback(
    async (change: ProjectSettingsChange) => {
      const next = await api.saveSettings(projectId).fetch(change);
      void cache.invalidate(api.settings({ projectId }));
      return next;
    },
    [api, cache, projectId]
  );

  return {
    settings: data ?? null,
    loading: isLoading,
    failed: isError,
    retry: () => void refetch(),
    save,
  };
}
