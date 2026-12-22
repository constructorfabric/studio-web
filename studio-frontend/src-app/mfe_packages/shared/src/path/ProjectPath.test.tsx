import { cleanup, fireEvent, render } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { available } = vi.hoisted(() => ({ available: { value: null as unknown } }));

vi.mock('@gears-frontx/react', async (importOriginal) => {
  const en = (await import('./i18n/en.json')).default as Record<string, string>;
  const fill = (s: string, p?: Record<string, unknown>) => s.replace(/\{(\w+)\}/g, (_, k: string) => String(p?.[k] ?? `{${k}}`));
  return {
    ...(await importOriginal<typeof import('@gears-frontx/react')>()),
    useMfeBridge: () => null,
    useSharedProperty: (id: string) => (id.includes('screens.available') ? available.value : null),
    useScreenTranslations: () => ({ isLoaded: true }),
    // The dictionary under the strip's namespace, as the registry answers it.
    useTranslation: () => ({
      language: 'en',
      t: (key: string, p?: Record<string, unknown>) => {
        const own = key.replace(/^screen\.shared\.project-path:/, '');
        return own in en ? fill(en[own], p) : key;
      },
    }),
  };
});

import type { ShellTab } from '../host/screens';
import { ProjectPath } from './ProjectPath';
import {
  joinStages,
  stageOf as shaped,
  stagesFromDelivery,
  stagesOf,
  withFocus,
  type PathStage,
  type StageShape,
  type StageState,
} from './stages';

/** The stages of a fixture path, in the shapes the kits that bring them would declare. */
const SHAPES: Record<string, StageShape> = {
  sources: { number: 1, tab: 'sources', kit: null },
  documents: { number: 2, tab: 'notes', kit: 'notes-kit' },
  model: { number: 3, tab: 'model', kit: 'graph-kit' },
  findings: { number: 4, tab: 'questions', kit: 'graph-kit' },
  product: { number: 5, tab: 'assembly', kit: 'parts-kit' },
  build: { number: 6, tab: 'shipping', kit: 'ship-kit' },
  images: { number: 7, tab: 'shipping', kit: 'ship-kit' },
  environment: { number: 8, tab: 'shipping', kit: 'ship-kit' },
  deploy: { number: 9, tab: 'shipping', kit: 'ship-kit' },
};
const stageOf = (id: string, state: StageState, cause: string, more: Partial<PathStage> = {}) =>
  shaped(id, SHAPES[id], state, cause, more);

/** The project tabs the shell publishes for those kits: the tab a stage names is found by its name in the model. */
const tab = (route: string, kit: string | null, modelTab: string): ShellTab => ({
  level: 'project',
  route,
  label: route,
  icon: null,
  placement: 'main',
  order: 10,
  kit,
  modelTab,
  entry: 'entry',
});
const TABS: ShellTab[] = [
  tab('/projects/sources', null, 'sources'),
  tab('/projects/notes', 'notes-kit', 'notes'),
  tab('/graph', 'graph-kit', 'model'),
  tab('/questions', 'graph-kit', 'questions'),
  tab('/assembly', 'parts-kit', 'assembly'),
  tab('/shipping', 'ship-kit', 'shipping'),
];
const EVERY_TAB = { routes: TABS.map((t) => t.route), kits: null, tabs: TABS };

afterEach(cleanup);

const whole: PathStage[] = withFocus([
  stageOf('sources', 'done', '1 repository attached, synced.'),
  stageOf('documents', 'done', '10 of 10 documents typed.'),
  stageOf('model', 'done', '10 of 10 documents read, 40 facts.'),
  stageOf('findings', 'done', 'No open findings.'),
  stageOf('product', 'done', '3 gears, resolves, saved as revision 4.'),
  stageOf('build', 'failed', 'Build b-7 failed: the gear api did not build.', {
    object: 'b-7',
    action: { kind: 'open_gear', label: 'Open the gear' },
  }),
  stageOf('images', 'todo', 'Waits for a build that passes.'),
  stageOf('environment', 'blocked', '1 thing is missing before a deploy to dev.'),
  stageOf('deploy', 'todo', 'Waits for the steps before it.'),
]);

const chips = () => [...document.querySelectorAll('[data-stage]')].map((b) => b.getAttribute('data-stage'));

