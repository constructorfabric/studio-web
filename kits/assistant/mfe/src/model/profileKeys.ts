/**
 * Which providers "Add a key" offers on the profile (issue #1130): the pure
 * part of the model keys section, lifted out so it is tested.
 */

import type { ModelProvider } from '../api/types';

/** A provider a member may save a model key for, and whether their profile already holds one. */
export interface ProfileKeyChoice {
  name: string;
  /** The private credstore secret the key is saved under. */
  secret_ref: string;
  saved: boolean;
}

/**
 * The providers to offer in "Add a key": those without a profile key first, then those whose key a save would
 * replace, each group in the proxy's own order. A profile key is one listed with scope `profile`.
 */
export function profileKeyChoices(
  providers: readonly ModelProvider[],
  keys: readonly { provider: string; scope: string }[]
): ProfileKeyChoice[] {
  const saved = new Set(keys.filter((k) => k.scope === 'profile').map((k) => k.provider));
  const choices = providers.map((p) => ({ name: p.name, secret_ref: p.secret_ref, saved: saved.has(p.name) }));
  return [...choices.filter((c) => !c.saved), ...choices.filter((c) => c.saved)];
}
