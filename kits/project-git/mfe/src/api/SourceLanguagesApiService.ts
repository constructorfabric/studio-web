/**
 * The languages of a project's repositories, counted by artifact-ingest at the
 * commit each source's last sync read
 * (`GET /studio-artifact-ingest/v1/sources/languages`).
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import type { SourceLanguagesList } from '../model/languages';

export class SourceLanguagesApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 60000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: '/cf/studio-artifact-ingest/v1' }, restProtocol, restEndpoints);
  }

  readonly languages = this.protocol(RestEndpointProtocol).queryWith<SourceLanguagesList, { projectId: string }>(
    ({ projectId }) => `/sources/languages?${new URLSearchParams({ project_id: projectId })}`
  );
}