describe('the project path', () => {
  beforeEach(() => {
    available.value = EVERY_TAB;
  });

  it('numbers every stage by its place on the whole path, wherever it is drawn', () => {
    render(<ProjectPath stages={whole} only={['build', 'images', 'environment', 'deploy']} onOpen={vi.fn()} />);
    expect(chips()).toEqual(['build', 'images', 'environment', 'deploy']);
    const build = document.querySelector('[data-stage="build"]');
    expect(build?.getAttribute('data-stage-state')).toBe('failed');
    expect(build?.textContent).toContain('Build');
    expect(document.querySelector('[data-path-progress]')?.textContent).toBe('0 of 4 stages done');
    expect(build?.textContent).toContain('6.');
    // An unmarked stage carries its number in its circle.
    expect(document.querySelector('[data-stage="images"] [data-mark]')?.textContent).toBe('7');
    expect(document.querySelector('[data-path-progress]')?.getAttribute('data-path-progress')).toBe('0/4');
  });

  it('says the cause of the focus under the strip, and of a stage on hover', () => {
    render(<ProjectPath stages={whole} onOpen={vi.fn()} />);
    expect(document.querySelector('[data-focus]')?.getAttribute('data-stage')).toBe('build');
    expect(document.querySelector('[data-stage-detail]')?.getAttribute('data-stage-detail')).toBe('build');
    expect(document.querySelector('[data-stage-detail]')?.textContent).toContain('the gear api did not build');
    fireEvent.mouseEnter(document.querySelector('[data-stage="environment"]')!);
    expect(document.querySelector('[data-stage-detail]')?.textContent).toContain('1 thing is missing');
    expect(document.querySelector('[data-stage="build"]')?.getAttribute('title')).toContain('Build b-7 failed');
  });

  it('opens the tab that holds the evidence, found among the tabs the shell publishes', () => {
    const onOpen = vi.fn();
    render(<ProjectPath stages={whole} onOpen={onOpen} />);
    fireEvent.click(document.querySelector('[data-stage="documents"]')!);
    expect(onOpen).toHaveBeenLastCalledWith('/projects/notes');
    fireEvent.click(document.querySelector('[data-stage="model"]')!);
    expect(onOpen).toHaveBeenLastCalledWith('/graph');
    fireEvent.click(document.querySelector('[data-stage="deploy"]')!);
    expect(onOpen).toHaveBeenLastCalledWith('/shipping');
  });

  it('opens nothing where no kit brings the tab, or before the shell publishes its tabs, and still draws the path', () => {
    const onOpen = vi.fn();
    available.value = { ...EVERY_TAB, tabs: TABS.filter((t) => t.kit !== 'ship-kit') };
    const { unmount } = render(<ProjectPath stages={whole} onOpen={onOpen} />);
    fireEvent.click(document.querySelector('[data-stage="deploy"]')!);
    expect(onOpen).not.toHaveBeenCalled();
    expect(document.querySelector('[data-stage-detail]')?.getAttribute('data-stage-detail')).toBe('deploy');
    unmount();
    available.value = null;
    render(<ProjectPath stages={whole} onOpen={onOpen} />);
    expect(chips()).toHaveLength(9);
    fireEvent.click(document.querySelector('[data-stage="documents"]')!);
    expect(onOpen).not.toHaveBeenCalled();
  });

  it('gives no dead navigation to a tab whose kit is not here', () => {
    available.value = { routes: ['/projects/sources', '/shipping'], kits: ['ship-kit'], tabs: TABS };
    const onOpen = vi.fn();
    render(<ProjectPath stages={whole} onOpen={onOpen} />);
    fireEvent.click(document.querySelector('[data-stage="documents"]')!);
    expect(onOpen).not.toHaveBeenCalled();
    // The click still shows its cause.
    expect(document.querySelector('[data-stage-detail]')?.getAttribute('data-stage-detail')).toBe('documents');
  });

  it('lets the screen keep its own stages as tabs', () => {
    const onOpen = vi.fn();
    const onSelect = vi.fn((s: PathStage) => s.tab === 'shipping');
    render(
      <ProjectPath
        stages={whole}
        only={['build', 'images', 'environment', 'deploy']}
        selected="images"
        onSelect={onSelect}
        tabIdPrefix="release-stage-"
        panelId="panel"
        onOpen={onOpen}
      />
    );
    const images = document.getElementById('release-stage-images');
    expect(images?.getAttribute('role')).toBe('tab');
    expect(images?.getAttribute('aria-selected')).toBe('true');
    expect(images?.getAttribute('aria-controls')).toBe('panel');
    fireEvent.click(document.querySelector('[data-stage="deploy"]')!);
    expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({ id: 'deploy' }));
    expect(onOpen).not.toHaveBeenCalled();
  });

  it('acts on the focus from the line under the strip', () => {
    const onAction = vi.fn(() => true);
    render(<ProjectPath stages={whole} onAction={onAction} onOpen={vi.fn()} />);
    fireEvent.click(document.querySelector('[data-stage-action="open_gear"]')!);
    expect(onAction).toHaveBeenCalledWith(expect.objectContaining({ id: 'build' }));
  });

  it('says the path could not be read rather than nothing', () => {
    render(<ProjectPath stages={[]} onOpen={vi.fn()} />);
    expect(document.querySelector('[data-path-empty]')).toBeTruthy();
  });
});

