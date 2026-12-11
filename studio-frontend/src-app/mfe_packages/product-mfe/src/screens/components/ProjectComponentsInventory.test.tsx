import { createRef } from 'react';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ChildMfeBridge } from '@gears-frontx/react';
import { stubResizeObserver } from '@frontx-test-utils/stubResizeObserver';

// The kit's DataGrid measures its header.
stubResizeObserver();

const { translations, openScreen } = vi.hoisted(() => ({ translations: vi.fn(), openScreen: vi.fn() }));

vi.mock('../../i18n', () => ({ useComponentsTranslations: translations }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  openScreen,
}));

import { api } from '../../api/client';
import type { PlanRow } from '../../api/types';
import { ScopeContext, type Scope } from '../common';
import { ProjectComponentsInventory, inventoryType } from './ProjectComponentsInventory';
import { declareRefusal, detectedProjects, evidenceLines, scaffoldTargetLine } from './registryLines';

const plan = [
  {
    capability: 'billing',
    gap: true,
    unbuilt: false,
    nonfunctional: false,
    candidates: [],
  },
  {
    capability: 'auth',
    gap: false,
    unbuilt: false,
    nonfunctional: false,
    candidates: [
      { name: 'cf-gears-auth', built: 'built', tier: 'platform', kind: 'gear' },
      { name: 'cf-gears-other', built: 'built', tier: 'organization', kind: 'gear' },
    ],
  },
] as unknown as PlanRow[];

function scope(): Scope {
  return {
    projectId: 'p1',
    workspaceId: 'w1',
    orgId: 'o1',
    language: 'en',
    bridge: {} as ChildMfeBridge,
    container: createRef<HTMLDivElement>(),
  };
}

function draw(onOpenProduct?: () => void) {
  return render(
    <ScopeContext.Provider value={scope()}>
      <ProjectComponentsInventory onOpenProduct={onOpenProduct} />
    </ScopeContext.Provider>
  );
}

