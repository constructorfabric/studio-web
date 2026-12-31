// @vitest-environment node
import { describe, expect, it } from 'vitest';
import {
  BaseApiService,
  RestEndpointProtocol,
  RestPlugin,
  RestProtocol,
  type ApiPluginErrorContext,
  type RestRequestContext,
} from '@gears-frontx/react';
import type { AxiosAdapter, InternalAxiosRequestConfig } from 'axios';
import { IDEMPOTENCY_KEY_HEADER, IdempotencyKeyPlugin } from './idempotencyKeyPlugin';

/** A gear of the tests' own: its `POST /sync` starts work, its `GET /nodes` reads. */
const BASE_URL = '/cf/fake-gear/v1';
const startsSync = (url: string) => url.split('?')[0] === `${BASE_URL}/sync`;

interface SyncBody {
  repo: string;
}

class FakeApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    restProtocol.plugins.add(new IdempotencyKeyPlugin(startsSync));
    super({ baseURL: BASE_URL }, restProtocol, restEndpoints);
  }

  readonly sync = this.protocol(RestEndpointProtocol).mutation<{ run_id: string }, SyncBody>('POST', '/sync');

  readonly nodes = this.protocol(RestEndpointProtocol).queryWith<{ items: unknown[] }, { scope: string }>(
    ({ scope }) => `/nodes?${new URLSearchParams({ scope })}`
  );
}

const request = (
  method: RestRequestContext['method'],
  url: string,
  body?: unknown,
  headers: Record<string, string> = {}
) => ({ method, url, body, headers }) as RestRequestContext;

const SYNC_URL = `${BASE_URL}/sync`;

describe('IdempotencyKeyPlugin', () => {
  const plugin = new IdempotencyKeyPlugin(startsSync);

  it('gives every new body that starts work a key of its own', () => {
    const first = plugin.onRequest(request('POST', SYNC_URL, { repo: 'a' }));
    const second = plugin.onRequest(request('POST', SYNC_URL, { repo: 'a' }));
    expect(first.headers[IDEMPOTENCY_KEY_HEADER]).toMatch(/^[0-9a-f-]{36}$/);
    expect(second.headers[IDEMPOTENCY_KEY_HEADER]).not.toBe(first.headers[IDEMPOTENCY_KEY_HEADER]);
  });

  it('gives the same body object the same key, so a resend is the same intent', () => {
    const body = { repo: 'a' };
    const first = plugin.onRequest(request('POST', SYNC_URL, body));
    const again = plugin.onRequest(request('POST', SYNC_URL, body));
    expect(again.headers[IDEMPOTENCY_KEY_HEADER]).toBe(first.headers[IDEMPOTENCY_KEY_HEADER]);
  });

  it('gives one body sent to two URLs two keys: the server remembers a key per tenant, not per route', () => {
    const body = { repo: 'a' };
    const first = plugin.onRequest(request('POST', SYNC_URL, body));
    const other = plugin.onRequest(request('POST', `${SYNC_URL}?again=1`, body));
    expect(other.headers[IDEMPOTENCY_KEY_HEADER]).not.toBe(first.headers[IDEMPOTENCY_KEY_HEADER]);
  });

  it('keeps a key the caller already chose', () => {
    const out = plugin.onRequest(request('POST', SYNC_URL, {}, { [IDEMPOTENCY_KEY_HEADER]: 'k-1' }));
    expect(out.headers[IDEMPOTENCY_KEY_HEADER]).toBe('k-1');
  });

  it('leaves reads and other paths alone', () => {
    expect(plugin.onRequest(request('GET', SYNC_URL)).headers).toEqual({});
    expect(plugin.onRequest(request('POST', `${BASE_URL}/nodes`, {})).headers).toEqual({});
    expect(plugin.onRequest(request('POST', '/cf/other-gear/v1/sync', {})).headers).toEqual({});
  });
});

/** Records every request it is handed; the first `fail` of them are lost. */
function recordingAdapter(fail = 0) {
  const seen: { method?: string; headers: Record<string, unknown> }[] = [];
  const adapter: AxiosAdapter = async (config: InternalAxiosRequestConfig) => {
    seen.push({ method: config.method, headers: { ...config.headers } });
    if (seen.length <= fail) throw new Error('lost on the way');
    const data = config.method === 'post' ? { run_id: 'r-1', status: 'queued' } : { items: [], total: 0 };
    return { data, status: 200, statusText: 'OK', headers: {}, config };
  };
  return { seen, adapter };
}

/** The service's REST protocol, its axios client answered by `adapter`. */
function wired(service: FakeApiService, adapter: AxiosAdapter): RestProtocol {
  const rest = (service as unknown as { protocol: (c: typeof RestProtocol) => RestProtocol }).protocol(
    RestProtocol
  );
  (rest as unknown as { client: { defaults: { adapter: AxiosAdapter } } }).client.defaults.adapter = adapter;
  return rest;
}

const BODY: SyncBody = { repo: 'o/r' };

describe('a service with the plugin, and the key', () => {
  it('sends a key on POST /sync and none on the nodes read', async () => {
    const service = new FakeApiService();
    const { seen, adapter } = recordingAdapter();
    wired(service, adapter);

    await service.sync.fetch(BODY);
    await service.nodes({ scope: 'p-1' }).fetch({ staleTime: 0 });

    expect(seen.map((r) => r.method)).toEqual(['post', 'get']);
    expect(seen[0].headers[IDEMPOTENCY_KEY_HEADER]).toMatch(/^[0-9a-f-]{36}$/);
    expect(seen[1].headers[IDEMPOTENCY_KEY_HEADER]).toBeUndefined();
  });

  it('keeps the key on a plugin retry, which rebuilds the request before the plugins', async () => {
    class RetryOnce extends RestPlugin {
      async onError(context: ApiPluginErrorContext) {
        return context.retryCount === 0 ? context.retry() : context.error;
      }
    }
    const service = new FakeApiService();
    const { seen, adapter } = recordingAdapter(1);
    wired(service, adapter).plugins.add(new RetryOnce());

    await service.sync.fetch(BODY);

    expect(seen).toHaveLength(2);
    expect(seen[1].headers[IDEMPOTENCY_KEY_HEADER]).toBe(seen[0].headers[IDEMPOTENCY_KEY_HEADER]);
  });
});
