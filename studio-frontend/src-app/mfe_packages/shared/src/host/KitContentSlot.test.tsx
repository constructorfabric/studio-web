import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { cleanup, render } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import {
  KIT_CONTENT_CHANGED_EVENT,
  KIT_CONTENT_SHOWN_EVENT,
  KitContentSlot,
  useKitContentChanges,
  type KitContentSlotName,
} from './KitContentSlot';

afterEach(() => cleanup());

/** A contribution that shows how many changes it heard at `name`. */
function Heard({ name }: { name: KitContentSlotName }) {
  return <output data-heard={name}>{useKitContentChanges(name)}</output>;
}

const heard = (name: string) => document.querySelector(`[data-heard="${name}"]`)?.textContent;

describe('a screen says what it shows beside an anchor changed', () => {
  it('only on a new revision, and out of its shadow root to the window', async () => {
    const said: unknown[] = [];
    const listen = (event: Event) => said.push((event as CustomEvent).detail);
    window.addEventListener(KIT_CONTENT_CHANGED_EVENT, listen);
    // The screen draws in a shadow root of its own, as a mounted screen does.
    const host = document.createElement('div');
    document.body.append(host);
    const screen = createRoot(host.attachShadow({ mode: 'open' }));
    try {
      await act(() => screen.render(<KitContentSlot name="admin.connections.content" revision={0} />));
      expect(said).toEqual([]);
      await act(() => screen.render(<KitContentSlot name="admin.connections.content" revision={0} />));
      expect(said).toEqual([]);
      await act(() => screen.render(<KitContentSlot name="admin.connections.content" revision={1} />));
      expect(said).toEqual([{ name: 'admin.connections.content' }]);
    } finally {
      window.removeEventListener(KIT_CONTENT_CHANGED_EVENT, listen);
      await act(() => screen.unmount());
      host.remove();
    }
  });

  it('is heard by the contributions of that anchor, and no other', async () => {
    const view = render(
      <>
        <KitContentSlot name="admin.connections.content" revision={0} />
        <Heard name="admin.connections.content" />
        <Heard name="admin.objects.content" />
      </>
    );
    expect(heard('admin.connections.content')).toBe('0');
    view.rerender(
      <>
        <KitContentSlot name="admin.connections.content" revision={1} />
        <Heard name="admin.connections.content" />
        <Heard name="admin.objects.content" />
      </>
    );
    expect(heard('admin.connections.content')).toBe('1');
    expect(heard('admin.objects.content')).toBe('0');
  });
});

describe('where nothing shows at an anchor', () => {
  it('the screen draws its empty line once the host says so, and takes it away when a contribution comes', () => {
    render(<KitContentSlot name="admin.objects.content" empty={<p data-empty>nothing here yet</p>} />);
    const anchor = document.querySelector('[data-kit-content-anchor]') as HTMLElement;
    const told = (count: number) =>
      act(() => {
        anchor.dispatchEvent(new CustomEvent(KIT_CONTENT_SHOWN_EVENT, { detail: { name: 'admin.objects.content', count } }));
      });
    // A screen outside the shell, or before it says: nothing claimed.
    expect(document.querySelector('[data-empty]')).toBeNull();
    told(0);
    expect(document.querySelector('[data-empty]')?.textContent).toBe('nothing here yet');
    told(1);
    expect(document.querySelector('[data-empty]')).toBeNull();
    // Not inside the anchor, where the host draws.
    told(0);
    expect(anchor.querySelector('[data-empty]')).toBeNull();
  });
});
