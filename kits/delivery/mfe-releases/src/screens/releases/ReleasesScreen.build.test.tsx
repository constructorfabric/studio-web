// Build: the builds list, building in an environment, the build dialog and a release older than the code.
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { openScreen } from '@constructor-studio/mfe-shared';
import { stubResizeObserver } from '@constructor-studio/shell-sdk/testing';
import {
  service,
  calls,
  scope,
  read,
  buildNode,
  readyPath,
  runNode,
  setUp,
  el,
  startFromDialog,
  openStage,
} from './__test-utils__/releasesScreen';

// The lists are the kit's DataGrid, which measures its header.
stubResizeObserver();

vi.mock('../../i18n', () => {
  const t = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
  t.count = (key: string, count: number) => `${key}_${count === 1 ? 'one' : 'many'} ${count}`;
  return { useReleasesTranslations: () => ({ t, loading: false }) };
});
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
  openScreen: vi.fn(),
}));
vi.mock('@gears-frontx/react', async (importOriginal) => {
  const fixture = await import('./__test-utils__/releasesScreen');
  return {
    ...(await importOriginal<typeof import('@gears-frontx/react')>()),
    apiRegistry: { getService: () => fixture.service },
    useSharedProperty: () => fixture.scope.project,
    useMfeBridge: () => null,
    // The shared path strip's own dictionary: its words as `path.<key>`.
    useScreenTranslations: () => ({ isLoaded: true }),
    useTranslation: () => ({ language: 'en', t: (key: string) => `path.${key.split(':').pop()}` }),
  };
});

import { ReleasesScreen } from './ReleasesScreen';
import { OTHER_REF } from './BuildRef';

