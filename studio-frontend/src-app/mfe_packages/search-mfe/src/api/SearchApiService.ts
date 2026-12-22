/**
 * What the kits' searches find (`GET /studio-user/v1/me/search`): the core's
 * search port, which asks every provider whose kit applies to the
 * organization and answers their hits together. Search names no kit: with
 * none that searches, `providers` is empty and the screen finds places only.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type { SearchFound } from '../model/search';

export interface SearchParams {
  organizationId: string;
  /** Fewer than two letters asks no provider: the answer only says which apply. */
  text?: string;
  limit?: number;
}

function searchPath({ organizationId, text, limit }: SearchParams): string {
  const query = new URLSearchParams({ organization_id: organizationId });
  if (text) query.set('text', text);
  if (limit) query.set('limit', String(limit));
  return `/me/search?${query.toString()}`;
}

export class SearchApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    super({ baseURL: '/cf/studio-user/v1' }, restProtocol, new RestEndpointProtocol(restProtocol));
  }

  /** The providers' hits for `text`, within what the caller may read; with no `text`, which providers apply. */
  readonly found = this.protocol(RestEndpointProtocol).queryWith<SearchFound, SearchParams>(searchPath);
}
