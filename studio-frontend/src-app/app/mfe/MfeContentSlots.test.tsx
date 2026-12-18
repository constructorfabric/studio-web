import { useRef } from 'react';
import { act, render } from '@testing-library/react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { KitContentSlot } from '@constructor-studio/mfe-shared';
import { MfeContentSlots } from './MfeContentSlots';

vi.mock('@/app/layout/KitSlot', () => ({
  KitSlot: ({ slot }: { slot: { name: string } }) => <span>{slot.name} contribution</span>,
}));

it('mounts and releases kit contributions inside a screen shadow root', async () => {
  function Host() {
    const screens = useRef<HTMLDivElement>(null);
    return <div ref={screens} data-testid="screens"><MfeContentSlots screens={screens} /></div>;
  }

  const { getByTestId } = render(<Host />);
  const element = document.createElement('div');
  getByTestId('screens').append(element);
  const shadow = element.attachShadow({ mode: 'open' });
  const screenRoot = createRoot(shadow);

  await act(() => screenRoot.render(<KitContentSlot name="organization.inbox.content" />));
  const anchor = shadow.querySelector('[data-kit-content-anchor]');
  expect(anchor?.textContent).toBe('organization.inbox.content contribution');

  await act(() => screenRoot.unmount());
  expect(anchor?.textContent).toBe('');
  expect(shadow.textContent).toBe('');
});

it("mounts each of the Overview's placements into its own anchor: lead, content and side", async () => {
  function Host() {
    const screens = useRef<HTMLDivElement>(null);
    return <div ref={screens} data-testid="placements"><MfeContentSlots screens={screens} /></div>;
  }

  const { getByTestId } = render(<Host />);
  const element = document.createElement('div');
  getByTestId('placements').append(element);
  const shadow = element.attachShadow({ mode: 'open' });
  const screenRoot = createRoot(shadow);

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
  function Host() {
    const screens = useRef<HTMLDivElement>(null);
    return <div ref={screens} data-testid="projects"><MfeContentSlots screens={screens} /></div>;
  }

  const { getByTestId } = render(<Host />);
  const element = document.createElement('div');
  getByTestId('projects').append(element);
  const shadow = element.attachShadow({ mode: 'open' });
  const screenRoot = createRoot(shadow);

  await act(() => screenRoot.render(<section><KitContentSlot name="workspace.projects.content" /></section>));
  expect(shadow.querySelector('section [data-kit-content-anchor]')?.textContent).toBe('workspace.projects.content contribution');

  await act(() => screenRoot.unmount());
});
