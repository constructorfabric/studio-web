/**
 * What the profile's model keys read and write (issue #1130): the caller's
 * keys and the providers a key may be kept for (`studio-llm`), and the
 * person's own credstore secret a profile key is saved under. Each route
 * names its gear behind the gateway prefix.
 */

import { BaseApiService, RestEndpointProtocol, RestPlugin, RestProtocol, type RestRequestContext } from '@gears-frontx/react';
import type { ModelKeyList } from '@constructor-studio/assistant-shared';
import type { ModelProviderList, PrivateSecretWrite } from './types';

const e = encodeURIComponent;

/**
 * `If-Match: *` on a credstore overwrite or delete: the gear's explicit
 * unconditional write (a delete without it is refused). A plugin because the
 * mutation descriptor takes no headers.
 */
export class UnconditionalSecretWritePlugin extends RestPlugin {
  onRequest(context: RestRequestContext): RestRequestContext {
    if ((context.method !== 'PUT' && context.method !== 'DELETE') || !context.url.includes('/credstore/v1/secrets/')) {
      return context;
    }
    return { ...context, headers: { ...context.headers, 'If-Match': '*' } };
  }
}

export class ProfileKeysApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    restProtocol.plugins.add(new UnconditionalSecretWritePlugin());
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: '/cf' }, restProtocol, restEndpoints);
  }

  private get rest() {
    return this.protocol(RestEndpointProtocol);
  }

  /** The caller's keys, in the order the proxy tries them; the profile ones are this section's. */
  readonly keys = this.protocol(RestEndpointProtocol).query<ModelKeyList>('/studio-llm/v1/keys');

  /** The providers a member may keep a profile key for, and the secret each is saved under. */
  readonly providers = this.protocol(RestEndpointProtocol).query<ModelProviderList>('/studio-llm/v1/providers');

  /** A new profile key: the person's own secret. */
  readonly createSecret = this.protocol(RestEndpointProtocol).mutation<unknown, PrivateSecretWrite & { reference: string }>(
    'POST',
    '/credstore/v1/secrets'
  );

  /** Unconditional overwrite (`If-Match: *`, see the plugin above). */
  rotateSecret(reference: string) {
    return this.rest.mutation<unknown, PrivateSecretWrite>('PUT', `/credstore/v1/secrets/${e(reference)}`);
  }

  /** Unconditional (`If-Match: *`, see the plugin above). */
  deleteSecret(reference: string) {
    return this.rest.mutation<unknown, void>('DELETE', `/credstore/v1/secrets/${e(reference)}`);
  }
}
