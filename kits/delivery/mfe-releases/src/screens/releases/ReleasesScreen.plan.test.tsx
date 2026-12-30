// The Build tab's plan (ADR-0089) and the build setup.
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubResizeObserver } from '@constructor-studio/shell-sdk/testing';
import {
  service,
  calls,
  scope,
  read,
  write,
  env,
  setUp,
  el,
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

  describe('Build plan (ADR-0089)', () => {
    const shop = {
      id: 'acme/storefront:apps/shop',
      repository: 'acme/storefront',
      dir: 'apps/shop',
      recipe: 'static-web',
      supported: true,
      confidence: 'high',
      included: true,
      evidence: [{ path: 'apps/shop/vite.config.ts', says: 'a Vite app' }],
      questions: [{ key: 'VITE_API_URL', kind: 'build_arg', prompt: 'VITE_API_URL, which the build reads', required: false }],
      notes: [],
      filter: '@acme/shop',
      toolchain: [{ tool: 'Node', version: '24.22.2' }, { tool: 'pnpm', version: '10.30.2' }],
      steps: ['Take Node 24.22.2 and pnpm 10.30.2 (corepack).', 'Build @acme/shop and what it depends on.'],
      output: { kind: 'static-bundle-image', image: 'shop' },
      consumers: [{ path: 'docker-compose.yml', says: 'a compose file builds or runs it' }],
      dockerfile: 'apps/shop/Dockerfile',
      context: '.',
      generated: { recipe: 'static-web', dockerfile: 'FROM node:24.22.2-bookworm-slim AS build\n', edited: false },
      build_args: {},
      web: { port: 8080, health_path: '/healthz', run_as_user: 101 },
    };
    const worker = {
      ...shop,
      id: 'acme/tools:gateway',
      repository: 'acme/tools',
      dir: 'gateway',
      recipe: 'go-service',
      supported: false,
      included: false,
      reason: 'Studio does not generate a build for a Go service yet.',
      questions: [],
      toolchain: [],
      steps: [],
      output: { kind: 'none', image: null },
      consumers: [],
      generated: null,
      dockerfile: null,
    };
    const view = {
      parts: [shop, worker],
      configuration: {},
      stale_parts: [],
      open_questions: [],
      image_reference: '{registry}/{project}/{image}:sha-{commit12}',
      notes: [],
    };

    it('shows what is built from each repository and where it goes, with no environment chosen', async () => {
      service.buildSetup = read('buildSetup', view);
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const plan = await el('[data-build-plan-part="acme/storefront:apps/shop"]');
      expect(calls.find((c) => c.name === 'buildSetup')?.args[0]).toEqual({ projectId: 'p1' });
      expect(plan.getAttribute('data-build-plan-recipe')).toBe('static-web');
      expect(plan.textContent).toContain('build_plan_recipe_static_web');
      expect(plan.textContent).toContain('--filter @acme/shop');
      expect(plan.textContent).toContain('Node 24.22.2, pnpm 10.30.2');
      expect(plan.querySelector('[data-build-plan-output]')?.textContent).toContain('{registry}/{project}/shop:sha-{commit12}');
      expect(plan.querySelector('[data-build-plan-consumers]')?.textContent).toContain('docker-compose.yml');
      // The generated Dockerfile opens on demand.
      expect(plan.querySelector('[data-build-plan-dockerfile]')).toBeNull();
      fireEvent.click(plan.querySelector('[data-build-plan-dockerfile-toggle]') as HTMLElement);
      expect((await el('[data-build-plan-dockerfile]') as HTMLTextAreaElement).value).toContain('FROM node:24.22.2');
      // A part Studio cannot build says why and cannot be included.
      const go = await el('[data-build-plan-part="acme/tools:gateway"]');
      expect(go.querySelector('[data-build-plan-reason]')?.textContent).toContain('Go service');
      // Where builds run and publish: not chosen yet.
      const config = await el('[data-build-plan-configuration]');
      expect((config.querySelector('[data-build-plan-build-on]') as HTMLSelectElement).value).toBe('');
      expect((config.querySelector('[data-build-plan-publish-to]') as HTMLSelectElement).value).toBe('');
      expect(document.querySelector('[data-build-plan-save]')).toBeNull();
    });

    it('saves the configuration apart from the plan: build on, publish to, an answer', async () => {
      service.buildSetup = read('buildSetup', view);
      service.saveBuildConfiguration = write('saveBuildConfiguration', {
        ...view,
        configuration: { build_on: { kind: 'ci' }, parts: [{ id: shop.id, build_args: { VITE_API_URL: 'https://api.acme.example' } }] },
      });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const config = await el('[data-build-plan-configuration]');
      fireEvent.change(config.querySelector('[data-build-plan-build-on]') as HTMLSelectElement, { target: { value: 'ci' } });
      const question = await el('[data-build-plan-question="VITE_API_URL"] input');
      fireEvent.change(question, { target: { value: 'https://api.acme.example' } });
      fireEvent.click(await el('[data-build-plan-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveBuildConfiguration')).toBeTruthy());
      const saved = calls.find((c) => c.name === 'saveBuildConfiguration')!;
      expect(saved.args).toEqual(['p1']);
      expect(saved.body).toEqual({
        build_on: { kind: 'ci' },
        parts: [{ id: shop.id, build_args: { VITE_API_URL: 'https://api.acme.example' } }],
      });
      await waitFor(() => expect(document.querySelector('[data-build-plan-save]')).toBeNull());
    });

    it('keeps a change made while a save is under way', async () => {
      service.buildSetup = read('buildSetup', view);
      let answer: (v: unknown) => void = () => {};
      service.saveBuildConfiguration = (...args: unknown[]) => ({
        fetch: (body?: unknown) => {
          calls.push({ name: 'saveBuildConfiguration', args, body });
          return new Promise((resolve) => {
            answer = resolve;
          });
        },
      });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const buildOn = (await el('[data-build-plan-build-on]')) as HTMLSelectElement;
      fireEvent.change(buildOn, { target: { value: 'ci' } });
      fireEvent.click(await el('[data-build-plan-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveBuildConfiguration')).toBeTruthy());
      const question = (await el('[data-build-plan-question="VITE_API_URL"] input')) as HTMLInputElement;
      fireEvent.change(question, { target: { value: 'https://api.acme.example' } });
      answer({ ...view, configuration: { build_on: { kind: 'ci' } } });
      await waitFor(() => expect((document.querySelector('[data-build-plan-save]') as HTMLButtonElement | null)?.disabled).toBe(false));
      expect(question.value).toBe('https://api.acme.example');
      expect(buildOn.value).toBe('ci');
    });

    it('says the plan could not be read', async () => {
      service.buildSetup = read('buildSetup', new Error('the checkout is not synced'));
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-plan]');
      await waitFor(() => expect(card.textContent).toContain('build_plan_unavailable'));
      expect(document.querySelector('[data-build-plan-part]')).toBeNull();
    });

    it('shows a refused save as the server says it and keeps the draft; Cancel goes back to what is saved', async () => {
      service.buildSetup = read('buildSetup', view);
      service.saveBuildConfiguration = write('saveBuildConfiguration', new Error('environment dev does not take this project'));
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const select = (await el('[data-build-plan-build-on]')) as HTMLSelectElement;
      fireEvent.change(select, { target: { value: 'ci' } });
      fireEvent.click(await el('[data-build-plan-save]'));
      await waitFor(() => expect((document.querySelector('[data-build-plan]') as HTMLElement).textContent).toContain('does not take this project'));
      expect(select.value).toBe('ci');
      expect((document.querySelector('[data-build-plan-save]') as HTMLButtonElement).disabled).toBe(false);
      fireEvent.click(await el('[data-build-plan-cancel]'));
      expect(select.value).toBe('');
      expect(document.querySelector('[data-build-plan-save]')).toBeNull();
      expect((document.querySelector('[data-build-plan]') as HTMLElement).textContent).not.toContain('does not take this project');
    });

    it('leaves a part out and counts it so before saving; a part Studio cannot build cannot be ticked', async () => {
      service.buildSetup = read('buildSetup', view);
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const counts = await el('[data-build-plan-counts]');
      expect(counts.textContent).toContain('"included":1');
      const shopBox = await el(`[data-build-plan-include="${shop.id}"]`);
      const goBox = await el(`[data-build-plan-include="${worker.id}"]`);
      expect(goBox.getAttribute('aria-disabled')).toBe('true');
      expect(goBox.getAttribute('aria-checked')).toBe('false');
      // Each checkbox is named after its part.
      expect(shopBox.getAttribute('aria-label')).not.toBe(goBox.getAttribute('aria-label'));
      fireEvent.click(shopBox.closest('label')!.querySelector('b')!);
      await waitFor(() => expect(shopBox.getAttribute('aria-checked')).toBe('false'));
      expect(await el('[data-build-plan-save]')).toBeTruthy();
      // The badge counts as the draft has it, before saving.
      expect(counts.textContent).toContain('"included":0');
    });

    it('offers only cluster environments, and shows a saved environment it no longer sees as such', async () => {
      setUp({
        extraEnvironments: [
          { environment: env({ id: 'e-research', name: 'research-ml', kind: 'research', research_project: 'rp', project_id: 'p1' }), namespace: 'shop' },
        ],
      });
      service.buildSetup = read('buildSetup', { ...view, configuration: { build_on: { kind: 'environment', environment_id: 'gone' } } });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const buildOn = (await el('[data-build-plan-build-on]')) as HTMLSelectElement;
      await waitFor(() => expect(buildOn.value).toBe('environment:gone'));
      const values = Array.from(buildOn.options).map((o) => o.value);
      expect(values).toContain('environment:e-dev');
      expect(values).not.toContain('environment:e-research');
      const publish = (await el('[data-build-plan-publish-to]')) as HTMLSelectElement;
      expect(Array.from(publish.options).map((o) => o.value)).not.toContain('environment:e-research');
      expect(document.querySelector('[data-build-plan-save]')).toBeNull();
    });

    it('lists stale choices and drops them', async () => {
      service.buildSetup = read('buildSetup', {
        ...view,
        configuration: { parts: [{ id: 'acme/gone:apps/old', exclude: true }] },
        stale_parts: ['acme/gone:apps/old'],
      });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const stale = await el('[data-build-plan-stale]');
      expect(stale.textContent).toContain('build_plan_stale');
      fireEvent.click(await el('[data-build-plan-stale-drop]'));
      expect(await el('[data-build-plan-save]')).toBeTruthy();
      expect(document.querySelector('[data-build-plan-stale-drop]')).toBeNull();
    });

    it('shows a saved Dockerfile edit and resets it to the one Studio generated', async () => {
      const edited = {
        ...shop,
        generated: { recipe: 'static-web', dockerfile: 'FROM mine\n', edited: true, studio_dockerfile: 'FROM node:24.22.2-bookworm-slim AS build\n' },
      };
      service.buildSetup = read('buildSetup', { ...view, parts: [edited, worker], configuration: { parts: [{ id: shop.id, dockerfile: 'FROM mine\n' }] } });
      service.saveBuildConfiguration = write('saveBuildConfiguration', view);
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      fireEvent.click(await el(`[data-build-plan-dockerfile-toggle="${shop.id}"]`));
      const area = (await el('[data-build-plan-dockerfile]')) as HTMLTextAreaElement;
      expect(area.value).toBe('FROM mine\n');
      // An emptied field stays empty: the server's refusal says why.
      fireEvent.change(area, { target: { value: '' } });
      expect(area.value).toBe('');
      fireEvent.click(await el(`[data-build-plan-dockerfile-reset="${shop.id}"]`));
      await waitFor(() => expect(area.value).toContain('FROM node:24.22.2'));
      fireEvent.click(await el('[data-build-plan-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveBuildConfiguration')).toBeTruthy());
      expect(calls.find((c) => c.name === 'saveBuildConfiguration')!.body).toEqual({ parts: [] });
    });
  });

  describe('Build setup', () => {
    const own = {
      kind: 'own',
      images: [
        {
          app: 'preview',
          name: 'learn-preview',
          dockerfile: 'deploy/glasshouse/Dockerfile',
          context: '.',
          build_args: { APP: 'learner-app' },
        },
      ],
      chart: 'deploy/glasshouse/chart',
      cache: { size: '20Gi', storage_class: 'cinder-postgres' },
    };
    const type = (input: Element, value: string) => fireEvent.change(input, { target: { value } });

    it('says a project builds from product.gdl on gears, and saves an own build filled from the repository file', async () => {
      service.projectBuildFile = read('projectBuildFile', own);
      service.saveProjectBuild = write('saveProjectBuild', { ...own, images: [{ ...own.images[0], context: '.' }] });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-setup="gears"]');
      await waitFor(() => expect(card.textContent).toMatch(/build_setup_(gears|none)_about/));
      fireEvent.click(card.querySelector('[data-build-setup-edit]') as HTMLElement);
      // An empty form names what is missing before anything is sent.
      fireEvent.click(await el('[data-build-setup-save]'));
      expect(card.textContent).toContain('build_setup_need_app');
      expect(calls.some((c) => c.name === 'saveProjectBuild')).toBe(false);
      // Filled from the repository's file, at the path offered.
      fireEvent.click(await el('[data-build-setup-fill]'));
      await waitFor(() =>
        expect(calls.find((c) => c.name === 'projectBuildFile')?.args[0]).toEqual({
          projectId: 'p1',
          path: 'deploy/glasshouse/studio/project-build.json',
        })
      );
      await waitFor(() => expect((screen.getByDisplayValue('learn-preview') as HTMLInputElement).value).toBe('learn-preview'));
      // A build arg is added as a row.
      fireEvent.click(card.querySelector('[data-build-arg-add]') as HTMLElement);
      const row = await el('[data-build-arg="1"]');
      const [name, value] = row.querySelectorAll('input');
      type(name, 'run_tests');
      type(value, '0');
      // Read again after the save (the screen's next round), the server answers what was saved.
      service.projectBuild = read('projectBuild', { ...own, images: [{ ...own.images[0], context: '.' }] });
      fireEvent.click(await el('[data-build-setup-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveProjectBuild')).toBeTruthy());
      const saved = calls.find((c) => c.name === 'saveProjectBuild')!;
      expect(saved.args).toEqual(['p1']);
      expect(saved.body).toMatchObject({
        kind: 'own',
        chart: 'deploy/glasshouse/chart',
        cache: { size: '20Gi', storage_class: 'cinder-postgres' },
        images: [{ app: 'preview', name: 'learn-preview', build_args: { APP: 'learner-app', RUN_TESTS: '0' } }],
      });
      await waitFor(() => expect(document.querySelector('[data-build-setup="own"]')).toBeTruthy());
      expect((await el('[data-build-setup-image="preview"]')).textContent).toContain('APP=learner-app');
    });

    it("reads the repository's Dockerfile, asks only SITE_ORIGIN and saves the whole build", async () => {
      const showcase = {
        build: {
          kind: 'own',
          images: [{ app: 'site', name: 'frontx-showcase', dockerfile: 'Dockerfile', context: '.', build_args: {} }],
          chart: null,
          web: { port: 8080, health_path: '/', writable_paths: [], run_as_user: 10001, read_only_root_filesystem: false },
          cache: null,
        },
        required_args: [
          {
            name: 'SITE_ORIGIN',
            comment: 'SITE_ORIGIN is required: docker build --build-arg SITE_ORIGIN=https://<domain>[/<sub-path>] .',
            enforced: true,
          },
        ],
        dockerfiles: [{ path: 'Dockerfile', stages: ['build'], port: 8080, user: 'site', run_as_user: 10001, health_path: '/' }],
        notes: [],
      };
      service.projectBuildDetected = read('projectBuildDetected', showcase);
      service.saveProjectBuild = write('saveProjectBuild', { ...showcase.build, images: [{ ...showcase.build.images[0], build_args: { SITE_ORIGIN: 'https://site.example.org' } }] });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-setup="gears"]');
      fireEvent.click(card.querySelector('[data-build-setup-edit]') as HTMLElement);
      const summary = await el('[data-build-setup-summary]');
      expect(calls.find((c) => c.name === 'projectBuildDetected')?.args[0]).toEqual({ projectId: 'p1' });
      expect(summary.textContent).toContain('Dockerfile');
      expect(summary.textContent).toContain('frontx-showcase');
      expect(summary.textContent).toContain('build_setup_read_user_line');
      expect(summary.textContent).toContain('build_setup_read_chart_default');
      // Only SITE_ORIGIN is asked, with what the Dockerfile says of it; the full form stays folded.
      const asked = summary.querySelectorAll('[data-build-setup-arg-input]');
      expect([...asked].map((a) => a.getAttribute('data-build-setup-arg-input'))).toEqual(['SITE_ORIGIN']);
      expect(asked[0].textContent).toContain('SITE_ORIGIN is required');
      expect(card.querySelector('[data-build-setup-form]')).toBeNull();
      // Blank, it is not sent.
      fireEvent.click(await el('[data-build-setup-save]'));
      expect(card.textContent).toContain('build_setup_need_arg');
      expect(calls.some((c) => c.name === 'saveProjectBuild')).toBe(false);
      type(asked[0].querySelector('input') as HTMLInputElement, 'https://site.example.org');
      fireEvent.click(await el('[data-build-setup-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveProjectBuild')).toBeTruthy());
      expect(calls.find((c) => c.name === 'saveProjectBuild')!.body).toEqual({
        kind: 'own',
        images: [
          {
            app: 'site',
            name: 'frontx-showcase',
            dockerfile: 'Dockerfile',
            context: '.',
            build_args: { SITE_ORIGIN: 'https://site.example.org' },
            target: null,
          },
        ],
        chart: null,
        web: { port: 8080, health_path: '/', writable_paths: [], run_as_user: 10001, read_only_root_filesystem: false },
        cache: null,
      });
    });

    it("prefills an address arg from an environment's host and keeps every setting under Advanced", async () => {
      service.targets = read('targets', {
        organization_id: 'o1',
        project_name: 'Shop',
        environments: [{ environment: env({}), namespace: 'shop-dev' }],
        bindings: [{ profile: 'prod', environment_id: 'e-dev', values: { host: 'shop.example.org' } }],
        secrets: [],
      });
      service.projectBuildDetected = read('projectBuildDetected', {
        build: {
          kind: 'own',
          images: [{ app: 'site', name: 'shop', dockerfile: 'Dockerfile', context: '.', build_args: {} }],
          chart: null,
          web: { port: 8080, health_path: '/' },
        },
        required_args: [{ name: 'SITE_ORIGIN', comment: null, enforced: true }],
        dockerfiles: [{ path: 'Dockerfile' }],
        notes: [],
      });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-setup="gears"]');
      fireEvent.click(card.querySelector('[data-build-setup-edit]') as HTMLElement);
      const input = (await el('[data-build-setup-arg-input="SITE_ORIGIN"] input')) as HTMLInputElement;
      expect(input.value).toBe('https://shop.example.org');
      fireEvent.click(await el('[data-build-setup-advanced]'));
      await el('[data-build-setup-form]');
      expect(card.querySelector('[data-build-setup-fill]')).toBeTruthy();
      expect((screen.getByDisplayValue('SITE_ORIGIN') as HTMLInputElement).value).toBe('SITE_ORIGIN');
    });

    it("shows the server's refusal inline and goes back to gears", async () => {
      service.projectBuild = read('projectBuild', own);
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-setup="own"]');
      await waitFor(() => expect(card.textContent).toContain('deploy/glasshouse/chart'));
      expect(card.textContent).toContain('20Gi');
      service.saveProjectBuild = write('saveProjectBuild', new Error("'Preview' is not a values key"));
      fireEvent.click(card.querySelector('[data-build-setup-edit]') as HTMLElement);
      fireEvent.click(await el('[data-build-setup-save]'));
      await waitFor(() => expect(card.textContent).toContain("'Preview' is not a values key"));
      fireEvent.click(screen.getByText('cancel'));
      service.saveProjectBuild = write('saveProjectBuild', { kind: 'gears', images: [] });
      fireEvent.click(await el('[data-build-setup-gears]'));
      fireEvent.click(await el('[data-confirm]'));
      await waitFor(() => expect(calls.filter((c) => c.name === 'saveProjectBuild').at(-1)?.body).toEqual({ kind: 'gears' }));
      await el('[data-build-setup="gears"]');
    });
  });
});
