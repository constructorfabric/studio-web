/**
 * The calls the Gears matcher kit's screens make, over this kit's
 * `GearsMatcherApiService`, mfe-shared's `AssemblyApiService` (a project's
 * strategy and its gear matches) and `ConnectorsApiService` (a strategy's
 * service, as an organization connection).
 *
 * `api`'s first argument is the organization on screen. The routes that name
 * the organization get it from there, and nowhere else: no organization is
 * kept in a module, so switching organizations cannot send a request, or serve
 * a cached answer, under the one before. Screens call `matcherApiFor(orgId)` —
 * through `useMatcherApi()`, from their scope — the same calls with the
 * organization bound. Both go through `api` at call time, so a spy on `api` is
 * seen by either.
 *
 * A save of the product record fires `PRODUCT_CHANGED_EVENT` with the
 * project's id on the window, the event the Project product kit's page listens
 * for (its `src/api/client.ts`): the page reads the record again.
 */

import { apiRegistry } from '@gears-frontx/react';
import { ConnectorsApiService } from '@constructor-studio/mfe-shared';
import { AssemblyApiService } from '@constructor-studio/project-product-shared/assembly';
import type {
  GearMatchAnswerBody,
  GearMatchDecisionBody,
  StartGearMatchBody,
  StrategyId,
} from '@constructor-studio/project-product-shared/assembly/types';
import type { MatcherSettingsUpdate } from '../model/matcher-settings';
import { GearsMatcherApiService, type ProjectProduct, type SaveProductBody, type ScaffoldBody } from './GearsMatcherApiService';

export type {
  CatalogueGear,
  CompletedProduct,
  GearConfig,
  ProductChange,
  ProjectProduct,
  ScaffoldBody,
  ScaffoldFile,
  ScaffoldResult,
} from './GearsMatcherApiService';

/** The Project product kit's event for a written product record; its page reads the record again. */
export const PRODUCT_CHANGED_EVENT = 'studio:product-changed';

const svc = (): GearsMatcherApiService => apiRegistry.getService(GearsMatcherApiService);
const assembly = (): AssemblyApiService => apiRegistry.getService(AssemblyApiService);
const connectors = (): ConnectorsApiService => apiRegistry.getService(ConnectorsApiService);

/** The organization on screen; null when the shell has not said. */
export type Org = string | null;

/** Every read here asks the server again: a screen reads after a write. */
const FRESH = { staleTime: 0 };

/** For what no write here changes -- the engine's catalogue, read from the
 *  corpus -- one answer serves for a minute, in every realm: the query cache
 *  is the host's, and the Product page asks for the same read. */
const CORPUS = { staleTime: 60_000 };

function productChanged<T>(projectId: string, done: Promise<T>): Promise<T> {
  return done.then((v) => {
    window.dispatchEvent(new CustomEvent(PRODUCT_CHANGED_EVENT, { detail: projectId }));
    return v;
  });
}

export const api = {
  /* ── a project's gear matches and strategy (mfe-shared) ── */

  startGearMatch: (org: Org, projectId: string, body: StartGearMatchBody = {}, strategy?: string) =>
    assembly().startGearMatch(org, projectId, strategy).fetch(body),
  gearMatches: (org: Org, projectId: string, strategy?: string) =>
    assembly().gearMatches({ projectId, strategy, org }).fetch(FRESH),
  gearMatch: (org: Org, projectId: string, matchId = 'latest', strategy?: string) =>
    assembly().gearMatch({ projectId, matchId, strategy, org }).fetch(FRESH),
  gearMatchDiff: (org: Org, projectId: string, matchId: string, base?: string) =>
    assembly().gearMatchDiff({ projectId, matchId, base, org }).fetch(FRESH),
  cancelGearMatch: (org: Org, projectId: string, matchId: string) =>
    assembly().cancelGearMatch(org, projectId, matchId).fetch({}),
  putGearMatchDecision: (org: Org, projectId: string, body: GearMatchDecisionBody) =>
    assembly().putGearMatchDecision(org, projectId).fetch(body),
  putGearMatchAnswer: (org: Org, projectId: string, body: GearMatchAnswerBody) =>
    assembly().putGearMatchAnswer(org, projectId).fetch(body),
  assemblyStrategy: (org: Org, projectId: string) => assembly().assemblyStrategy({ projectId, org }).fetch(FRESH),
  organizationAssemblyStrategy: (_org: Org, organizationId: string) =>
    assembly().organizationAssemblyStrategy({ organizationId }).fetch(FRESH),
  setOrganizationAssemblyStrategy: (_org: Org, organizationId: string, strategy: StrategyId | null) =>
    assembly().setOrganizationAssemblyStrategy(organizationId).fetch({ strategy }),

  /* ── the project's product, the catalogue and the spec plan ── */

  projectProduct: async (org: Org, projectId: string): Promise<ProjectProduct | null> => {
    const r = await svc().projectProduct({ projectId, org }).fetch(FRESH);
    return r.nodes?.[0]?.value ?? null;
  },
  saveProjectProduct: (org: Org, projectId: string, body: SaveProductBody) =>
    productChanged(projectId, svc().saveProjectProduct(org, projectId).fetch(body)),
  completeProduct: (org: Org, gears: string[], config?: ProjectProduct['config']) =>
    svc().completeProduct(org).fetch({ gears, config: config ?? {} }),
  gearboxCatalogue: (org: Org) => svc().gearboxCatalogue({ org }).fetch(CORPUS),
  projectPlan: (org: Org, projectId: string) => svc().projectPlan({ projectId, org }).fetch(FRESH),
  scaffoldGearToRepo: (org: Org, projectId: string, body: ScaffoldBody) => svc().scaffoldGear(org, projectId).fetch(body),

  /* ── the organization's matcher ── */

  gearMatchUsage: (_org: Org, organizationId: string, periodDays: number) =>
    svc().gearMatchUsage({ organizationId, periodDays }).fetch(FRESH),
  matcherSettings: (_org: Org, organizationId: string, strategy = 'gears_matcher') =>
    svc().matcherSettings({ organizationId, strategy }).fetch(FRESH),
  putMatcherSettings: (_org: Org, organizationId: string, strategy: string, body: MatcherSettingsUpdate) =>
    svc().putMatcherSettings(organizationId, strategy).fetch(body),
  /** Connect the service a strategy runs on, for the organization (an `assembly-service` connection). */
  connectStrategyService: (
    _org: Org,
    organizationId: string,
    strategy: string,
    baseUrl: string,
    secret: string,
    label: string
  ) =>
    connectors().createConnection.fetch({
      provider: 'assembly-service',
      label,
      base_url: baseUrl,
      token: secret,
      options: { strategy },
      scope: 'organization',
      owner_tenant_id: organizationId,
    }),
};

type Api = typeof api;
type WithoutOrg<F> = F extends (org: Org, ...rest: infer A) => infer R ? (...rest: A) => R : never;

/** The calls with the organization bound, as a screen makes them. */
export type MatcherApi = { [K in keyof Api]: WithoutOrg<Api[K]> };

/** `api` with `org` bound: every call names that organization, whatever is on screen by the time it runs. */
export function matcherApiFor(org: Org): MatcherApi {
  return Object.fromEntries(
    (Object.keys(api) as (keyof Api)[]).map((k) => [
      k,
      (...rest: unknown[]) => (api[k] as (org: Org, ...a: unknown[]) => unknown)(org, ...rest),
    ])
  ) as MatcherApi;
}