describe('stages from the delivery path', () => {
  it('reads the delivery path as stages 5-9, in the shapes its caller names, and joins it after other stages', () => {
    const delivery = stagesFromDelivery(
      [
      { id: 'product', state: 'done', reason: 'The product is described (revision 2).' },
      { id: 'build', state: 'active', reason: 'Build b-2 is running.', build_id: 'b-2' },
      { id: 'image', state: 'later', reason: 'Waits for a build that passes.' },
      { id: 'environment', state: 'blocked', reason: 'No environment takes this project yet.' },
      { id: 'running', state: 'later', reason: 'Waits for the steps before it.' },
      ],
      SHAPES
    );
    expect(delivery.map((s) => [s.id, s.number, s.state])).toEqual([
      ['product', 5, 'done'],
      ['build', 6, 'running'],
      ['images', 7, 'todo'],
      ['environment', 8, 'blocked'],
      ['deploy', 9, 'todo'],
    ]);
    expect(delivery[1].object).toBe('b-2');
    expect(delivery[1]).toMatchObject({ tab: 'shipping', kit: 'ship-kit' });
    const path = joinStages([stageOf('sources', 'done', 'ok')], delivery);
    expect(path.map((s) => s.id)).toEqual(['sources', 'product', 'build', 'images', 'environment', 'deploy']);
    expect(path.filter((s) => s.focus).map((s) => s.id)).toEqual(['build']);
  });

  it('marks the first stage to do as current', () => {
    const path = withFocus([stageOf('sources', 'done', ''), stageOf('documents', 'todo', ''), stageOf('model', 'todo', '')]);
    expect(path.map((s) => s.state)).toEqual(['done', 'current', 'todo']);
  });

  it('leaves out a step whose stage the caller names no shape for', () => {
    const steps = [
      { id: 'product', state: 'done', reason: 'Described.' },
      { id: 'build', state: 'active', reason: 'Running.' },
      { id: 'constructor', state: 'done', reason: 'Not a step.' },
    ];
    expect(stagesFromDelivery(steps, { build: SHAPES.build }).map((s) => s.id)).toEqual(['build']);
    expect(stagesFromDelivery(steps, {})).toEqual([]);
    expect(stagesFromDelivery(null, SHAPES)).toEqual([]);
  });

  it('takes the server stages only when it sent some, a stage no kit here knows included', () => {
    expect(stagesOf(undefined)).toBeNull();
    expect(stagesOf([])).toBeNull();
    expect(stagesOf([{ id: 'nonsense' }])).toBeNull();
    expect(stagesOf([stageOf('build', 'done', '')])?.map((s) => s.id)).toEqual(['build']);
    const brought = { id: 'review', number: 10, state: 'todo', cause: '', tab: 'reviews', kit: 'review-kit', focus: false };
    expect(stagesOf([brought])?.map((s) => s.id)).toEqual(['review']);
  });
});

describe('the dictionaries', () => {
  it('say every word in Russian too, with the plural forms Russian needs', async () => {
    const en = (await import('./i18n/en.json')).default as Record<string, string>;
    const ru = (await import('./i18n/ru.json')).default as Record<string, string>;
    const plain = (keys: string[]) => keys.filter((k) => !/_(one|few|many)$/.test(k)).sort();
    expect(plain(Object.keys(ru))).toEqual(plain(Object.keys(en)));
    expect(['progress_one', 'progress_few', 'progress_many'].every((k) => k in ru)).toBe(true);
  });
});

describe('a release older than the code', () => {
  it('says what is up to date, in amber, and words the new release by its commit', () => {
    const stages = withFocus([
      stageOf('build', 'stale', '3 new commits on main since build b1 (c3f4137e).', {
        action: { kind: 'build', label: 'Build a new release (abc1234)', commit: 'abc1234def56' },
      }),
      stageOf('images', 'stale', 'Held.'),
      stageOf('environment', 'done', 'Ready.'),
      stageOf('deploy', 'stale', 'Runs.'),
    ]);
    render(<ProjectPath stages={stages} onAction={() => true} />);
    expect(document.querySelector('[data-path-progress]')?.textContent).toBe('1 of 4 up to date');
    expect(document.querySelector('[data-stage="build"]')?.getAttribute('data-stage-state')).toBe('stale');
    expect(document.querySelector('[data-focus]')?.getAttribute('data-stage')).toBe('build');
    expect(document.querySelector('[data-stage-detail]')?.textContent).toContain('outdated');
    expect(document.querySelector('[data-stage-action]')?.textContent).toBe('Build a new release (abc1234)');
  });

  it('says a state it does not know as sent', () => {
    render(<ProjectPath stages={[{ ...stageOf('build', 'done', 'x'), state: 'brand_new' as never, focus: true }]} />);
    expect(document.querySelector('[data-stage-detail]')?.textContent).toContain('brand_new');
  });

  it('reads an older server\'s stale step as a stale stage', () => {
    expect(stagesFromDelivery([{ id: 'build', state: 'stale', reason: 'r' }], SHAPES)[0].state).toBe('stale');
  });
});
