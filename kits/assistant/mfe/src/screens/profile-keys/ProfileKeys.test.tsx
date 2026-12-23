import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { service, calls } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  calls: [] as { what: string; arg?: unknown; body?: unknown }[],
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
}));
vi.mock('../../i18n', () => ({
  useProfileKeysTranslations: () => ({ t: (key: string) => key, loading: false }),
}));

import { ProfileKeys } from './ProfileKeys';

/** A read: `.fetch()` answers `value`. */
const read = (what: string, value: unknown) => ({
  fetch: () => {
    calls.push({ what });
    return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
  },
});

/** A mutation property: `.fetch(body)`. */
const mutate = (what: string) => ({
  fetch: (body: unknown) => {
    calls.push({ what, body });
    return Promise.resolve({});
  },
});

/** A mutation factory taking path params. */
const write = (what: string) =>
  (...arg: unknown[]) => ({
    fetch: (body: unknown) => {
      calls.push({ what, arg, body });
      return Promise.resolve({});
    },
  });

function serve(over: Record<string, unknown> = {}) {
  for (const key of Object.keys(service)) delete service[key];
  Object.assign(service, {
    keys: read('keys', {
      items: [
        { id: 'profile:anthropic', provider: 'anthropic', scope: 'profile', label: 'anthropic-key', connection_id: null, model: 'claude-sonnet-5-5' },
        { id: 'c9', provider: 'openai', scope: 'personal', label: 'My OpenAI', connection_id: 'c9', model: 'gpt-4.1-mini' },
      ],
      total: 2,
    }),
    providers: read('providers', {
      items: [
        { name: 'anthropic', secret_ref: 'anthropic-key', chat_model: 'claude-sonnet-5-5' },
        { name: 'openai', secret_ref: 'openai-key', chat_model: 'gpt-4.1-mini' },
      ],
      total: 2,
    }),
    createSecret: mutate('createSecret'),
    rotateSecret: write('rotateSecret'),
    deleteSecret: write('deleteSecret'),
    ...over,
  });
}

beforeEach(() => {
  calls.length = 0;
  serve();
});

afterEach(() => cleanup());

describe('the profile’s model keys', () => {
  it('shows a model key kept in the profile, never its value, and removes it', async () => {
    render(<ProfileKeys />);
    const row = await waitFor(() => {
      const el = document.querySelector('[data-profile-key="anthropic"]');
      if (!el) throw new Error('none');
      return el as HTMLElement;
    });
    expect(within(row).getByText('key_saved')).toBeTruthy();
    expect(within(row).getByText('anthropic-key')).toBeTruthy();
    // Only profile keys: a connection is listed with the connections.
    expect(document.querySelector('[data-profile-key="openai"]')).toBeNull();
    fireEvent.click(within(row).getByText('remove'));
    await waitFor(() => expect(calls.some((c) => c.what === 'deleteSecret')).toBe(true));
    expect(calls.find((c) => c.what === 'deleteSecret')?.arg).toEqual(['anthropic-key']);
  });

  it('adds a model key as a private secret, a provider without one first, and reads the list again', async () => {
    render(<ProfileKeys />);
    fireEvent.click(await screen.findByText('key_add'));
    const form = document.querySelector('[data-profile-key-add]') as HTMLElement;
    const select = within(form).getByLabelText('key_provider') as HTMLSelectElement;
    // openai has no profile key: offered first; anthropic's would be replaced.
    expect(select.value).toBe('openai');
    expect(within(form).getByText('key_provider_saved')).toBeTruthy();
    const input = within(form).getByLabelText('key_value') as HTMLInputElement;
    expect(input.type).toBe('password');
    const listed = calls.filter((c) => c.what === 'keys').length;
    fireEvent.change(input, { target: { value: ' sk-new ' } });
    fireEvent.click(within(form).getByText('save'));
    await waitFor(() => expect(calls.some((c) => c.what === 'createSecret')).toBe(true));
    expect(calls.find((c) => c.what === 'createSecret')?.body).toEqual({
      reference: 'openai-key',
      value: 'sk-new',
      sharing: 'private',
    });
    await waitFor(() => expect(calls.filter((c) => c.what === 'keys').length).toBeGreaterThan(listed));
    // The value is never shown back.
    expect(document.body.textContent).not.toContain('sk-new');
    expect(document.querySelector('[data-profile-key-add]')).toBeNull();
  });

  it('replaces a saved profile key with an unconditional private overwrite', async () => {
    render(<ProfileKeys />);
    fireEvent.click(await screen.findByText('key_add'));
    const form = document.querySelector('[data-profile-key-add]') as HTMLElement;
    fireEvent.change(within(form).getByLabelText('key_provider'), { target: { value: 'anthropic' } });
    fireEvent.change(within(form).getByLabelText('key_value'), { target: { value: 'sk-ant-2' } });
    fireEvent.click(within(form).getByText('key_replace'));
    await waitFor(() => expect(calls.some((c) => c.what === 'rotateSecret')).toBe(true));
    const put = calls.find((c) => c.what === 'rotateSecret');
    expect(put?.arg).toEqual(['anthropic-key']);
    expect(put?.body).toEqual({ value: 'sk-ant-2', sharing: 'private' });
    expect(calls.some((c) => c.what === 'createSecret')).toBe(false);
  });

  it('draws nothing where neither a key nor a provider is there, or the list cannot be read', async () => {
    serve({ keys: read('keys', new Error('404')), providers: read('providers', { items: [], total: 0 }) });
    render(<ProfileKeys />);
    await waitFor(() => expect(calls.some((c) => c.what === 'keys')).toBe(true));
    await waitFor(() => expect(calls.some((c) => c.what === 'providers')).toBe(true));
    expect(document.querySelector('[data-profile-keys-root]')).toBeTruthy();
    expect(document.querySelector('[data-profile-keys]')).toBeNull();
  });
});
