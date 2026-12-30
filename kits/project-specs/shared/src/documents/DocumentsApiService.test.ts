// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { RestProtocol } from '@gears-frontx/react';
import type { AxiosAdapter, InternalAxiosRequestConfig } from 'axios';
import { IDEMPOTENCY_KEY_HEADER } from '@constructor-studio/mfe-shared';
import { DOCUMENTS_API_BASE_URL, DocumentsApiService, startsQualityRun } from './DocumentsApiService';

/** Another gear's base: the same path under it is not a run of this one. */
const OTHER_GEAR_BASE_URL = '/cf/other-gear/v1';

describe('startsQualityRun', () => {
  const QUALITY = `${DOCUMENTS_API_BASE_URL}/workspaces/w-1/projects/p-1/quality`;

  it('names a quality run of any detector, with or without a query', () => {
    expect(startsQualityRun(`${QUALITY}/purpose`)).toBe(true);
    expect(startsQualityRun(`${QUALITY}/leak?x=1`)).toBe(true);
  });

  it('leaves the other routes alone', () => {
    // Built from the base, not written out: scripts/check-api-usage.mjs reads
    // every literal path as a call.
    expect(startsQualityRun(`${DOCUMENTS_API_BASE_URL}/workspaces/w-1/projects/p-1/documents`)).toBe(false);
    expect(startsQualityRun(`${QUALITY}/purpose/x`)).toBe(false);
    expect(startsQualityRun(`${OTHER_GEAR_BASE_URL}/workspaces/w-1/projects/p-1/quality/leak`)).toBe(
      false
    );
  });
});

/** Records every request it is handed. */
function recordingAdapter() {
  const seen: { method?: string; headers: Record<string, unknown> }[] = [];
  const adapter: AxiosAdapter = async (config: InternalAxiosRequestConfig) => {
    seen.push({ method: config.method, headers: { ...config.headers } });
    const data = config.method === 'post' ? { run_id: 'r-1', status: 'queued' } : { items: [], total: 0 };
    return { data, status: 200, statusText: 'OK', headers: {}, config };
  };
  return { seen, adapter };
}

/** The service's REST protocol, its axios client answered by `adapter`. */
function wired(service: DocumentsApiService, adapter: AxiosAdapter): RestProtocol {
  const rest = (service as unknown as { protocol: (c: typeof RestProtocol) => RestProtocol }).protocol(
    RestProtocol
  );
  (rest as unknown as { client: { defaults: { adapter: AxiosAdapter } } }).client.defaults.adapter = adapter;
  return rest;
}

describe('DocumentsApiService and the key', () => {
  it('sends purpose and leak of one body each its own key, and none on a write that starts no run', async () => {
    const service = new DocumentsApiService();
    const { seen, adapter } = recordingAdapter();
    wired(service, adapter);
    const project = { workspaceId: 'w-1', projectId: 'p-1' };
    const body = { binding_ids: ['b-1'], document_ids: [] };

    await service.analyze({ ...project, detector: 'purpose' }).fetch(body);
    await service.analyze({ ...project, detector: 'leak' }).fetch(body);
    await service.createDocument(project).fetch({ type_key: 'prd', title: 'PRD' });

    const keys = seen.map((r) => r.headers[IDEMPOTENCY_KEY_HEADER]);
    expect(keys[0]).toMatch(/^[0-9a-f-]{36}$/);
    expect(keys[1]).toMatch(/^[0-9a-f-]{36}$/);
    expect(keys[1]).not.toBe(keys[0]);
    expect(keys[2]).toBeUndefined();
  });
});
