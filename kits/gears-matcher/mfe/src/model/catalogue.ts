/**
 * The engine's catalogue (`GET /studio-product/v1/gearbox/catalogue`), as far
 * as Gear match reads it: the names it knows each gear by, so a candidate
 * spelled by its crate finds a pick spelled by its engine id, and the other
 * way round. Pure.
 *
 * Copied from the Project product kit's `src/model/product-configurator.ts`
 * (kits/project-product/mfe: `indexCatalogue`, `catalogueNames`, `pickNames`),
 * trimmed to the lookups read here: a kit's MFE imports nothing of another
 * kit's. Change the two together.
 */

import type { CatalogueGear } from '../api/client';

/** The catalogue looked up by engine id and by crate name. */
export interface CatalogueIndex {
  gears: CatalogueGear[];
  find: (name: string) => CatalogueGear | undefined;
  /** The name a pick spells a gear by: its crate, or its engine id when
   *  another gear shares that crate, so the name finds this gear alone. */
  name: (g: CatalogueGear) => string;
}

const isPlugin = (g: CatalogueGear): boolean => (g.implements ?? g.fills ?? null) !== null;

export function indexCatalogue(catalogue: { gears: Record<string, CatalogueGear> } | null | undefined): CatalogueIndex {
  const gears = Object.values(catalogue?.gears ?? {}).sort((a, b) => a.id.localeCompare(b.id));
  const byId = new Map(gears.map((g) => [g.id, g]));
  // A crate can hold several gears (`cf-gears-mini-chat` is mini-chat and its
  // two static plugins): its name means the one that is not a plugin, as the
  // backend's `find` reads it.
  const byCrate = new Map<string, CatalogueGear>();
  for (const g of gears) {
    const c = g.package.crate_name;
    const had = byCrate.get(c);
    if (!had || (isPlugin(had) && !isPlugin(g))) byCrate.set(c, g);
  }
  return {
    gears,
    find: (name) => byId.get(name) ?? byCrate.get(name),
    // The crate when the crate finds this gear, else the engine id.
    name: (g) => (byCrate.get(g.package.crate_name)?.id === g.id ? g.package.crate_name : g.id),
  };
}

/** Every name the catalogue knows a gear by: its engine id, its crate, its pick name. */
export function catalogueNames(index: CatalogueIndex): Set<string> {
  const out = new Set<string>();
  for (const g of index.gears) {
    out.add(g.id);
    if (g.package?.crate_name) out.add(g.package.crate_name);
    out.add(index.name(g));
  }
  return out;
}

/**
 * The product's picks under every name the catalogue knows them by, so a
 * pick spelled by its id answers a candidate spelled by its crate and the
 * other way round. Names the catalogue does not know stay as they are.
 */
export function pickNames(picks: readonly string[], index: CatalogueIndex | null): string[] {
  if (!index) return [...picks];
  const out = new Set(picks);
  for (const p of picks) {
    const g = index.find(p);
    if (g) {
      out.add(g.id);
      if (g.package?.crate_name) out.add(g.package.crate_name);
      out.add(index.name(g));
    }
  }
  return [...out];
}
