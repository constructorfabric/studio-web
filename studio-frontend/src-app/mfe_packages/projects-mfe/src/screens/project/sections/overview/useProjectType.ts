import { apiRegistry, useApiQuery } from '@gears-frontx/react';
import { useOrganization, type ProjectConfig } from '@constructor-studio/mfe-shared';
import { ProjectStatusApiService, type ProjectTypeKit } from '../../../../api/ProjectStatusApiService';
import { typeOf } from '../../../../model/nextSteps';
import { useProjectConfig } from '../../../../shared/useProjectConfig';

/**
 * The project's type (ADR-0073) and its config, as the Overview's header,
 * About and Next steps read them: the type kit the config names, looked up
 * among the organization's project types. `null` for a project with no type,
 * or one whose type is not offered any more.
 */
export function useProjectType(
  projectId: string,
  orgId: string | null = null
): { type: ProjectTypeKit | null; config: ProjectConfig | null } {
  const { org } = useOrganization();
  const types = useApiQuery(
    apiRegistry.getService(ProjectStatusApiService).projectTypeKits({ organizationId: orgId ?? org?.id ?? null }),
    { staleTime: Infinity }
  );
  const { config } = useProjectConfig(projectId);
  return { type: typeOf(types.data?.items, config?.project_type_kit, config?.project_type_id), config };
}
