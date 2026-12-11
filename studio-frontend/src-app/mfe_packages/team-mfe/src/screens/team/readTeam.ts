/**
 * The project's team as Project › Team and the Overview's Team section read
 * it: the organization's members, its access config (the grants that make
 * the team), and the project's name.
 */

import { apiRegistry } from '@gears-frontx/react';
import {
  ACCESS_CONFIG_TYPE,
  AccountsApiService,
  PeopleApiService,
  normalizeAccessConfig,
  orgPeople,
  type AccessConfig,
  type Member,
  type RoleDef,
} from '@constructor-studio/mfe-shared';

/** The members, the access config and the project's name; fails only when nobody can be read. */
export async function readTeam(
  orgId: string,
  projectId: string
): Promise<{ members: Member[]; cfg: AccessConfig; projectName: string | null }> {
  const api = apiRegistry.getService(PeopleApiService);
  const accounts = apiRegistry.getService(AccountsApiService);
  const [members, access, seeded, projectName] = await Promise.all([
    orgPeople(
      orgId,
      (id) => api.orgMembers(id),
      () => api.myColleagues()
    ),
    accounts
      .getTenantMetadata<Partial<AccessConfig>>({ tenantId: orgId, metadataType: ACCESS_CONFIG_TYPE })
      .fetch({ staleTime: 0 })
      .then(
        (entry) => entry?.value ?? null,
        () => null
      ),
    // The ladder a fresh organization is seeded with, from the side that seeds it.
    api.accessCatalogue.fetch().then(
      (c) => c.default_roles,
      () => [] as RoleDef[]
    ),
    accounts
      .getTenant({ tenantId: projectId })
      .fetch()
      .then(
        (p) => p.name,
        () => null
      ),
  ]);
  return { members, cfg: normalizeAccessConfig(access, seeded), projectName };
}
