/**
 * What the Gears matcher kit's screens read and write besides a project's
 * strategy and its gear matches (those are the Project product kit's
 * `AssemblyApiService`, `@constructor-studio/project-product-shared/assembly`,
 * which its Product page reads too). Each gear keeps its own path under the gateway
 * prefix, as its kit.json's permissions name them:
 *
 * - `studio-product` — the project's product record (Gear match's "Add to
 *   product" reads it, completes it through Gearbox and saves it, as the
 *   product's configurator does), the engine's catalogue, a starter gear for
 *   a gap, and the organization's use of the matcher and its run settings;
 * - `studio-spec-mapping` — the project's spec plan, to say where the two
 *   strategies agree.
 *
 * The shapes are only what these screens read; the Project product kit's MFE
 * keeps the whole record's.
 *
 * Every route names the organization on screen (`organization_id`), from the
 * shell's context with each call, never from state kept in this module, so a
 * switch of organization cannot send a request, or serve a cached answer,
 * under the one before.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import { withOrganization } from '@constructor-studio/project-product-shared/assembly';
import type { GearMatchUsage } from '../model/gear-match-usage';
import type { MatcherSettings, MatcherSettingsUpdate } from '../model/matcher-settings';

/** A gear's settings in the product: values by field, by gear. */
export type GearConfig = Record<string, Record<string, unknown>>;

/** The project's product record, as far as Gear match reads it. */
export interface ProjectProduct {
  product_id?: string;
  name?: string;
  /** Catalogue names (`cf-gears-api-gateway`), in the order they were picked. */
  gears?: string[];
  config?: GearConfig;
}

/** What a save of the product record sends. */
export interface SaveProductBody {
  product_id?: string;
  name?: string;
  gears?: string[];
  config?: GearConfig;
}

/** One gear the engine's completion added or took out, and why. */
export interface ProductChange {
  /** Crate name. */
  gear: string;
  added: boolean;
  reason: string;
}

/** The engine's completion of a set of picks. */
export interface CompletedProduct {
  gears: string[];
  changes: ProductChange[];
  config: GearConfig;
}

/** One gear of the engine's catalogue, as far as Gear match reads it. */
export interface CatalogueGear {
  id: string;
  package: { crate_name: string };
  /** The point a plugin fills (`fills` before gearbox#2). */
  implements?: unknown;
  fills?: unknown;
}

/** The engine's catalogue: every gear its roots hold. */
export interface GearboxCatalogue {
  catalogue: { gears: Record<string, CatalogueGear> };
}

/** One row of the project's spec plan: the gears it offers for a capability. */
export interface PlanRow {
  candidates?: { name?: string | null }[];
  providers?: { name: string }[];
}

/** One file of a starter gear. */
export interface ScaffoldFile {
  path: string;
  content: string;
}

/** What a gear scaffold wrote, or would write on a dry run. */
export interface ScaffoldResult {
  branch: string;
  commit_sha: string;
  pr_url?: string | null;
  files: ScaffoldFile[];
  /** `owner/name` written into; absent when there is nowhere to write. */
  repo?: string | null;
  /** Which repository it is: `project`, `organization` or `sources`. */
  target?: string | null;
}

/** What a scaffold is sent: the project's route picks the repository. */
export interface ScaffoldBody {
  slug: string;
  problem?: string;
  summary?: string;
  use_when?: string;
  dry_run?: boolean;
  open_pr?: boolean;
}

const enc = encodeURIComponent;

export class GearsMatcherApiService extends BaseApiService {
  constructor() {
    // A completion resolves the whole product: minutes, not seconds.
    const restProtocol = new RestProtocol({ timeout: 300000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    // The gateway prefix: every path below names its gear.
    super({ baseURL: '/cf' }, restProtocol, restEndpoints);
  }

  private get rest() {
    return this.protocol(RestEndpointProtocol);
  }

  /* ── the project's product (studio-product) ── */

  readonly projectProduct = this.protocol(RestEndpointProtocol).queryWith<
    { nodes: { value: ProjectProduct }[] },
    { projectId: string; org: string | null }
  >(({ projectId, org }) => withOrganization(`/studio-product/v1/projects/${enc(projectId)}/product`, org));

  saveProjectProduct(org: string | null, projectId: string) {
    return this.rest.mutation<{ value: ProjectProduct }, SaveProductBody>(
      'PUT',
      withOrganization(`/studio-product/v1/projects/${enc(projectId)}/product`, org)
    );
  }

  completeProduct(org: string | null) {
    return this.rest.mutation<CompletedProduct, { gears: string[]; config: GearConfig }>(
      'POST',
      withOrganization('/studio-product/v1/gearbox/complete', org)
    );
  }

  /** The engine's catalogue: every gear its roots hold. */
  readonly gearboxCatalogue = this.protocol(RestEndpointProtocol).queryWith<GearboxCatalogue, { org: string | null }>(
    ({ org }) => withOrganization('/studio-product/v1/gearbox/catalogue', org)
  );

  /** A starter gear for a gap, on the project's route. */
  scaffoldGear(org: string | null, projectId: string) {
    return this.rest.mutation<ScaffoldResult, ScaffoldBody>(
      'POST',
      withOrganization(`/studio-product/v1/projects/${enc(projectId)}/scaffold`, org)
    );
  }

  /* ── the specs (studio-spec-mapping) ── */

  readonly projectPlan = this.protocol(RestEndpointProtocol).queryWith<
    { items: PlanRow[]; total: number },
    { projectId: string; org: string | null }
  >(({ projectId, org }) => withOrganization(`/studio-spec-mapping/v1/plan?project_id=${enc(projectId)}`, org));

  /* ── the organization's matcher (studio-product, ADR-0072) ── */

  /** How the organization's projects use the gears matcher, over the last `periodDays`. */
  readonly gearMatchUsage = this.protocol(RestEndpointProtocol).queryWith<
    GearMatchUsage,
    { organizationId: string; periodDays: number }
  >(({ organizationId, periodDays }) =>
    withOrganization(`/studio-product/v1/gear-match-usage?period_days=${periodDays}&limit=200`, organizationId)
  );

  /** A strategy's service's run settings: provider, models, call bounds. */
  readonly matcherSettings = this.protocol(RestEndpointProtocol).queryWith<
    MatcherSettings,
    { organizationId: string; strategy: string }
  >(({ organizationId, strategy }) =>
    withOrganization(`/studio-product/v1/gears-matcher-settings?strategy=${enc(strategy)}`, organizationId)
  );

  /** Replace their override; 409 when they changed since they were read. */
  putMatcherSettings(organizationId: string, strategy: string) {
    return this.rest.mutation<MatcherSettings, MatcherSettingsUpdate>(
      'PUT',
      withOrganization(`/studio-product/v1/gears-matcher-settings?strategy=${enc(strategy)}`, organizationId)
    );
  }
}