describe('ReleasesScreen', () => {
  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
    setUp();
  });
  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
  });

  describe('Build', () => {
    it('lists the builds: the newest open, a failed one with whose it is to fix, and its images on Images', async () => {
      setUp({ deployments: [] });
      render(<ReleasesScreen bridge={null} />);
      const failed = await el('[data-build-card="desktop-3"]');
      expect(failed.querySelector('[data-build-cause="gear"]')?.textContent).toContain('Gear billing fails');
      await waitFor(() => expect(document.querySelectorAll('[data-product-build]').length).toBe(2));
      expect(document.querySelector('[data-product-build="desktop-3"]')?.hasAttribute('data-product-build-open')).toBe(true);
      // A click on another row opens it under that row instead; a second click closes it.
      const row = () => document.querySelector('[data-product-build="studio-2"]')?.closest('tr') as HTMLElement;
      fireEvent.click(row());
      const card = await el('[data-build-card="studio-2"]');
      expect(document.querySelector('[data-build-card="desktop-3"]')).toBeNull();
      expect(card.closest('tr[data-grid-row-detail]')?.previousElementSibling).toBe(row());
      // What it made is the Images stage's.
      fireEvent.click(card.querySelector('[data-build-see-images]') as HTMLElement);
      expect((await el('[data-release-stage="images"]')).querySelector('[data-images-build]')?.getAttribute('data-images-build')).toBe('studio-2');
      expect(window.location.search).toContain('rel.build=studio-2');
    });

    it("lists the CI runs folded under the builds, in a grid that searches them", async () => {
      setUp({
        deployments: [],
        runs: [
          runNode('r1', { workflow: 'ci', title: 'Fix the cart', branch: 'main', sha: 'aaaaaaa1', status: 'completed', conclusion: 'success', author: 'ann', created_at: '2026-11-08T09:00:00Z' }),
          runNode('r2', { workflow: 'ci', title: 'Add billing', branch: 'main', sha: 'bbbbbbb2', status: 'completed', conclusion: 'failure', author: 'bob', created_at: '2026-11-09T09:00:00Z' }),
        ],
      });
      render(<ReleasesScreen bridge={null} />);
      const ci = await el('[data-build-in-ci]');
      expect(ci.tagName).toBe('DETAILS');
      expect(ci.hasAttribute('open')).toBe(false);
      expect(await screen.findByText('Fix the cart')).toBeTruthy();
      expect(screen.getByText('Add billing')).toBeTruthy();
      const search = screen.getByPlaceholderText('search_runs');
      fireEvent.change(search, { target: { value: 'billing' } });
      await waitFor(() => expect(screen.queryByText('Fix the cart')).toBeNull());
      expect(screen.getByText('Add billing')).toBeTruthy();
      fireEvent.change(search, { target: { value: 'nothing like it' } });
      expect(await screen.findByText('no_runs_match')).toBeTruthy();
      fireEvent.click(document.querySelector('[data-grid-clear-filters]') as HTMLElement);
      expect(await screen.findByText('Fix the cart')).toBeTruthy();
    });

    it('says Git is not installed in place of the CI runs where its gear refuses', async () => {
      setUp({ deployments: [] });
      const nodes = service.nodes as (params: { type: string }) => { fetch: () => Promise<unknown> };
      service.nodes = (params: { type: string }) =>
        params.type === 'workflow_run'
          ? {
              fetch: () =>
                Promise.reject(
                  Object.assign(new Error('Request failed with status code 400'), {
                    response: {
                      status: 400,
                      data: { context: { violations: [{ type: 'KIT_NOT_INSTALLED', subject: 'project-git', description: 'not here' }] } },
                    },
                  })
                ),
            }
          : nodes(params);
      render(<ReleasesScreen bridge={null} />);
      const ci = await el('[data-build-in-ci]');
      await waitFor(() => expect(ci.querySelector('[data-kit-absent="project-git"]')).toBeTruthy());
      expect(ci.textContent).not.toContain('Request failed');
    });

    it('a failed build names its gear under Build and its cause leads to the gear', async () => {
      setUp({
        path: readyPath({
          current: 'build',
          steps: [
            { id: 'product', state: 'done', reason: '', checklist: [] },
            {
              id: 'build',
              state: 'failed',
              reason: 'Build b3 failed: Gear billing did not build.',
              checklist: [],
              build_id: 'b3',
              cause: {
                code: 'GEAR_BUILD_FAILED',
                summary: 'Gear billing did not build.',
                gear: 'billing',
                lines: ['error: gear `billing` · help: currency is required'],
                actions: [
                  { kind: 'open_gear', label: 'Open the gear', gear: 'billing' },
                  { kind: 'retry', label: 'Build again' },
                ],
              },
            },
          ],
        }),
      });
      render(<ReleasesScreen bridge={null} />);
      const cause = await el('[data-release-stage="build"] [data-path-open="build"] [data-failure-cause="GEAR_BUILD_FAILED"]');
      expect(cause.textContent).toContain('gear `billing`');
      fireEvent.click(cause.querySelector('[data-path-action="open_gear"]') as HTMLElement);
      expect(openScreen).toHaveBeenCalledWith(null, '/product');
    });

    it('a running Research build shows how far it got in the map and under Build', async () => {
      setUp({
        path: readyPath({ research_kit: true, research: { state: 'signed_in', connection_id: 'c-research' } }),
        extraBuilds: [
          buildNode('r1', {
            build_id: 'research-1',
            where: 'research',
            status: 'running',
            step: 'images',
            started_at: '2026-11-10T09:00:00Z',
          }),
        ],
      });
      render(<ReleasesScreen bridge={null} />);
      const build = await el('[data-release-stage="build"]');
      // The path is the server's: it says the build that ran last (studio-2), and the stage shows the one running.
      expect(document.querySelector('[data-stage="build"]')?.getAttribute('aria-selected')).toBe('true');
      const card = await el('[data-build-card="research-1"]');
      expect(card.querySelector('[data-research-progress]')?.getAttribute('data-research-progress')).toBe('images');
      // Build and run in Research opens the dialog on the Research target.
      fireEvent.click(build.querySelector('[data-research-open]') as HTMLElement);
      expect(await el('[data-deploy-dialog] [data-deploy-target-research]')).toBeTruthy();
    });
  });
});

