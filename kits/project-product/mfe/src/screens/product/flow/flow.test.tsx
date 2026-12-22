import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ChildMfeBridge } from '@gears-frontx/react';

const { openScreen, available } = vi.hoisted(() => {
  /** A project tab as the shell publishes it (`AvailableScreens.tabs`). */
  const tab = (route: string, kit: string, modelTab: string) => ({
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
  const tabs = [tab('/product', 'project-product', 'components'), tab('/releases', 'delivery', 'releases')];
  return {
    openScreen: vi.fn(),
    // The Product and Releases tabs, as the shell publishes them where both kits are on.
    available: { value: { routes: tabs.map((t) => t.route), kits: null, tabs } as unknown },
  };
});

vi.mock('../../../i18n', () => ({
  useFlowTranslations: () => ({
    t: Object.assign(
      (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
      { count: (key: string, count: number) => `${key} ${JSON.stringify({ count })}` }
    ),
    loading: false,
  }),
}));

vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  openScreen,
}));

// The shared path strip: its own dictionary, the shell's answer of what is here.
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useMfeBridge: () => null,
  useSharedProperty: (id: string) => (id.includes('screens.available') ? available.value : null),
  useScreenTranslations: () => ({ isLoaded: true }),
  useTranslation: () => ({ language: 'en', t: (key: string) => `path.${key.split(':').pop()}` }),
}));

import { api, type ProductKindAnswer, type ProductPreview, type ProjectProduct } from '../../../api/client';
import { ScopeContext, type Scope } from '../../common';
import { ProductFlow } from './ProductFlow';
import { ProductKindStep } from './ProductKindStep';

const bridge = {} as ChildMfeBridge;
const scope: Scope = {
  projectId: 'p1',
  workspaceId: 'w1',
  orgId: 'o1',
  language: 'en',
  bridge,
  container: { current: null },
};

const PRODUCT: ProjectProduct = { product_id: 'shop', name: 'Shop', gears: ['cf-gears-api-gateway'] };

function wrap(node: React.ReactNode) {
  return render(<ScopeContext.Provider value={scope}>{node}</ScopeContext.Provider>);
}

beforeEach(() => {
  vi.spyOn(api, 'projectProduct').mockResolvedValue(PRODUCT);
  vi.spyOn(api, 'projectConfig').mockResolvedValue({});
  vi.spyOn(api, 'projectTargets').mockRejectedValue(new Error('no targets'));
  vi.spyOn(api, 'productDescription').mockResolvedValue({
    latest: { revision: 2, text: 'product "shop" {\n}\n', author: 'studio', created_at: '2026-11-01T00:00:00Z', sha256: 'x', source: 'studio' },
  });
  vi.spyOn(api, 'listArtifactNodes').mockResolvedValue({ nodes: [] } as never);
  vi.spyOn(api, 'deployments').mockResolvedValue({ items: [], total: 0 });
  // A server before `stages`: its own steps.
  vi.spyOn(api, 'projectPath').mockResolvedValue({
    steps: [
      { id: 'product', state: 'done', reason: 'The product is described (revision 2).' },
      { id: 'build', state: 'next', reason: 'Nothing is built yet.', action: { kind: 'build', label: 'Build' } },
      { id: 'image', state: 'later', reason: 'Waits for a build that passes.' },
      { id: 'environment', state: 'blocked', reason: 'No environment takes this project yet.' },
      { id: 'running', state: 'later', reason: 'Waits for the steps before it.' },
    ],
  });
});

afterEach(() => {
  // Unmount first: a save makes the flow read again, and that effect must not
  // run against the real API once the spies are restored.
  cleanup();
  vi.restoreAllMocks();
  openScreen.mockReset();
});

