/**
 * studio-product's routes of how a product is assembled (ADR-0072, ADR-0074):
 * the strategy a project's product is assembled by and the organization's
 * default, and the gear matches a service strategy runs over the project's
 * specifications (docs/design/product-gear-match.md).
 *
 * Server state, in the Project product kit's shared package: its Product page
 * (the assembly panel) and the Gears matcher kit's Gear match and
 * Organization › Gears matcher, a kit that requires this one, read and write
 * the same routes (`@constructor-studio/project-product-shared/assembly`; its
 * DTOs are `…/assembly/types`).
 *
 * Every route names the organization on screen (`organization_id`) when the
 * caller gives one: a caller's home tenant need not be it. It comes from the
 * shell's context with each call, never from state kept here, and it is part
 * of each read's path, so a read's cached answer is that organization's own.
 *
 * The routes, whole, for `scripts/check-api-usage.mjs` (it reads a relative
 * path only when it is a call's literal argument):
 *
 * - `/cf/studio-product/v1/project-assembly-strategy`, `/cf/studio-product/v1/assembly-strategy`;
 * - `/cf/studio-product/v1/gear-matches`, `/cf/studio-product/v1/gear-matches/{match_id}`,
 *   `/cf/studio-product/v1/gear-matches/{match_id}/diff`, `/cf/studio-product/v1/gear-matches/{match_id}/cancel`;
 * - `/cf/studio-product/v1/gear-match-decisions`, `/cf/studio-product/v1/gear-match-answers`.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type {
  AssemblyStrategy,
  GearMatch,
  GearMatchAnswerBody,
  GearMatchDecisionBody,
  GearMatchDiff,
  GearMatchItem,
  KeptGearMatchFact,
  StartedGearMatch,
  StartGearMatchBody,
  StrategyChoiceBody,
} from './assemblyTypes';
import { IdempotencyKeyPlugin } from '@constructor-studio/mfe-shared';

export const ASSEMBLY_API_BASE_URL = '/cf/studio-product/v1';

const enc = encodeURIComponent;

/**
 * `path` naming the organization on screen, when there is one and the path
 * names none yet: the product's routes answer for the organization they are
 * asked about.
 */
export function withOrganization(path: string, org: string | null | undefined): string {
  if (!org || /[?&]organization_id=/.test(path)) return path;
  return `${path}${path.includes('?') ? '&' : '?'}organization_id=${enc(org)}`;
}

/** `&strategy=` for a strategy other than the shipped one, which a route takes when none is named. */
const strategyParam = (strategy?: string) =>
  strategy && strategy !== 'gears_matcher' ? `&strategy=${enc(strategy)}` : '';

const project = (id: string) => `project_id=${enc(id)}`;

/**
 * Whether a request URL, as the plugins see it (base included), starts a
 * match: `POST /gear-matches` queues a run, and a lost answer retried answers
 * the run the first one started.
 */
export function startsGearMatch(url: string): boolean {
  return /\/studio-product\/v1\/gear-matches(\?|$)/.test(url);
}

export class AssemblyApiService extends BaseApiService {
  constructor() {
    // The timeout the product's client gave these routes when they were its own.
    const restProtocol = new RestProtocol({ timeout: 300000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    restProtocol.plugins.add(new IdempotencyKeyPlugin(startsGearMatch));

    super({ baseURL: ASSEMBLY_API_BASE_URL }, restProtocol, restEndpoints);
  }

  private get rest() {
    return this.protocol(RestEndpointProtocol);
  }

  /* ── how a product is assembled ── */

  /** The strategy the project's product is assembled by, where it comes from, and why it falls back. */
  readonly assemblyStrategy = this.protocol(RestEndpointProtocol).queryWith<
    AssemblyStrategy,
    { projectId: string; org: string | null }
  >(({ projectId, org }) => withOrganization(`/project-assembly-strategy?${project(projectId)}`, org));

  /** The project's own choice; `null` follows the organization's default. */
  setAssemblyStrategy(org: string | null, projectId: string) {
    return this.rest.mutation<AssemblyStrategy, StrategyChoiceBody>(
      'PUT',
      withOrganization(`/project-assembly-strategy?${project(projectId)}`, org)
    );
  }

  /** The organization's default (the organization on screen). */
  readonly organizationAssemblyStrategy = this.protocol(RestEndpointProtocol).queryWith<
    AssemblyStrategy,
    { organizationId: string }
  >(({ organizationId }) => withOrganization('/assembly-strategy', organizationId));

  /** Set the organization's default; `null` goes back to Studio's. */
  setOrganizationAssemblyStrategy(organizationId: string) {
    return this.rest.mutation<AssemblyStrategy, StrategyChoiceBody>(
      'PUT',
      withOrganization('/assembly-strategy', organizationId)
    );
  }

  /* ── gear matches ── */

  /** Start a match; `strategy` is the service strategy (`gears_matcher` when absent, ADR-0074). */
  startGearMatch(org: string | null, projectId: string, strategy?: string) {
    return this.rest.mutation<StartedGearMatch, StartGearMatchBody>(
      'POST',
      withOrganization(`/gear-matches?${project(projectId)}${strategyParam(strategy)}`, org)
    );
  }

  /** A strategy's runs for the project, newest first. */
  readonly gearMatches = this.protocol(RestEndpointProtocol).queryWith<
    { items: GearMatchItem[]; total: number },
    { projectId: string; strategy?: string; org: string | null }
  >(({ projectId, strategy, org }) =>
    withOrganization(`/gear-matches?${project(projectId)}${strategyParam(strategy)}`, org)
  );

  /** One match (`latest` of a strategy, or its id), read per requirement. */
  readonly gearMatch = this.protocol(RestEndpointProtocol).queryWith<
    GearMatch,
    { projectId: string; matchId: string; strategy?: string; org: string | null }
  >(({ projectId, matchId, strategy, org }) =>
    withOrganization(`/gear-matches/${enc(matchId)}?${project(projectId)}${strategyParam(strategy)}`, org)
  );

  /** What changed against the run before it, or against `base`. */
  readonly gearMatchDiff = this.protocol(RestEndpointProtocol).queryWith<
    GearMatchDiff,
    { projectId: string; matchId: string; base?: string; org: string | null }
  >(({ projectId, matchId, base, org }) =>
    withOrganization(`/gear-matches/${enc(matchId)}/diff?${project(projectId)}${base ? `&base=${enc(base)}` : ''}`, org)
  );

  cancelGearMatch(org: string | null, projectId: string, matchId: string) {
    return this.rest.mutation<GearMatchItem, Record<string, never>>(
      'POST',
      withOrganization(`/gear-matches/${enc(matchId)}/cancel?${project(projectId)}`, org)
    );
  }

  /** A member's decision on a candidate gear, or on a requirement itself; kept with the project. */
  putGearMatchDecision(org: string | null, projectId: string) {
    return this.rest.mutation<KeptGearMatchFact, GearMatchDecisionBody>(
      'PUT',
      withOrganization(`/gear-match-decisions?${project(projectId)}`, org)
    );
  }

  /** An answer to a question a match asked; the next run reads it beside the requirement. */
  putGearMatchAnswer(org: string | null, projectId: string) {
    return this.rest.mutation<KeptGearMatchFact, GearMatchAnswerBody>(
      'PUT',
      withOrganization(`/gear-match-answers?${project(projectId)}`, org)
    );
  }
}