describe('ReleasesScreen › Build in an environment', () => {
  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
    setUp();
  });
  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
  });

  it('builds the branch last pushed from the IDE, offering the others newest first', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    expect(picker.tagName).toBe('SELECT');
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    const options = [...document.querySelectorAll('[data-build-ref-option]')];
    expect(options.map((o) => o.getAttribute('value'))).toEqual(['feature/form', 'main']);
    // Each line: the name (the base marked), its short commit and its subject.
    expect(options.map((o) => o.textContent)).toEqual(['feature/form · abcdef1 · Fix the form', 'main (build_ref_base) · 1234567']);
    expect(document.querySelector('[data-build-ref-other]')).toBeTruthy();
    expect(document.querySelector('[data-build-ref-text]')).toBeNull();
    fireEvent.click(await el('[data-cluster-build]'));
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev', ref: 'feature/form' });
    expect((await el('[data-deploy-notice]')).textContent).toContain('cluster_build_started_ref');
  });

  it('names no ref for the base branch, and takes a tag typed under "Other ref"', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    fireEvent.change(picker, { target: { value: 'main' } });
    fireEvent.click(await el('[data-cluster-build]'));
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev' });

    calls.length = 0;
    fireEvent.change(picker, { target: { value: OTHER_REF } });
    const typed = (await el('[data-build-ref-text]')) as HTMLInputElement;
    expect(typed.value).toBe('');
    fireEvent.change(typed, { target: { value: 'v1.2.0' } });
    await waitFor(() => expect((document.querySelector('[data-cluster-build]') as HTMLButtonElement).disabled).toBe(false));
    expect(picker.value).toBe(OTHER_REF);
    fireEvent.click(await el('[data-cluster-build]'));
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev', ref: 'v1.2.0' });

    // Back to a branch: the field goes.
    fireEvent.change(picker, { target: { value: 'feature/form' } });
    await waitFor(() => expect(document.querySelector('[data-build-ref-text]')).toBeNull());
  });

  it('will not build what is no ref', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    fireEvent.change(picker, { target: { value: OTHER_REF } });
    fireEvent.change(await el('[data-build-ref-text]'), { target: { value: 'not a ref' } });
    expect(await el('[data-build-ref-invalid]')).toBeTruthy();
    expect((document.querySelector('[data-cluster-build]') as HTMLButtonElement).disabled).toBe(true);
  });

  it('fetches the branches from the provider on refresh and offers the one just pushed', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    expect(calls.filter((c) => c.name === 'buildRefs').every((c) => !(c.args[0] as { fetch?: boolean }).fetch)).toBe(true);

    service.buildRefs = read('buildRefs', {
      repository: 'acme/shop',
      base_branch: 'main',
      suggested: 'test-red-branch',
      synced: true,
      total: 3,
      items: [
        { name: 'test-red-branch', commit: 'feedface00000000', committed_at: '2026-12-03T10:00:00Z', subject: 'Make it red' },
        { name: 'feature/form', commit: 'abcdef1234567890', committed_at: '2026-12-02T10:00:00Z', subject: 'Fix the form' },
        { name: 'main', commit: '1234567abcdef', committed_at: '2026-12-01T10:00:00Z', subject: null },
      ],
    });
    fireEvent.click(await el('[data-build-ref-refresh]'));
    await waitFor(() => expect(picker.value).toBe('test-red-branch'));
    expect(calls.filter((c) => c.name === 'buildRefs').at(-1)?.args[0]).toEqual({ projectId: 'p1', fetch: true });
    expect(document.querySelector('[data-build-ref-option="test-red-branch"]')?.textContent).toBe('test-red-branch · feedfac · Make it red');
  });

  it('says when the branches could not be fetched, and keeps the list it had', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    service.buildRefs = read('buildRefs', {
      repository: 'acme/shop',
      base_branch: 'main',
      suggested: 'feature/form',
      synced: true,
      total: 2,
      fetch_warning: 'the branches of acme/shop could not be fetched (denied)',
      items: [
        { name: 'feature/form', commit: 'abcdef1234567890', committed_at: '2026-12-02T10:00:00Z', subject: 'Fix the form' },
        { name: 'main', commit: '1234567abcdef', committed_at: '2026-12-01T10:00:00Z', subject: null },
      ],
    });
    fireEvent.click(await el('[data-build-ref-refresh]'));
    const warning = await el('[data-build-ref-fetch-warning]');
    expect(warning.textContent).toBe('build_ref_fetch_warning');
    expect(warning.getAttribute('title')).toContain('(denied)');
    expect(picker.value).toBe('feature/form');

    service.buildRefs = read('buildRefs', new Error('offline'));
    fireEvent.click(await el('[data-build-ref-refresh]'));
    expect((await el('[data-build-ref-refresh-failed]')).textContent).toBe('build_ref_refresh_failed');
    expect(picker.value).toBe('feature/form');
  });

  it('shows the ref a Studio build took in the builds list', async () => {
    setUp({
      extraBuilds: [
        buildNode('n4', {
          build_id: 'studio-4',
          where: 'studio',
          status: 'passed',
          product: 'shop',
          commit: 'abcdef1234567890',
          short_sha: 'abcdef1',
          git_ref: 'feature/form',
          environment: 'dev',
          started_at: '2026-11-10T09:00:00Z',
        }),
      ],
    });
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const cell = await el('[data-build-took-ref="feature/form"]');
    expect(cell.textContent).toContain('abcdef1');
    expect(cell.textContent).toContain('feature/form');
  });
});

