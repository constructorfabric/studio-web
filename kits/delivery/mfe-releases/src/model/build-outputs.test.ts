// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { BuildOutput, OutputDownloadRequest } from '../api/types';
import { actionFor, outputFiles, reasonToSend, requestFor } from './build-outputs';

const output = (o: Partial<BuildOutput>): BuildOutput => ({
  id: 'o1',
  kind: 'build_artifact',
  title: 'dist',
  expired: false,
  draft: false,
  prerelease: false,
  assets: [],
  ...o,
});

const request = (r: Partial<OutputDownloadRequest>): OutputDownloadRequest => ({
  id: 'r1',
  project_id: 'p',
  state: 'pending',
  output_id: 'o1',
  asset: null,
  note: null,
  expires_at: null,
  ...r,
});

describe('build outputs', () => {
  it('lists a CI artifact and each file of a release, and leaves out what cannot be fetched', () => {
    const files = outputFiles([
      output({ id: 'a', title: 'dist', size_in_bytes: 10, branch: 'main' }),
      output({ id: 'gone', expired: true }),
      output({
        id: 'r',
        kind: 'release',
        title: 'v1',
        tag: 'v1',
        assets: [{ id: '7', name: 'app.zip', size: 5, content_type: null, download_count: null }],
      }),
      output({ id: 'd', kind: 'release', draft: true, assets: [{ id: '8', name: 'x', size: 1, content_type: null, download_count: null }] }),
    ]);
    expect(files.map((f) => [f.outputId, f.asset, f.name, f.bytes, f.branch])).toEqual([
      ['a', null, 'dist', 10, 'main'],
      ['r', '7', 'v1 / app.zip', 5, 'v1'],
    ]);
  });

  it("takes the caller's newest request for the same output and file", () => {
    const requests = [
      request({ id: 'new', output_id: 'r', asset: '7', state: 'approved' }),
      request({ id: 'old', output_id: 'r', asset: '7', state: 'served' }),
      request({ id: 'other', output_id: 'r', asset: '8' }),
    ];
    expect(requestFor(requests, { outputId: 'r', asset: '7' })?.id).toBe('new');
    expect(requestFor(requests, { outputId: 'r', asset: null })).toBeNull();
    expect(requestFor([request({ asset: undefined })], { outputId: 'o1', asset: null })?.id).toBe('r1');
  });

  it('offers to ask again once declined or served, to wait while pending and to download once approved', () => {
    expect(actionFor(null)).toBe('ask');
    expect(actionFor(request({ state: 'declined' }))).toBe('ask');
    expect(actionFor(request({ state: 'served' }))).toBe('ask');
    expect(actionFor(request({ state: 'pending' }))).toBe('waiting');
    expect(actionFor(request({ state: 'approved' }))).toBe('download');
  });

  it('sends a reason only when there is one', () => {
    expect(reasonToSend('  ')).toBeUndefined();
    expect(reasonToSend(' to test ')).toBe('to test');
  });
});
