/**
 * The keys a person's model calls may go out on (`GET /studio-llm/v1/keys`,
 * issue #1130), in the order the backend tries them: per provider, the
 * profile key, then the personal, workspace and organization AI connections,
 * then the platform's model gateway. The first is the one used when the
 * person chooses none. Never a key's value.
 */

import { useEffect, useState } from 'react';
import { BaseApiService, RestEndpointProtocol, RestProtocol, apiRegistry, type ChildMfeBridge } from '@gears-frontx/react';
import { openScreen } from '@constructor-studio/mfe-shared';

export const LLM_API_BASE_URL = '/cf/studio-llm/v1';

/** `profile` | `personal` | `workspace` | `organization` | `platform`. */
export type ModelKeyScope = 'profile' | 'personal' | 'workspace' | 'organization' | 'platform';

export interface ModelKey {
  /** What a build is sent as `key`: an AI connection's id, or `profile:<provider>`. */
  id: string;
  provider: string;
  scope: ModelKeyScope | string;
  /** The connection's label; for a profile key, the profile secret's name. */
  label: string;
  connection_id?: string | null;
  model?: string | null;
}

export interface ModelKeyList {
  items: ModelKey[];
  total: number;
}

export class ModelKeysApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: LLM_API_BASE_URL }, restProtocol, restEndpoints);
  }

  readonly keys = this.protocol(RestEndpointProtocol).query<ModelKeyList>('/keys');
}

/**
 * The caller's keys, read once: an empty list when they have none, `null`
 * while reading or when the list cannot be read (a backend that predates it:
 * the button then builds as before, with no picker). Needs
 * `ModelKeysApiService` registered in the MFE's `apiRegistry`.
 */
export function useModelKeys(): ModelKey[] | null {
  const [keys, setKeys] = useState<ModelKey[] | null>(null);
  useEffect(() => {
    let live = true;
    let read: Promise<ModelKeyList>;
    try {
      read = apiRegistry.getService(ModelKeysApiService).keys.fetch({ staleTime: 0 });
    } catch {
      return undefined;
    }
    read.then((list) => live && setKeys(list?.items ?? [])).catch(() => undefined);
    return () => {
      live = false;
    };
  }, []);
  return keys;
}

/** The key a build runs on: the chosen one while it is still offered, else the first. */
export function keyInUse(keys: readonly ModelKey[], chosen: string | null | undefined): ModelKey | null {
  return keys.find((k) => k.id === chosen) ?? keys[0] ?? null;
}

/**
 * What to send as the build's `key`: nothing for the default (the first), so a
 * build without a choice asks exactly what it asked before.
 */
export function keyToSend(keys: readonly ModelKey[], chosen: string | null | undefined): string | undefined {
  const used = keyInUse(keys, chosen);
  return used && used !== keys[0] ? used.id : undefined;
}

/** Profile's view that scrolls to the person's model keys and opens "Add a key". */
export const PROFILE_MODEL_KEYS_VIEW = 'model-keys';

/** Open Profile › Model keys, where a person adds a key of their own. */
export function openProfileModelKeys(bridge: ChildMfeBridge | null): void {
  openScreen(bridge, '/profile', PROFILE_MODEL_KEYS_VIEW);
}

/**
 * Whether a build stopped only because the person has no key
 * (`llm_proxy::providers::no_key_message`): the key picker already says so,
 * with a way to add one, so a screen leaves it out rather than say it twice.
 */
export function isNoKeyRefusal(error: string | null | undefined): boolean {
  return !!error && /^No [\w ,.-]+ key for you: add one to your Studio profile/.test(error);
}