describe('ProjectComponentsInventory', () => {
  beforeEach(() => {
    translations.mockReturnValue({
      t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
      loading: false,
    });
    vi.spyOn(api, 'projectPlan').mockResolvedValue({ items: plan, total: plan.length });
    vi.spyOn(api, 'projectProduct').mockResolvedValue({ gears: ['cf-gears-other'] });
    vi.spyOn(api, 'projectComponents').mockResolvedValue({ items: [], total: 0, repos: 0 });
    vi.spyOn(api, 'declaredCapabilities').mockResolvedValue({ items: [], total: 0 });
    vi.spyOn(api, 'capabilities').mockResolvedValue({ items: [] });
    vi.spyOn(api, 'conformance').mockRejectedValue(new Error('no code'));
    vi.spyOn(api, 'componentRegistry').mockResolvedValue({ items: [], total: 0 });
    vi.spyOn(api, 'deployments').mockResolvedValue({ items: [], total: 0 });
    vi.spyOn(api, 'projectTargets').mockRejectedValue(new Error('none'));
    vi.spyOn(api, 'gearboxCatalogue').mockRejectedValue(new Error('no engine'));
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    openScreen.mockReset();
  });

  it('lists what the project is made of, says what could not be read, and offers a gear to create', async () => {
    draw();
    await waitFor(() => expect(document.querySelector('[data-inventory-row]')).not.toBeNull());
    expect(document.querySelector('[data-role="create"]')?.textContent).toContain('billing');
    expect(document.querySelector('[data-role="organization"]')?.textContent).toContain('cf-gears-other');
    expect(document.querySelector('[data-inventory-partial]')?.textContent).toContain('partial_code');
    expect(document.querySelector('[data-create-gear]')).not.toBeNull();
  });

  it('filters by whose, and opens the organization catalogue and the product', async () => {
    const onOpenProduct = vi.fn();
    vi.spyOn(api, 'conformance').mockResolvedValue({ components_in_code: ['cf-gears-auth'] } as never);
    draw(onOpenProduct);
    await waitFor(() => expect(document.querySelector('[data-role="platform"]')).not.toBeNull());
    fireEvent.click(screen.getByRole('button', { name: /^whose/ }));
    fireEvent.click(await screen.findByRole('radio', { name: 'Platform · 1' }));
    await waitFor(() => expect(document.querySelectorAll('[data-inventory-row]')).toHaveLength(1));
    expect(document.querySelector('[data-list-grid="project-components"] [data-role="platform"]')).not.toBeNull();
    fireEvent.click(screen.getByText('open_catalogue'));
    expect(openScreen).toHaveBeenCalledWith(expect.anything(), '/components');
    fireEvent.click(screen.getByText('put_into_product'));
    expect(onOpenProduct).toHaveBeenCalledTimes(1);
  });

  it('narrows the list by the search, says when nothing matches, and opens why a row is there under it', async () => {
    draw();
    await waitFor(() => expect(document.querySelector('[data-role="create"]')).not.toBeNull());
    const row = document.querySelector('[data-role="create"]')!.closest('tr');
    fireEvent.click(document.querySelector('[data-role="create"]')!.closest('td')!);
    const why = await waitFor(() => document.querySelector('[data-inventory-detail]'));
    expect(why?.textContent).toContain('billing');
    expect(why?.closest('tr[data-grid-row-detail]')?.previousElementSibling).toBe(row);

    fireEvent.change(screen.getByPlaceholderText('search'), { target: { value: 'other' } });
    await waitFor(() => expect(document.querySelector('[data-role="create"]')).toBeNull());
    expect(document.querySelector('[data-role="organization"]')).not.toBeNull();
    fireEvent.change(screen.getByPlaceholderText('search'), { target: { value: 'nothing like it' } });
    expect(await screen.findByText('no_matches')).toBeTruthy();
    fireEvent.click(screen.getByText('clear_search'));
    await waitFor(() => expect(document.querySelector('[data-role="create"]')).not.toBeNull());
  });

  it('says the project has nothing yet when the plan is empty', async () => {
    vi.spyOn(api, 'projectPlan').mockResolvedValue({ items: [], total: 0 });
    vi.spyOn(api, 'projectProduct').mockResolvedValue({ gears: [] });
    draw();
    expect(await screen.findByText('empty_title')).toBeTruthy();
    expect(screen.getByText('empty_body')).toBeTruthy();
  });

  it('leaves the plan out, and says why, where the Spec mapping kit is not installed', async () => {
    vi.spyOn(api, 'projectPlan').mockRejectedValue({
      response: {
        status: 400,
        data: {
          type: 'failed_precondition',
          context: { violations: [{ type: 'KIT_NOT_INSTALLED', subject: 'spec-mapping', description: 'not installed' }] },
        },
      },
    });
    draw();
    expect(await screen.findByText(/partial_plan_kit/)).toBeTruthy();
    expect(screen.queryByText('retry')).toBeNull();
  });

  it('leaves the plan out the same way where the spec-mapping gear does not run (503)', async () => {
    vi.spyOn(api, 'projectPlan').mockRejectedValue({ response: { status: 503, data: '' } });
    draw();
    expect(await screen.findByText(/partial_plan_kit/)).toBeTruthy();
    expect(screen.queryByText('retry')).toBeNull();
  });

  it('does not wait for the code: the rows show while its conformance is still read', async () => {
    vi.spyOn(api, 'conformance').mockReturnValue(new Promise(() => undefined) as never);
    draw();
    await waitFor(() => expect(document.querySelector('[data-inventory-row]')).not.toBeNull());
    expect(document.querySelector('[data-inventory-partial]')).toBeNull();
  });

  it('says which commit the services were computed by, and computes them again on ↻', async () => {
    const ready = {
      items: [],
      total: 0,
      repos: 1,
      view: {
        status: 'ready',
        computed_at: new Date().toISOString(),
        inputs: [{ source: 'org/repo', commit: 'a68726c6ae5dddccd8777dd1fa482d2ab3e857e3' }],
      },
    };
    const components = vi.spyOn(api, 'projectComponents').mockResolvedValue(ready as never);
    const refresh = vi.spyOn(api, 'refreshProjectComponents').mockResolvedValue({ run_id: 'r1', status: 'queued' });
    draw();
    const strip = await waitFor(() => {
      const el = document.querySelector('[data-inventory-services-view]');
      expect(el).not.toBeNull();
      return el!;
    });
    expect(strip.textContent).toContain('a68726c');
    fireEvent.click(strip.querySelector('[data-derived-view-refresh]')!);
    await waitFor(() => expect(refresh).toHaveBeenCalledWith(expect.anything(), 'p1'));
    // Read again once asked.
    await waitFor(() => expect(components.mock.calls.length).toBeGreaterThanOrEqual(2));
  });

  it('shows the plan read failure with Retry', async () => {
    vi.spyOn(api, 'projectPlan').mockRejectedValue(new Error('down'));
    draw();
    await waitFor(() => expect(screen.getByText('down')).toBeTruthy());
    expect(screen.getByText('retry')).toBeTruthy();
  });
});

describe('the type glyph on a row', () => {
  it('is the Components screens type: services, then the registry kind word for word', () => {
    expect(inventoryType({ role: 'service', kind: 'go' })).toBe('service');
    expect(inventoryType({ role: 'ours', kind: 'plugin' })).toBe('plugin');
    expect(inventoryType({ role: 'platform', kind: 'gear' })).toBe('gear');
    expect(inventoryType({ role: 'could', kind: 'module' })).toBe('other');
  });
});

describe('the registry lines', () => {
  it('orders evidence heaviest first and names the detected projects once', () => {
    expect(
      evidenceLines({
        evidence: [
          { detail: 'a', weight: 1 },
          { detail: 'b', weight: 3 },
        ],
      } as never)
    ).toEqual(['b (+3)', 'a (+1)']);
    expect(
      detectedProjects({
        occurrences: [
          { declared_in: 'detected', project_id: 'p1' },
          { declared_in: 'detected', project_id: 'p1' },
          { declared_in: 'gear.gdl', project_id: 'p2' },
        ],
      } as never)
    ).toEqual(['p1']);
  });

  it('words a refusal and where a scaffold goes', () => {
    expect(declareRefusal(403, 'x')).toMatch(/administrator/);
    expect(declareRefusal(500, 'x')).toBe('x');
    expect(scaffoldTargetLine('project', 'acme/gears')).toBe("Into this project's gear repository acme/gears.");
    expect(scaffoldTargetLine(null, null)).toMatch(/Nowhere to write/);
  });
});