describe('ReleasesScreen › the build dialog (#1052)', () => {
  const npmrc = { key: 'NPMRC', used_by: ['web.npmrc'], set: false };
  const nuget = { key: 'NUGET_CONFIG', used_by: ['api.nuget.config'], set: true };
  const image = { app: 'web', name: 'web', repository: 'vendor/frontend', dockerfile: 'Dockerfile', context: '.', target: 'web', generated: null };
  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
  });
  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
  });

  const openDialog = async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    fireEvent.click(await el('[data-cluster-build]'));
    return el('[data-build-dialog-plan]');
  };

  it('shows the plan first and starts nothing until asked', async () => {
    setUp({ plan: { images: [image], build_secrets: [nuget] } });
    await openDialog();
    expect(calls.find((c) => c.name === 'buildPlan')?.body).toEqual({ environment_id: 'e-dev', ref: 'feature/form' });
    expect((await el('[data-build-dialog-image="web"]')).textContent).toContain('vendor/frontend: Dockerfile');
    expect((await el('[data-build-dialog-image="web"]')).textContent).toContain('→ web');
    expect((await el('[data-build-dialog-secret="NUGET_CONFIG"]')).textContent).toContain('build_dialog_set');
    // No history of a timed build here: no estimate.
    expect(document.querySelector('[data-build-dialog-estimate]')).toBeNull();
    expect(calls.some((c) => c.name === 'startBuild')).toBe(false);
  });

  it('asks only for the missing secret, sets it, then builds', async () => {
    setUp({
      plan: {
        build_secrets: [npmrc, nuget],
        refusal: { code: 'BUILD_SECRET_NOT_SET', message: 'environment dev does not set NPMRC' },
      },
    });
    await openDialog();
    expect((await el('[data-build-dialog-secret="NPMRC"]')).textContent).toContain('build_dialog_missing');
    // The set secret is listed, never asked for.
    expect(document.querySelector('[data-build-dialog-ask-secret="NPMRC"]')).toBeTruthy();
    expect(document.querySelector('[data-build-dialog-ask-secret="NUGET_CONFIG"]')).toBeNull();
    const start = (await el('[data-build-dialog-start]')) as HTMLButtonElement;
    expect(start.disabled).toBe(true);
    const value = document.querySelector('[data-build-dialog-ask-secret="NPMRC"] textarea') as HTMLTextAreaElement;
    fireEvent.change(value, { target: { value: '//registry.example/:_authToken=t0k3n' } });
    await waitFor(() => expect(start.disabled).toBe(false));
    fireEvent.click(start);
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    const set = calls.filter((c) => c.name === 'setConfigSecret');
    expect(set).toHaveLength(1);
    expect(set[0].args).toEqual(['p1', 'e-dev', 'NPMRC']);
    expect(set[0].body).toEqual({ value: '//registry.example/:_authToken=t0k3n' });
    // The secret is set before the build is asked for.
    expect(calls.findIndex((c) => c.name === 'setConfigSecret')).toBeLessThan(calls.findIndex((c) => c.name === 'startBuild'));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev', ref: 'feature/form' });
    expect((await el('[data-deploy-notice]')).textContent).toContain('cluster_build_started_ref');
    await waitFor(() => expect(document.querySelector('[data-build-dialog]')).toBeNull());
  });

  it('builds at once when every secret is set', async () => {
    setUp({ plan: { build_secrets: [nuget] } });
    await openDialog();
    expect(document.querySelector('[data-build-dialog-ask]')).toBeNull();
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.some((c) => c.name === 'setConfigSecret')).toBe(false);
  });

  it('answers a missing input into the build configuration before the build', async () => {
    setUp({ plan: { inputs: [{ part: 'acme/shop:api', key: 'health_path', kind: 'health_path', prompt: 'Where it answers', set: false }] } });
    await openDialog();
    const input = document.querySelector('[data-build-dialog-ask-input="health_path"] input') as HTMLInputElement;
    fireEvent.change(input, { target: { value: '/ready' } });
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'saveBuildConfiguration')?.body).toEqual({ parts: [{ id: 'acme/shop:api', health_path: '/ready' }] });
    expect(calls.findIndex((c) => c.name === 'saveBuildConfiguration')).toBeLessThan(calls.findIndex((c) => c.name === 'startBuild'));
  });

  it('offers no build the dialog cannot clear, saying why', async () => {
    setUp({ plan: { refusal: { code: 'ENVIRONMENT_HAS_NO_BUILDER', message: 'no builder image' } } });
    await openDialog();
    expect((await el('[data-build-dialog] [role="alert"]')).textContent).toContain('ENVIRONMENT_HAS_NO_BUILDER');
    expect(((await el('[data-build-dialog-start]')) as HTMLButtonElement).disabled).toBe(true);
  });

  it('says how long it takes from the builds made there', async () => {
    setUp({
      plan: {},
      extraBuilds: [
        buildNode('n9', { build_id: 'studio-9', where: 'studio', status: 'passed', product: 'shop', started_at: '2026-11-10T09:00:00Z', duration_ms: 600000, environment_id: 'e-dev' }),
      ],
    });
    await openDialog();
    expect((await el('[data-build-dialog-estimate]')).textContent).toContain('build_dialog_minutes_many 10');
  });
});

