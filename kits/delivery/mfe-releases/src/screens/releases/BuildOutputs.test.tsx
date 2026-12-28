import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { BuildOutput, OutputDownloadRequest } from '../../api/types';

const { service, calls } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  calls: [] as { name: string; body?: unknown }[],
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import { BuildOutputs } from './BuildOutputs';
import { ReleasesProvider, type Text } from './parts';

const t = ((key: string, params?: Record<string, unknown>) =>
  params ? `${key} ${JSON.stringify(params)}` : key) as unknown as Text;

const artifact: BuildOutput = {
  id: 'o1',
  kind: 'build_artifact',
  title: 'dist',
  size_in_bytes: 2048,
  expired: false,
  draft: false,
  prerelease: false,
  assets: [],
};

function setUp(guarantees: string[], requests: OutputDownloadRequest[] = []) {
  for (const k of Object.keys(service)) delete service[k];
  calls.length = 0;
  service.edition = { fetch: () => Promise.resolve({ edition: 'glasshouse', guarantees }) };
  service.outputs = () => ({ fetch: () => Promise.resolve({ items: [artifact] }) });
  service.myDownloads = () => ({ fetch: () => Promise.resolve({ items: requests }) });
  service.requestOutputDownload = () => ({
    fetch: (body: unknown) => {
      calls.push({ name: 'request', body });
      return Promise.resolve({});
    },
  });
}

const draw = () =>
  render(
    <ReleasesProvider
      value={{ t, language: 'en', projectId: 'p1', organizationId: 'org', container: { current: null }, bridge: null }}
    >
      <BuildOutputs round={0} />
    </ReleasesProvider>
  );

describe('BuildOutputs', () => {
  beforeEach(() => setUp([]));

  it('draws nothing where downloads of build outputs are not reviewed', async () => {
    const { container } = draw();
    await new Promise((r) => setTimeout(r, 0));
    expect(container.querySelector('[data-build-outputs]')).toBeNull();
  });

  it('asks for a build output with the reason, for the reviewer', async () => {
    setUp(['transfers-reviewed']);
    const { container } = draw();
    await waitFor(() => expect(container.querySelector('[data-build-output="o1"]')).not.toBeNull());
    fireEvent.click(screen.getByText('build_output_request'));
    fireEvent.change(container.querySelector('[data-build-output-reason]')!, { target: { value: ' to test ' } });
    fireEvent.click(screen.getByText('build_output_send'));
    await waitFor(() =>
      expect(calls).toEqual([{ name: 'request', body: { project_id: 'p1', output_id: 'o1', reason: 'to test' } }])
    );
  });

  it("shows the caller's request and offers the download once approved", async () => {
    setUp(['transfers-reviewed'], [
      { id: 'r1', project_id: 'p1', state: 'approved', output_id: 'o1', asset: null, note: null, expires_at: null },
    ]);
    const { container } = draw();
    await waitFor(() => expect(container.querySelector('[data-build-output-state="approved"]')).not.toBeNull());
    expect(container.querySelector('[data-build-output-download]')).not.toBeNull();
    expect(container.querySelector('[data-build-output-ask]')).toBeNull();
  });
});
