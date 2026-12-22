/**
 * What Organization › Settings writes besides the account system's rename and
 * delete (those are `AccountsApiService`'s): the organization's logo and its CI
 * (`studio-organizations`, ADR-0090 §3) and a request to convert it between
 * managed and self-managed (account-management's dual-consent conversion). The
 * logo and conversion are the routes the prototype's Admin › Organizations
 * card called; the CI is also the MCP tools `organization_ci` and
 * `organization_ci_set`.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';

export interface OrganizationLogo {
  content_type: string;
  /** The image, base64. */
  data: string;
  digest?: string;
}

export interface ConversionRequest {
  request_id?: string;
  id?: string;
  tenant_id?: string;
  target_mode: string;
  status: string;
}

export type ManagementMode = 'managed' | 'self_managed';

/** One CI an organization may choose (`OrganizationCiOptionDto`). */
export interface OrganizationCiOption {
  /** `studio`, or a CI a kit brings; the list is open. */
  ci: string;
  /** What a person reads for it, as the kit that brings it registered it; a server from before labels sends none. */
  label?: string | null;
  /** The kit that must apply to the organization for it. */
  requires_kit?: string | null;
  available: boolean;
}

/** An organization's CI (`OrganizationCiDto`, `GET /studio-organizations/v1/ci`). */
export interface OrganizationCi {
  /** What was chosen; `studio` when nothing was. */
  ci: string;
  /** What is in force: the choice, or `studio` when its kit no longer applies. */
  effective_ci: string;
  /** The `build_on` kind a project's build configuration starts from. */
  build_on: string;
  options: OrganizationCiOption[];
}

const q = (params: Record<string, string>) => new URLSearchParams(params).toString();

export class OrganizationSettingsApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    super({ baseURL: '/cf' }, restProtocol, new RestEndpointProtocol(restProtocol));
  }

  private get rest() {
    return this.protocol(RestEndpointProtocol);
  }

  /** The organization's logo; 404 when it has none. */
  readonly logo = this.protocol(RestEndpointProtocol).queryWith<OrganizationLogo, { orgId: string }>(
    ({ orgId }) => `/studio-organizations/v1/logo?${q({ organization_id: orgId })}`
  );

  setLogo(orgId: string) {
    return this.rest.mutation<OrganizationLogo, { content_type: string; data: string }>(
      'PUT',
      `/studio-organizations/v1/logo?${q({ organization_id: orgId })}`
    );
  }

  deleteLogo(orgId: string) {
    return this.rest.mutation<void, void>('DELETE', `/studio-organizations/v1/logo?${q({ organization_id: orgId })}`);
  }

  /** The organization's CI (ADR-0090 §3); anyone who reaches it reads it. */
  readonly ci = this.protocol(RestEndpointProtocol).queryWith<OrganizationCi, { orgId: string }>(
    ({ orgId }) => `/studio-organizations/v1/ci?${q({ organization_id: orgId })}`
  );

  /** Choose the organization's CI: an administrator of its builds, or a platform administrator. */
  setCi(orgId: string) {
    return this.rest.mutation<OrganizationCi, { ci: string }>(
      'PUT',
      `/studio-organizations/v1/ci?${q({ organization_id: orgId })}`
    );
  }

  requestConversion(tenantId: string) {
    return this.rest.mutation<ConversionRequest, { target_mode: ManagementMode; comment: string }>(
      'POST',
      `/account-management/v1/tenants/${encodeURIComponent(tenantId)}/conversions`
    );
  }
}
