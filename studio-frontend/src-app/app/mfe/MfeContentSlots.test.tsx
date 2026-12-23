import { useEffect, useRef } from 'react';
import { act, render } from '@testing-library/react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { KitContentSlot } from '@constructor-studio/mfe-shared';
import { MfeContentSlots } from './MfeContentSlots';

/** How many contributions the slot says show at each anchor: one, unless a test says otherwise. */
const { shownAt } = vi.hoisted(() => ({ shownAt: new Map<string, number>() }));

vi.mock('@/app/layout/KitSlot', () => ({
  KitSlot: ({ slot, onShown }: { slot: { name: string }; onShown?: (count: number) => void }) => {
    const count = shownAt.get(slot.name) ?? 1;
    useEffect(() => {
      onShown?.(count);
    }, [onShown, count]);
    return count ? <span>{slot.name} contribution</span> : null;
  },
}));

/** A screen's open shadow root inside the shell's screens element, which the slots listen on. */
function mountScreen() {
  function Host() {
    const screens = useRef<HTMLDivElement>(null);
    return <div ref={screens}><MfeContentSlots screens={screens} /></div>;
  }

  const { container } = render(<Host />);
  const element = document.createElement('div');
  (container.firstElementChild as HTMLElement).append(element);
  const shadow = element.attachShadow({ mode: 'open' });
  return { shadow, screenRoot: createRoot(shadow) };
}

it('mounts and releases kit contributions inside a screen shadow root', async () => {
  const { shadow, screenRoot } = mountScreen();

  await act(() => screenRoot.render(<KitContentSlot name="organization.inbox.content" />));
  const anchor = shadow.querySelector('[data-kit-content-anchor]');
  expect(anchor?.textContent).toBe('organization.inbox.content contribution');

  await act(() => screenRoot.unmount());
  expect(anchor?.textContent).toBe('');
  expect(shadow.textContent).toBe('');
});

it("mounts each of the Overview's placements into its own anchor: lead, content and side", async () => {
  const { shadow, screenRoot } = mountScreen();

  await act(() =>
    screenRoot.render(
      <>
        <main>
          <KitContentSlot name="project.overview.lead" />
          <KitContentSlot name="project.overview.content" />
        </main>
        <aside>
          <KitContentSlot name="project.overview.side" />
        </aside>
      </>
    )
  );
  const inMain = [...shadow.querySelectorAll('main [data-kit-content-anchor]')].map((a) => a.textContent);
  const inSide = [...shadow.querySelectorAll('aside [data-kit-content-anchor]')].map((a) => a.textContent);
  expect(inMain).toEqual(['project.overview.lead contribution', 'project.overview.content contribution']);
  expect(inSide).toEqual(['project.overview.side contribution']);

  await act(() => screenRoot.unmount());
});

it("mounts the workspace Projects list's slot into its anchor", async () => {
  const { shadow, screenRoot } = mountScreen();

  await act(() => screenRoot.render(<section><KitContentSlot name="workspace.projects.content" /></section>));
  expect(shadow.querySelector('section [data-kit-content-anchor]')?.textContent).toBe('workspace.projects.content contribution');

  await act(() => screenRoot.unmount());
});

it("mounts the organization's Workspaces list's slot into its anchor, apart from the Inbox's", async () => {
  const { shadow, screenRoot } = mountScreen();

  await act(() =>
    screenRoot.render(
      <>
        <section data-workspaces>
          <KitContentSlot name="organization.workspaces.content" />
        </section>
        <section data-inbox>
          <KitContentSlot name="organization.inbox.content" />
        </section>
      </>
    )
  );
  expect(shadow.querySelector('[data-workspaces] [data-kit-content-anchor]')?.textContent).toBe(
    'organization.workspaces.content contribution'
  );
  expect(shadow.querySelector('[data-inbox] [data-kit-content-anchor]')?.textContent).toBe(
    'organization.inbox.content contribution'
  );

  await act(() => screenRoot.unmount());
});

it("mounts the admin screens' slots into their anchors, where a kit draws its section", async () => {
  const { shadow, screenRoot } = mountScreen();

  await act(() =>
    screenRoot.render(
      <>
        <section data-profile-connections>
          <KitContentSlot name="admin.profile.connections" />
        </section>
        <section data-objects-section>
          <KitContentSlot name="admin.objects.content" />
        </section>
        <section data-connections-content>
          <KitContentSlot name="admin.connections.content" />
        </section>
      </>
    )
  );
  expect(shadow.querySelector('[data-profile-connections] [data-kit-content-anchor]')?.textContent).toBe(
    'admin.profile.connections contribution'
  );
  expect(shadow.querySelector('[data-objects-section] [data-kit-content-anchor]')?.textContent).toBe(
    'admin.objects.content contribution'
  );
  expect(shadow.querySelector('[data-connections-content] [data-kit-content-anchor]')?.textContent).toBe(
    'admin.connections.content contribution'
  );

  await act(() => screenRoot.unmount());
});

it('tells an anchor when nothing shows there, and the screen says so in its own line', async () => {
  const { shadow, screenRoot } = mountScreen();
  shownAt.set('admin.objects.content', 0);
  try {
    await act(() =>
      screenRoot.render(
        <>
          <section data-objects-section>
            <KitContentSlot name="admin.objects.content" empty={<p data-empty>nothing here yet</p>} />
          </section>
          <section data-connections-content>
            <KitContentSlot name="admin.connections.content" empty={<p data-empty>no uses</p>} />
          </section>
        </>
      )
    );
    expect(shadow.querySelector('[data-objects-section] [data-empty]')?.textContent).toBe('nothing here yet');
    // Where a contribution shows, the screen's line stays out.
    expect(shadow.querySelector('[data-connections-content] [data-empty]')).toBeNull();
  } finally {
    shownAt.clear();
    await act(() => screenRoot.unmount());
  }
});
