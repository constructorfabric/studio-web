/**
 * "Show this source's specs": the hand-off from the frame's Sources to the
 * Specs tab, whichever realm draws it. The Redux store and the eventBus are
 * each realm's own, and a Specs tab opened from Sources may be a realm that
 * mounts only then; the query cache is the one thing every realm shares (the
 * host's QueryClient). So the hand-off is an entry there, under a key of its
 * own, that the tab reads once on mount and removes.
 */

import { useEffect, useState } from 'react';
import { useQueryCache, type QueryCache } from '@gears-frontx/react';

export interface SpecsHandoff {
  /** The repository path of the source whose specs to show (`ProjectSource.full_path`). */
  source: string;
}

/** The hand-off's cache entry for one project; not an endpoint's, so nothing fetches it. */
export function specsHandoffKey(projectId: string): readonly unknown[] {
  return ['studio-documents', 'specs-handoff', projectId];
}

function isSpecsHandoff(value: unknown): value is SpecsHandoff {
  return (
    typeof value === 'object' &&
    value !== null &&
    typeof (value as { source?: unknown }).source === 'string'
  );
}

/** Leaves "show `source`'s specs" for the project's Specs tab, before it is opened. */
export function handOffSourceSpecs(cache: QueryCache, projectId: string, source: string): void {
  cache.set<SpecsHandoff>(specsHandoffKey(projectId), { source });
}

/** The hand-off left for `projectId`, if any, taken out of the cache. */
export function takeSpecsHandoff(cache: QueryCache, projectId: string): SpecsHandoff | null {
  const key = specsHandoffKey(projectId);
  const value = cache.get<unknown>(key);
  cache.remove(key);
  return isSpecsHandoff(value) ? value : null;
}

/**
 * The hand-off left for `projectId` when the calling component mounted, or
 * null. Read once and removed after the first render, whatever its shape, so
 * the next opening starts from the tab's own state.
 */
export function useSpecsHandoff(projectId: string): SpecsHandoff | null {
  const cache = useQueryCache();
  // Read in the initializer, removed in an effect: a render React throws away (a mount that suspended,
  // StrictMode's second call) must leave it for the render it keeps.
  const [found] = useState(() => cache.get<unknown>(specsHandoffKey(projectId)));
  useEffect(() => {
    if (found !== undefined) cache.remove(specsHandoffKey(projectId));
  }, [cache, found, projectId]);
  return isSpecsHandoff(found) ? found : null;
}
