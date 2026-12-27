import { act, renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { FrontXApp } from '@gears-frontx/react';
import type { ProjectSource } from '@constructor-studio/mfe-shared';

const { writeProjectSources } = vi.hoisted(() => ({ writeProjectSources: vi.fn() }));

vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  writeProjectSources,
}));

import { useShareSaves } from './useShareSaves';

const API: ProjectSource = { connection_id: 'c-1', full_path: 'acme/api', clone_url: 'https://github.com/acme/api.git' };
const WEB: ProjectSource = { ...API, full_path: 'acme/web', clone_url: 'https://github.com/acme/web.git' };
const app = {} as FrontXApp;

beforeEach(() => {
  writeProjectSources.mockReset();
});

describe('a source\'s "Changes"', () => {
  it('writes that entry\'s mode alone, saying Saving… until the write is done', async () => {
    let done: () => void = () => {};
    writeProjectSources.mockImplementation(() => new Promise<void>((resolve) => (done = resolve)));
    const { result } = renderHook(() => useShareSaves('p-1', app));

    act(() => result.current.save('c-1:acme/api', API, 'pull_request'));
    expect(result.current.saves).toEqual({ 'c-1:acme/api': { mode: 'pull_request', failed: false } });
    const [writtenApp, projectId, change] = writeProjectSources.mock.calls[0];
    expect([writtenApp, projectId]).toEqual([app, 'p-1']);
    expect(change([API, WEB])).toEqual([{ ...API, share_mode: 'pull_request' }, WEB]);

    await act(async () => done());
    expect(result.current.saves).toEqual({});
  });

  it('says Not saved when the write fails', async () => {
    writeProjectSources.mockRejectedValue(new Error('refused'));
    const { result } = renderHook(() => useShareSaves('p-1', app));
    await act(async () => result.current.save('c-1:acme/api', API, 'pull_request'));
    expect(result.current.saves).toEqual({ 'c-1:acme/api': { mode: 'pull_request', failed: true } });
  });
});
