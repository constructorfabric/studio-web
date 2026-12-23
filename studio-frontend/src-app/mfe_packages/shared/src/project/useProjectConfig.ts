import { apiRegistry, useApiQuery } from '@gears-frontx/react';
import { AccountsApiService } from '../accounts/AccountsApiService';
import { PROJECT_CONFIG_TYPE, type ProjectConfig } from './projectConfig';

/** A project's attributes (its config), as the read of them stands. */
export interface ProjectConfigState {
  config: ProjectConfig | null;
  loading: boolean;
  /** Metadata was never written for this project (404), which is not an error. */
  unset: boolean;
  failed: boolean;
}

/** One key for every read and invalidation of the config. */
export function projectConfigQuery(accounts: AccountsApiService, projectId: string) {
  return accounts.getTenantMetadata<ProjectConfig>({
    tenantId: projectId,
    metadataType: PROJECT_CONFIG_TYPE,
  });
}

/**
 * A project's attributes: the project frame's screens and a kit tab that
 * lists the project's sources read the same cache entry. One request per
 * project (the metadata lives on the project tenant, and AM has no bulk
 * metadata read), which is fine inside a row component: React Query dedupes
 * and caches per tenant id.
 */
export function useProjectConfig(tenantId: string): ProjectConfigState {
  const accounts = apiRegistry.getService(AccountsApiService);
  const { data, isLoading, isError } = useApiQuery(projectConfigQuery(accounts, tenantId));

  return {
    config: data?.value ?? null,
    loading: isLoading,
    unset: !isLoading && !isError && data === null,
    failed: isError,
  };
}