describe('ProductFlow', () => {
  it('draws the path from Product to Deploy, numbered as on the whole path, and tells the page what it read', async () => {
    const onSteps = vi.fn();
    wrap(<ProductFlow round={0} open={null} onOpen={() => undefined} onSection={() => undefined} onSaved={() => undefined} onSteps={onSteps} />);
    await waitFor(() => expect(document.querySelectorAll('[data-stage]')).toHaveLength(5));
    const chips = [...document.querySelectorAll('[data-stage]')].map((c) => c.getAttribute('data-stage'));
    expect(chips).toEqual(['product', 'build', 'images', 'environment', 'deploy']);
    // Product from the flow: revision 2 does not say its gear, so it is saved again first.
    expect(document.querySelector('[data-stage="product"]')?.getAttribute('data-stage-state')).toBe('current');
    expect(document.querySelector('[data-stage="product"] [data-mark]')?.textContent).toBe('5');
    expect(document.querySelector('[data-stage-detail]')?.textContent).toContain('save it again');
    expect(document.querySelector('[data-stage-action]')?.getAttribute('data-stage-action')).toBe('save_product');
    // The older server's own steps after it, as stages 6-9.
    expect(document.querySelector('[data-stage="environment"]')?.getAttribute('data-stage-state')).toBe('blocked');
    // onSteps fires from its own effect once the steps resolve, which can be after the chips draw.
    await waitFor(() => expect(onSteps).toHaveBeenCalled());
    expect(onSteps.mock.calls[0][0].map((s: { id: string }) => s.id)).toEqual(['configure', 'save', 'build', 'deploy']);
  });

  it("draws the server's stages when it sends them", async () => {
    vi.spyOn(api, 'projectPath').mockResolvedValue({
      stages: [
        { id: 'product', number: 5, state: 'failed', cause: '1 gear, does not resolve (2 errors).', tab: 'product', focus: true },
        { id: 'build', number: 6, state: 'todo', cause: 'Waits for the product.', tab: 'releases', focus: false },
      ],
    });
    wrap(<ProductFlow round={0} open={null} onOpen={() => undefined} onSection={() => undefined} onSaved={() => undefined} />);
    await waitFor(() => expect(document.querySelector('[data-stage="product"]')?.getAttribute('data-stage-state')).toBe('failed'));
    expect(document.querySelectorAll('[data-stage]')).toHaveLength(2);
    expect(document.querySelector('[data-stage-detail]')?.textContent).toContain('does not resolve');
  });

  it('opens its save for Product and Releases for Build', async () => {
    const onOpen = vi.fn();
    wrap(<ProductFlow round={0} open={null} onOpen={onOpen} onSection={() => undefined} onSaved={() => undefined} />);
    await waitFor(() => expect(document.querySelector('[data-stage="product"]')).not.toBeNull());
    fireEvent.click(document.querySelector('[data-stage="product"]')!);
    expect(onOpen).toHaveBeenCalledWith('save');
    fireEvent.click(document.querySelector('[data-stage="build"]')!);
    expect(openScreen).toHaveBeenCalledWith(bridge, '/releases');
  });

  it('opens nothing for Build where no kit brings a Releases tab, and still draws the strip', async () => {
    const shown = available.value;
    available.value = { routes: ['/product'], kits: null, tabs: [] };
    try {
      wrap(<ProductFlow round={0} open={null} onOpen={() => undefined} onSection={() => undefined} onSaved={() => undefined} />);
      await waitFor(() => expect(document.querySelector('[data-stage="build"]')).not.toBeNull());
      fireEvent.click(document.querySelector('[data-stage="build"]')!);
      expect(openScreen).not.toHaveBeenCalled();
    } finally {
      available.value = shown;
    }
  });

  it('says the product unsaved when an older server knows of no description', async () => {
    vi.spyOn(api, 'productDescription').mockResolvedValue({ latest: null } as never);
    vi.spyOn(api, 'projectPath').mockRejectedValue(new Error('older backend'));
    const onSection = vi.fn();
    wrap(<ProductFlow round={0} open={null} onOpen={() => undefined} onSection={onSection} onSaved={() => undefined} />);
    await waitFor(() => expect(document.querySelector('[data-stage="product"]')).not.toBeNull());
    const product = document.querySelector('[data-stage="product"]');
    expect(product?.getAttribute('data-stage-state')).toBe('current');
    expect(document.querySelector('[data-stage-action]')?.getAttribute('data-stage-action')).toBe('save_product');
  });

  it("checks what changes against the kept revision, then saves the next one", async () => {
    const draft = { product_gdl: 'product "shop" {\n  gear "a"\n}\n', ok: true } as ProductPreview;
    const preview = vi.spyOn(api, 'previewProduct').mockResolvedValue(draft);
    const onSaved = vi.fn();
    wrap(<ProductFlow round={0} open="save" onOpen={() => undefined} onSection={() => undefined} onSaved={onSaved} />);
    const check = await screen.findByText('check');
    fireEvent.click(check);
    await waitFor(() => expect(document.querySelector('[data-flow-diff]')).not.toBeNull());
    expect(screen.getByText('lines_change {"count":1}')).toBeTruthy();
    expect(preview.mock.calls[0][2]).toMatchObject({ product_id: 'shop', gears: ['cf-gears-api-gateway'] });
    expect(preview.mock.calls[0][2].write).toBeUndefined();

    fireEvent.click(screen.getByText('save_revision {"revision":"3"}'));
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
    expect(preview.mock.calls[1][2]).toMatchObject({ write: true, base_revision: 2 });
  });
});

describe('ProductKindStep', () => {
  const kinds = [
    { id: 'gear_product', title: 'Full product on gears', what: 'w', builds: 'b' },
    { id: 'gear_service', title: 'Gear service', what: 'w', builds: 'b' },
    { id: 'frontx_app', title: 'FrontX app', what: 'w', builds: 'b' },
    { id: 'source_built', title: 'Built from its own source', what: 'w', builds: 'b' },
  ] as ProductKindAnswer['kinds'];
  const answer = (choice: ProductKindAnswer['choice']): ProductKindAnswer => ({
    proposed: 'gear_product',
    reasons: ['The specs say too little yet to tell.'],
    basis: 'none',
    alternatives: ['gear_service', 'frontx_app', 'source_built'],
    choice,
    decided: !!choice,
    status: choice ? 'Full product on gears, confirmed.' : 'Not decided yet.',
    kinds,
    experimental: true,
  });

  it("shows the server's proposal, open while undecided, and confirms it through the server", async () => {
    vi.spyOn(api, 'productKind').mockResolvedValue(answer(null));
    const put = vi
      .spyOn(api, 'confirmProductKind')
      .mockResolvedValue(answer({ kind: 'gear_product', proposed: 'gear_product', confirmed_at: '2026-11-10T00:00:00Z' }));
    wrap(<ProductKindStep />);
    const confirm = await screen.findByText(/^confirm /);
    expect(document.querySelector('[data-product-kind="undecided"]')).not.toBeNull();
    expect(screen.getByText('The specs say too little yet to tell.')).toBeTruthy();
    fireEvent.click(confirm);
    await waitFor(() => expect(put).toHaveBeenCalledWith('o1', 'p1', 'gear_product'));
    await waitFor(() => expect(document.querySelector('[data-product-kind="gear_product"]')).not.toBeNull());
  });

  it('says why the kind could not be read', async () => {
    vi.spyOn(api, 'productKind').mockRejectedValue(new Error('503 studio-mcp is not running'));
    wrap(<ProductKindStep />);
    expect(await screen.findByText(/kind_read_failed/)).toBeTruthy();
  });
});
