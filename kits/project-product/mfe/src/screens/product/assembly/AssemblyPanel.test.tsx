import { cleanup, fireEvent, render, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createRef } from 'react';
import type { ChildMfeBridge } from '@gears-frontx/react';

vi.mock('../../../i18n', () => ({
  useAssemblyTranslations: () => ({
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
    loading: false,
  }),
}));

import { api } from '../../../api/client';
import type { AssemblyStrategy } from '../../../model/assembly';
import type { GearMatch } from '@constructor-studio/project-product-shared/assembly/types';
import { ScopeContext, type Scope } from '../../common';
import { AssemblyPanel } from './AssemblyPanel';

const scope: Scope = {
  projectId: 'p1',
  workspaceId: 'w1',
  orgId: 'o1',
  language: 'en',
  bridge: {} as ChildMfeBridge,
  container: createRef<HTMLDivElement>(),
};

const strategy = (extra: Partial<AssemblyStrategy> = {}): AssemblyStrategy => ({
  organization_id: 'o1',
  project_id: 'p1',
  strategy: 'spec_mapping',
  chosen: 'spec_mapping',
  source: 'studio',
  gears_matcher: { kit_installed: true, configured: true, offered: true },
  strategies: ['spec_mapping', 'gears_matcher'],
  settable: true,
  may_set_default: false,
  ...extra,
});

const MATCH: GearMatch = {
  summary: { match_id: 'm1', state: 'succeeded', requested_by: 'u', created_at: '2026-11-18T10:00:00Z' },
  project_id: 'p1',
  product: 'todo-app',
  documents: [],
  questions: [],
  requirements: [
    {
      requirement_id: 'cpt-x-fr-sign-in',
      kind: 'fr',
      coverage: 'covered',
      low_confidence: false,
      extracted: false,
      reason: '',
      gear_provides: '',
      remaining_work: '',
      action: 'propose',
      candidates: [
        {
          gear_id: 'gears-rust/authn-resolver',
          pick: 'authn-resolver',
          verdict: 'covered',
          role: 'chosen',
          evidence: '',
          covers: '',
          missing: '',
          rationale: '',
          proposed: true,
        },
      ],
    },
  ],
};

const found = (selector: string) =>
  waitFor(() => {
    const el = document.querySelector(selector);
    if (!el) throw new Error(`not drawn: ${selector}`);
    return el as HTMLElement;
  });

function draw() {
  const changed = vi.fn();
  render(
    <ScopeContext.Provider value={scope}>
      <AssemblyPanel round={0} onChanged={changed} />
    </ScopeContext.Provider>
  );
  return changed;
}

