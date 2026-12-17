/**
 * A project's own settings (`project_settings`), saving a change of them
 * (`project_settings_set`), and archiving or restoring the project
 * (`project_archive_set`): the read Project › Settings shows, read again
 * after each change.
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
  /** Archive the project (`true`) or restore it; rejects with the server's refusal. */
  setArchived: (archived: boolean) => Promise<void>;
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

  const setArchived = useCallback(
    async (archived: boolean) => {
      await api.setArchived(projectId).fetch({ archived });
      void cache.invalidate(api.settings({ projectId }));
    },
    [api, cache, projectId]
  );

  return {
    settings: data ?? null,
    loading: isLoading,
    failed: isError,
    retry: () => void refetch(),
    save,
    setArchived,
  };
}
