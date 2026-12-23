import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('@gears-frontx/react', async (importOriginal) => {
  const en = (await import('./i18n/en.json')).default as Record<string, string>;
  const fill = (s: string, p?: Record<string, unknown>) => s.replace(/\{(\w+)\}/g, (_, k: string) => String(p?.[k] ?? `{${k}}`));
  return {
    ...(await importOriginal<typeof import('@gears-frontx/react')>()),
    useScreenTranslations: () => ({ isLoaded: true }),
    useTranslation: () => ({
      language: 'en',
      t: (key: string, p?: Record<string, unknown>) => {
        const own = key.replace(/^screen\.shared\.model-key:/, '');
        return own in en ? fill(en[own], p) : key;
      },
    }),
  };
});

import { ModelKeyPicker } from './ModelKeyPicker';
import { isNoKeyRefusal, keyInUse, keyToSend, type ModelKey } from './modelKeys';

afterEach(cleanup);

const KEYS: ModelKey[] = [
  { id: 'profile:anthropic', provider: 'anthropic', scope: 'profile', label: 'anthropic-key', connection_id: null, model: 'claude-sonnet-5-5' },
  { id: 'c-openai', provider: 'openai', scope: 'personal', label: 'My OpenAI', connection_id: 'c-openai', model: 'gpt-4.1-mini' },
  { id: 'c-tf', provider: 'anthropic', scope: 'platform', label: 'Token Factory', connection_id: 'c-tf', model: null },
];

describe('ModelKeyPicker', () => {
  it('shows the key that will be used: the first one by default', () => {
    render(<ModelKeyPicker keys={KEYS} value={null} onChange={() => undefined} />);
    const select = screen.getByRole('combobox', { name: 'Key' }) as HTMLSelectElement;
    expect(select.value).toBe('profile:anthropic');
    expect(select.dataset.modelKeyScope).toBe('profile');
    const options = Array.from(select.options).map((o) => o.textContent);
    expect(options).toEqual([
      'anthropic · your profile · anthropic-key (claude-sonnet-5-5) · default',
      'openai · personal · My OpenAI (gpt-4.1-mini)',
      'anthropic · platform gateway · Token Factory',
    ]);
  });

  it('lets the person pick another key, and picking the first again is the default', () => {
    const onChange = vi.fn();
    const { rerender } = render(<ModelKeyPicker keys={KEYS} value={null} onChange={onChange} />);
    const select = screen.getByRole('combobox', { name: 'Key' }) as HTMLSelectElement;
    fireEvent.change(select, { target: { value: 'c-openai' } });
    expect(onChange).toHaveBeenLastCalledWith('c-openai');
    rerender(<ModelKeyPicker keys={KEYS} value="c-openai" onChange={onChange} />);
    expect(select.value).toBe('c-openai');
    expect(select.dataset.modelKeyProvider).toBe('openai');
    fireEvent.change(select, { target: { value: 'profile:anthropic' } });
    expect(onChange).toHaveBeenLastCalledWith(null);
  });

  it('says there is no key, and draws nothing while the keys are read', () => {
    const { container, rerender } = render(<ModelKeyPicker keys={null} value={null} onChange={() => undefined} />);
    expect(container.innerHTML).toBe('');
    rerender(<ModelKeyPicker keys={[]} value={null} onChange={() => undefined} />);
    expect(screen.getByText('No model key yet')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Add a key' })).toBeNull();
  });

  it('offers "Add a key" beside the note when the screen can open the profile', () => {
    const onAddKey = vi.fn();
    render(<ModelKeyPicker keys={[]} value={null} onChange={() => undefined} onAddKey={onAddKey} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add a key' }));
    expect(onAddKey).toHaveBeenCalledTimes(1);
  });
});

describe('isNoKeyRefusal', () => {
  it("knows the proxy's no-key refusal and nothing else", () => {
    expect(
      isNoKeyRefusal(
        'No anthropic, openai or token-factory key for you: add one to your Studio profile, or connect one (for yourself or this workspace) under Connections.'
      )
    ).toBe(true);
    expect(isNoKeyRefusal('No openai key for you: add one to your Studio profile, or connect one')).toBe(true);
    expect(isNoKeyRefusal('rate limited')).toBe(false);
    expect(isNoKeyRefusal(null)).toBe(false);
  });
});

describe('keyToSend', () => {
  it('sends nothing for the default and the chosen id otherwise', () => {
    expect(keyToSend(KEYS, null)).toBeUndefined();
    expect(keyToSend(KEYS, 'profile:anthropic')).toBeUndefined();
    expect(keyToSend(KEYS, 'c-tf')).toBe('c-tf');
    // A choice no longer offered falls back to the default.
    expect(keyToSend(KEYS, 'gone')).toBeUndefined();
    expect(keyInUse(KEYS, 'gone')?.id).toBe('profile:anthropic');
    expect(keyInUse([], null)).toBeNull();
  });
});
