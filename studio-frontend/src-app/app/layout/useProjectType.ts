/**
 * The open project's type, for the tabs of one project type
 * (`presentation.projectTypes`, ADR-0073 Amendment 3): a kit may declare
 * several project types, and a tab of one of them (Vendor code's Shared
 * with, of its Vendor product) is not another's. The type is what the
 * project's creation recorded, `project.config` `project_type_id`.
 */
import { apiRegistry, useApiQuery, useAppSelector } from '@gears-frontx/react';
import { AccountsApiService, PROJECT_CONFIG_TYPE, type ProjectConfig } from '@constructor-studio/mfe-shared';
import { APP_CONTEXT_SLICE_KEY, type AppContextState } from '@/app/slices/appContextSlice';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';

/**
 * Whether `screen` belongs in a project of type `typeId`: always, unless it
 * names the project types it is for; then only in one of those, and not
 * while the type is unknown (`undefined`).
 */
export function projectTypeFits(screen: StudioScreenExtension, typeId: string | null | undefined): boolean {
  const wanted = screen.presentation.projectTypes;
  if (!wanted || wanted.length === 0) return true;
  return typeof typeId === 'string' && wanted.includes(typeId);
}

/** The open project's type id: `null` for none recorded, `undefined` while unknown or with no project open. */
export function useProjectTypeId(): string | null | undefined {
  const projectId = useAppSelector(
    (state) => (state[APP_CONTEXT_SLICE_KEY] as AppContextState | undefined)?.project?.id ?? null
  );
  const read = useApiQuery(
    apiRegistry
      .getService(AccountsApiService)
      .getTenantMetadata<ProjectConfig>({ tenantId: projectId ?? '', metadataType: PROJECT_CONFIG_TYPE }),
    { enabled: !!projectId }
  );
  if (!projectId || read.data === undefined) return undefined;
  return read.data?.value?.project_type_id ?? null;
}
