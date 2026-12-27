/**
 * "Show what came out of this source": the hand-off from the frame's Sources
 * to the project tab whose kit claims the `source` moment
 * (`presentation.landing`), whichever realm draws it. The Redux store and the
 * eventBus are each realm's own, and a tab opened from Sources may be a realm
 * that mounts only then; the query cache is the one thing every realm shares
 * (the host's QueryClient). So the hand-off is an entry there, under a key of
 * its own, that the tab reads once on mount and removes. The core writes it
 * and names no kit; the tab that claims the moment reads it.
 */

import { useEffect, useState } from 'react';
import { useQueryCache, type QueryCache } from '@gears-frontx/react';

export interface SourceHandoff {
  /** The repository path of the source (`ProjectSource.full_path`). */
  source: string;
}

/** The hand-off's cache entry for one project; not an endpoint's, so nothing fetches it. */
export function sourceHandoffKey(projectId: string): readonly unknown[] {
  return ['project', 'source-handoff', projectId];
}

function isSourceHandoff(value: unknown): value is SourceHandoff {
  return (
    typeof value === 'object' &&
    value !== null &&
    typeof (value as { source?: unknown }).source === 'string'
  );
}

/** Leaves `source` for the project's tab that claims the `source` moment, before it is opened. */
export function handOffSource(cache: QueryCache, projectId: string, source: string): void {
  cache.set<SourceHandoff>(sourceHandoffKey(projectId), { source });
}

/** The hand-off left for `projectId`, if any, taken out of the cache. */
export function takeSourceHandoff(cache: QueryCache, projectId: string): SourceHandoff | null {
  const key = sourceHandoffKey(projectId);
  const value = cache.get<unknown>(key);
  cache.remove(key);
  return isSourceHandoff(value) ? value : null;
}

/**
 * The hand-off left for `projectId` when the calling component mounted, or
 * null. Read once and removed after the first render, whatever its shape, so
 * the next opening starts from the tab's own state.
 */
export function useSourceHandoff(projectId: string): SourceHandoff | null {
  const cache = useQueryCache();
  // Read in the initializer, removed in an effect: a render React throws away (a mount that suspended,
  // StrictMode's second call) must leave it for the render it keeps.
  const [found] = useState(() => cache.get<unknown>(sourceHandoffKey(projectId)));
  useEffect(() => {
    if (found !== undefined) cache.remove(sourceHandoffKey(projectId));
  }, [cache, found, projectId]);
  return isSourceHandoff(found) ? found : null;
}