describe('ReleasesScreen › a release older than the code', () => {
  const tip = { branch: 'main', commit: 'abc1234def567890', behind: [{ commit: 'c3f4137e162a', commits: 3 }] };
  const stalePath = () =>
    readyPath({
      current: 'build',
      tip,
      steps: readyPath().steps.map((s) =>
        s.id === 'build'
          ? {
              ...s,
              state: 'stale' as const,
              reason: '3 new commits on main since build studio-2 (c3f4137e).',
              action: { kind: 'build', label: 'Build a new release (abc1234)', commit: tip.commit, build_id: 'studio-2' },
            }
          : s.id === 'image'
            ? { ...s, state: 'stale' as const }
            : s
      ),
    });
  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
    setUp({ path: stalePath(), builtCommit: 'c3f4137e162a' });
  });
  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
  });

  it('offers a new release of the tip by the path, and builds the branch', async () => {
    render(<ReleasesScreen bridge={null} />);
    const offer = await el('[data-new-release]');
    expect(offer.textContent).toContain('new_release_count');
    fireEvent.click(await el('[data-new-release-build]'));
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev', ref: 'main' });
    expect((await el('[data-deploy-notice]')).textContent).toContain('new_release_started');
  });

  it('says on the Deploy card that the chosen images are older than the code', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('deploy');
    expect((await el('[data-deploy-moved-on]')).getAttribute('data-deploy-moved-on')).toBe('3');
  });

  it('says nothing of new code when the tip is not known', async () => {
    setUp({ path: readyPath(), builtCommit: 'c3f4137e162a' });
    render(<ReleasesScreen bridge={null} />);
    await openStage('deploy');
    await el('[data-deploy-plan]');
    expect(document.querySelector('[data-new-release]')).toBeNull();
    expect(document.querySelector('[data-deploy-moved-on]')).toBeNull();
  });
});
