/**
 * The strategies a product can be assembled by (ADR-0072, ADR-0074), as the
 * server answers them (`GET /studio-product/v1/project-assembly-strategy`,
 * `…/assembly-strategy`). Pure.
 *
 * Copied from the Project product kit's `src/model/assembly.ts`
 * (kits/project-product/mfe): its Product page offers the same strategies, and
 * a kit's MFE imports nothing of another kit's. Change the two together.
 */

import type { AssemblyStrategy, StrategyId, StrategyKit } from '@constructor-studio/project-product-shared/assembly/types';

// The wire shapes are mfe-shared's (`…/assembly/types`), as the client that reads them is.
export type { AssemblyStrategy, StrategyId, StrategyKit, StrategyUsed } from '@constructor-studio/project-product-shared/assembly/types';

/** The strategy Studio ships whose service is the gears-matcher; every service strategy runs through its pipeline. */
export const SHIPPED_SERVICE: StrategyId = 'gears_matcher';

/** The strategies to offer, from the kits; an older server's answer lists both with no names. */
export function offeredStrategies(a: AssemblyStrategy): StrategyKit[] {
  if (a.strategy_kits) return a.strategy_kits;
  return a.strategies.map((id) => ({
    id,
    name: id,
    description: '',
    kit: id === 'gears_matcher' ? 'gears-matcher' : 'spec-mapping',
    service: id === 'spec_mapping' ? null : 'gears-matcher/v1',
    offered: id === 'spec_mapping' || a.gears_matcher.offered,
  }));
}

/** A strategy's name: Studio's own in the screen's words, an organization's as its kit names it. */
export function strategyName(
  id: string,
  t: (key: string) => string,
  kits: readonly Pick<StrategyKit, 'id' | 'name'>[] = []
): string {
  if (id === 'spec_mapping' || id === 'gears_matcher' || id === 'manual') return t(`strategy_${id}`);
  return kits.find((k) => k.id === id)?.name ?? id;
}