describe('AssemblyPanel', () => {
  beforeEach(() => {
    vi.spyOn(api, 'projectProduct').mockResolvedValue({ product_id: 'todo-app', gears: ['api-gateway'] });
    vi.spyOn(api, 'gearboxCatalogue').mockRejectedValue(new Error('no corpus'));
    // The check after taking a set: answered, nothing read from it here.
    vi.spyOn(api, 'previewProduct').mockResolvedValue({} as never);
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('shows the strategy used and where it comes from, and why it falls back', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(
      strategy({
        chosen: 'gears_matcher',
        source: 'organization',
        organization_default: 'gears_matcher',
        fallback: { code: 'KIT_NOT_INSTALLED', reason: 'not installed' },
        gears_matcher: { kit_installed: false, configured: true, offered: false },
      })
    );
    draw();
    expect((await found('[data-product-assembly-effective]')).getAttribute('data-product-assembly-effective')).toBe('spec_mapping');
    expect(document.querySelector('[data-product-assembly-source="organization"]')).toBeTruthy();
    expect(document.querySelector('[data-product-assembly-fallback="KIT_NOT_INSTALLED"]')).toBeTruthy();
    // The matcher is shown, not offered.
    expect((document.querySelector('[data-product-assembly-choice="gears_matcher"]') as HTMLButtonElement).disabled).toBe(true);
  });

  it('says under the choice why the matcher is not offered, when nothing falls back', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(
      strategy({ gears_matcher: { kit_installed: false, configured: true, offered: false } })
    );
    draw();
    const line = await found('[data-product-assembly-unavailable]');
    expect(line.getAttribute('data-product-assembly-unavailable')).toBe('kit_not_installed');
    expect(line.textContent).toContain('unavailable_kit_not_installed');
    expect((document.querySelector('[data-product-assembly-choice="gears_matcher"]') as HTMLButtonElement).disabled).toBe(true);
  });

  it('keeps the project choice', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(strategy());
    const set = vi
      .spyOn(api, 'setAssemblyStrategy')
      .mockResolvedValue(strategy({ strategy: 'gears_matcher', chosen: 'gears_matcher', source: 'project', project: 'gears_matcher' }));
    draw();
    fireEvent.click(await found('[data-product-assembly-choice="gears_matcher"]'));
    await waitFor(() => expect(set).toHaveBeenCalledWith('o1', 'p1', 'gears_matcher'));
    await found('[data-product-assembly-effective="gears_matcher"]');
    // No second item for the organization's default: its strategy is marked,
    // and picking it follows the default.
    expect(document.querySelector('[data-product-assembly-choice="default"]')).toBeNull();
    const specMapping = document.querySelector('[data-product-assembly-choice="spec_mapping"]')!;
    expect(specMapping.textContent).toContain('choice_default_mark');
    fireEvent.click(specMapping);
    await waitFor(() => expect(set).toHaveBeenCalledWith('o1', 'p1', null));
  });

  it('proposes from the spec plan and adds only what the person confirms', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(strategy());
    vi.spyOn(api, 'projectPlan').mockResolvedValue({
      items: [
        {
          capability: 'auth',
          gap: false,
          unbuilt: false,
          candidates: [{ name: 'authn-resolver', kind: 'gear', step: 'contract', score: 1, why: [], built: 'built', composable: 'runs' }],
        },
      ],
      total: 1,
    });
    const complete = vi
      .spyOn(api, 'completeProduct')
      .mockResolvedValue({ gears: ['api-gateway', 'authn-resolver', 'tenant-resolver'], changes: [
        { gear: 'tenant-resolver', added: true, reason: 'needed' },
        { gear: 'authn-resolver', added: false, reason: 'needs configuration', needs: ['issuer'] },
      ], config: {} });
    const save = vi.spyOn(api, 'saveProjectProduct').mockResolvedValue({} as never);
    const changed = draw();
    fireEvent.click(await found('[data-product-assembly-propose]'));
    await found('[data-product-assembly-proposal="authn-resolver"]');
    expect(complete).toHaveBeenCalledWith('o1', ['api-gateway', 'authn-resolver'], {});
    expect(save).not.toHaveBeenCalled();
    // What the completion changed is said with its reason; a gear still wanting settings is flagged.
    expect(document.querySelector('[data-product-assembly-change="tenant-resolver"]')).toBeTruthy();
    expect(document.querySelector('[data-product-assembly-needs="authn-resolver"]')).toBeTruthy();
    fireEvent.click(document.querySelector('[data-product-assembly-confirm]')!);
    await waitFor(() => expect(changed).toHaveBeenCalled());
    expect(save.mock.calls[0][2]).toMatchObject({ product_id: 'todo-app', gears: ['api-gateway', 'authn-resolver', 'tenant-resolver'] });
    // The engine checks the set as it now is.
    await waitFor(() => expect(api.previewProduct).toHaveBeenCalledWith('o1', 'p1', expect.objectContaining({ gears: ['api-gateway', 'authn-resolver', 'tenant-resolver'] })));
  });

  it('assembles from scratch: proposes even what the product has, says what leaves, and replaces the set', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(strategy());
    // The product has authn-resolver for `auth` and a gear picked by hand.
    vi.spyOn(api, 'projectProduct').mockResolvedValue({
      product_id: 'todo-app',
      gears: ['authn-resolver', 'hand-picked'],
      config: { 'authn-resolver': { issuer: 'x' }, 'hand-picked': { a: 1 } },
    });
    const plan = vi.spyOn(api, 'projectPlan').mockResolvedValue({
      items: [
        {
          capability: 'auth',
          gap: false,
          unbuilt: false,
          candidates: [{ name: 'authn-resolver', kind: 'gear', step: 'contract', score: 1, why: [], built: 'built', composable: 'runs' }],
        },
      ],
      total: 1,
    });
    const complete = vi.spyOn(api, 'completeProduct').mockResolvedValue({
      gears: ['authn-resolver', 'tenant-resolver'],
      changes: [{ gear: 'tenant-resolver', added: true, reason: 'needed' }],
      config: { 'authn-resolver': { issuer: 'x' } },
    });
    const save = vi.spyOn(api, 'saveProjectProduct').mockResolvedValue({} as never);
    const changed = draw();
    // Adding finds nothing: the product already answers `auth`.
    fireEvent.click(await found('[data-product-assembly-propose]'));
    await waitFor(() => expect(document.body.textContent).toContain('nothing_to_propose'));
    fireEvent.click(document.querySelector('[data-product-assembly-propose-fresh]')!);
    await found('[data-product-assembly-pending="fresh"]');
    expect(plan).toHaveBeenCalledTimes(2);
    // The saved gears are no base, and only the staying gear's settings go along.
    expect(complete).toHaveBeenCalledWith('o1', ['authn-resolver'], { 'authn-resolver': { issuer: 'x' } });
    expect(document.querySelector('[data-product-assembly-kept="authn-resolver"]')).toBeTruthy();
    expect(document.querySelector('[data-product-assembly-removed="hand-picked"]')).toBeTruthy();
    expect(save).not.toHaveBeenCalled();
    fireEvent.click(document.querySelector('[data-product-assembly-confirm]')!);
    await waitFor(() => expect(changed).toHaveBeenCalled());
    expect(save.mock.calls[0][2]).toEqual({
      product_id: 'todo-app',
      gears: ['authn-resolver', 'tenant-resolver'],
      config: { 'authn-resolver': { issuer: 'x' } },
    });
  });

  it('compares the strategies from scratch beside the product now, and uses one', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(strategy());
    vi.spyOn(api, 'projectPlan').mockResolvedValue({
      items: [
        {
          capability: 'auth',
          gap: false,
          unbuilt: false,
          candidates: [{ name: 'tenant-resolver', kind: 'gear', step: 'contract', score: 1, why: [], built: 'built', composable: 'runs' }],
        },
      ],
      total: 1,
    });
    vi.spyOn(api, 'gearMatches').mockResolvedValue({ items: [MATCH.summary], total: 1 } as never);
    vi.spyOn(api, 'gearMatch').mockResolvedValue(MATCH);
    // The engine keeps what it is given: the spec plan's gear, or the match's.
    vi.spyOn(api, 'completeProduct').mockImplementation(async (_org, gears) => ({ gears: [...gears], changes: [], config: {} }));
    draw();
    fireEvent.click(await found('[data-product-assembly-compare]'));
    await found('[data-product-assembly-comparison]');
    const rows = [...document.querySelectorAll('[data-compare-row]')].map((r) => [r.getAttribute('data-compare-row'), r.textContent]);
    // Now: api-gateway. Spec mapping: tenant-resolver. Gears matcher: authn-resolver. Every row differs.
    expect(rows).toEqual([
      ['api-gateway', 'api-gateway●––'],
      ['authn-resolver', 'authn-resolver––●'],
      ['tenant-resolver', 'tenant-resolver–●–'],
    ]);
    fireEvent.click(document.querySelector('[data-product-assembly-use="gears_matcher"]')!);
    const pending = await found('[data-product-assembly-pending="fresh"]');
    expect(pending.querySelector('[data-product-assembly-proposal="authn-resolver"]')).toBeTruthy();
    expect(pending.querySelector('[data-product-assembly-removed="api-gateway"]')).toBeTruthy();
  });

  it('compares a strategy with only weak candidates from those, and says so', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(strategy());
    vi.spyOn(api, 'projectPlan').mockResolvedValue({
      items: [
        {
          capability: 'Tenancy',
          gap: false,
          unbuilt: false,
          candidates: [{ name: 'tenant-resolver', kind: 'gear', step: 'evidence' as never, score: 1, why: [], built: 'built', composable: 'runs' }],
        },
      ],
      total: 1,
    });
    vi.spyOn(api, 'gearMatches').mockResolvedValue({ items: [MATCH.summary], total: 1 } as never);
    vi.spyOn(api, 'gearMatch').mockResolvedValue(MATCH);
    vi.spyOn(api, 'completeProduct').mockImplementation(async (_org, gears) => ({ gears: [...gears], changes: [], config: {} }));
    draw();
    fireEvent.click(await found('[data-product-assembly-compare]'));
    await found('[data-product-assembly-comparison]');
    expect(document.querySelector('[data-product-assembly-compare-note="spec_mapping"]')).toBeNull();
    expect(document.querySelector('[data-product-assembly-compare-weak="spec_mapping"]')).toBeTruthy();
    expect(document.querySelector('[data-compare-row="tenant-resolver"]')?.textContent).toBe('tenant-resolver–●–');
  });

  it('says what it found and left out, and takes the weak candidates when asked', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(strategy());
    vi.spyOn(api, 'projectPlan').mockResolvedValue({
      items: [
        {
          capability: 'chat',
          gap: false,
          unbuilt: false,
          candidates: [{ name: 'mini-chat', kind: 'gear', step: 'name' as never, score: 1, why: [], built: 'built', composable: 'runs' }],
        },
      ],
      total: 1,
    });
    const complete = vi
      .spyOn(api, 'completeProduct')
      .mockImplementation(async (_org, gears) => ({ gears: [...gears], changes: [], config: {} }));
    draw();
    fireEvent.click(await found('[data-product-assembly-propose]'));
    // Nothing strong to propose, and the weak one is said, not dropped.
    const said = await found('[data-product-assembly-skip="mini-chat"]');
    expect(said.getAttribute('data-why')).toBe('weak');
    fireEvent.click(document.querySelector('[data-product-assembly-take-weak]')!);
    await found('[data-product-assembly-proposal="mini-chat"]');
    expect(complete).toHaveBeenCalledWith('o1', ['api-gateway', 'mini-chat'], {});
  });

  it('clears the product only once confirmed, keeping the shell', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(strategy());
    const shell = { repo: 'acme/web', path: 'web' };
    vi.spyOn(api, 'projectProduct').mockResolvedValue({
      product_id: 'todo-app',
      gears: ['api-gateway', 'authn-resolver'],
      config: { 'authn-resolver': { issuer: 'x' } },
      frontend: { shell, mfes: [{ repo: 'acme/web', path: 'web/mfe/people' }] },
    });
    const save = vi.spyOn(api, 'saveProjectProduct').mockResolvedValue({} as never);
    const changed = draw();
    fireEvent.click(await found('[data-product-assembly-clear]'));
    const asked = await found('[data-product-assembly-clearing]');
    expect(asked.textContent).toContain('"gears":"2"');
    expect(asked.textContent).toContain('"screens":"1"');
    expect(save).not.toHaveBeenCalled();
    fireEvent.click(document.querySelector('[data-product-assembly-clear-confirm]')!);
    await waitFor(() => expect(changed).toHaveBeenCalled());
    expect(save.mock.calls[0][2]).toEqual({
      product_id: 'todo-app',
      gears: [],
      config: {},
      frontend: { shell, mfes: [], libraries: [] },
    });
  });

  it('proposes from the latest gear match and accepts what went in', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(
      strategy({ strategy: 'gears_matcher', chosen: 'gears_matcher', source: 'project', project: 'gears_matcher' })
    );
    // The newest run failed; the proposals come from the finished one before it.
    vi.spyOn(api, 'gearMatches').mockResolvedValue({
      items: [
        { match_id: 'm2', state: 'failed', requested_by: 'u', created_at: '2026-11-18T11:00:00Z' },
        MATCH.summary,
      ],
      total: 2,
    } as never);
    const read = vi.spyOn(api, 'gearMatch').mockResolvedValue(MATCH);
    vi.spyOn(api, 'completeProduct').mockResolvedValue({ gears: ['api-gateway', 'authn-resolver'], changes: [], config: {} });
    vi.spyOn(api, 'saveProjectProduct').mockResolvedValue({} as never);
    const decide = vi.spyOn(api, 'putGearMatchDecision').mockResolvedValue({ subject: 'cpt-x-fr-sign-in' });
    draw();
    fireEvent.click(await found('[data-product-assembly-propose]'));
    fireEvent.click(await found('[data-product-assembly-confirm]'));
    await waitFor(() => expect(decide).toHaveBeenCalled());
    expect(decide.mock.calls[0][2]).toMatchObject({ gear_id: 'gears-rust/authn-resolver', decision: 'accepted' });
    expect(read).toHaveBeenCalledWith('o1', 'p1', 'm1', 'gears_matcher');
  });

  it('says when no gear match has finished, and why', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(
      strategy({ strategy: 'gears_matcher', chosen: 'gears_matcher', source: 'project', project: 'gears_matcher' })
    );
    vi.spyOn(api, 'gearMatches').mockResolvedValue({
      items: [{ match_id: 'm2', state: 'failed', requested_by: 'u', created_at: '2026-11-18T11:00:00Z' }],
      total: 1,
    } as never);
    const read = vi.spyOn(api, 'gearMatch');
    draw();
    fireEvent.click(await found('[data-product-assembly-propose]'));
    await waitFor(() => expect(document.body.textContent).toContain('no_finished_match'));
    expect(read).not.toHaveBeenCalled();
  });

  it('with no strategy kit, says the product is assembled by hand and points to Kits', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(
      strategy({ strategy: 'manual', chosen: 'manual', strategies: [], strategy_kits: [] })
    );
    draw();
    await found('[data-product-assembly-manual]');
    expect(document.querySelector('[data-product-assembly-effective="manual"]')).toBeTruthy();
    expect(document.querySelector('[data-product-assembly-kits]')).toBeTruthy();
    expect(document.querySelector('[data-product-assembly-propose]')).toBeNull();
    expect(document.querySelector('[data-product-assembly-choice]')).toBeNull();
  });

  it('with one strategy kit, proposes by it with nothing to choose', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(
      strategy({
        strategy: 'gears_matcher',
        chosen: 'gears_matcher',
        strategies: ['gears_matcher'],
        strategy_kits: [{ id: 'gears_matcher', name: 'Gears matcher', description: '', kit: 'gears-matcher', offered: true }],
      })
    );
    draw();
    await found('[data-product-assembly-effective="gears_matcher"]');
    expect(document.querySelector('[data-product-assembly-propose]')).toBeTruthy();
    expect(document.querySelector('[data-product-assembly-choice]')).toBeNull();
  });

  it('offers only the strategies the installed kits provide', async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(
      strategy({
        strategies: ['spec_mapping', 'gears_matcher'],
        strategy_kits: [
          { id: 'spec_mapping', name: 'Spec mapping', description: '', kit: 'spec-mapping', offered: true },
          { id: 'gears_matcher', name: 'Gears matcher', description: '', kit: 'gears-matcher', offered: false, reason: 'no address' },
        ],
      })
    );
    draw();
    const matcher = (await found('[data-product-assembly-choice="gears_matcher"]')) as HTMLButtonElement;
    expect(matcher.disabled).toBe(true);
    expect(matcher.title).toBe('no address');
    expect((document.querySelector('[data-product-assembly-choice="spec_mapping"]') as HTMLButtonElement).disabled).toBe(false);
  });

  it("proposes from an organization kit's own service strategy and runs its match", async () => {
    vi.spyOn(api, 'assemblyStrategy').mockResolvedValue(
      strategy({
        strategy: 'acme_matcher',
        chosen: 'acme_matcher',
        source: 'organization',
        organization_default: 'acme_matcher',
        strategies: ['spec_mapping', 'acme_matcher'],
        strategy_kits: [
          { id: 'spec_mapping', name: 'Spec mapping', description: '', kit: 'spec-mapping', service: null, offered: true },
          { id: 'acme_matcher', name: 'Acme matcher', description: 'Acme', kit: 'acme-matcher', service: 'gears-matcher/v1', offered: true },
        ],
      })
    );
    const list = vi.spyOn(api, 'gearMatches').mockResolvedValue({ items: [MATCH.summary], total: 1 } as never);
    const read = vi.spyOn(api, 'gearMatch').mockResolvedValue(MATCH);
    vi.spyOn(api, 'completeProduct').mockResolvedValue({ gears: ['api-gateway', 'authn-resolver'], changes: [], config: {} });
    const start = vi.spyOn(api, 'startGearMatch').mockResolvedValue({ run_id: 'r', match_id: 'm', state: 'queued' });
    draw();
    expect((await found('[data-product-assembly-effective]')).textContent).toContain('Acme matcher');
    fireEvent.click(await found('[data-product-assembly-run="acme_matcher"]'));
    await waitFor(() => expect(start).toHaveBeenCalledWith('o1', 'p1', {}, 'acme_matcher'));
    fireEvent.click(await found('[data-product-assembly-propose]'));
    await found('[data-product-assembly-proposal="authn-resolver"]');
    expect(list).toHaveBeenCalledWith('o1', 'p1', 'acme_matcher');
    expect(read).toHaveBeenCalledWith('o1', 'p1', 'm1', 'acme_matcher');
  });
});
