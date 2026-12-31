// The path from Build to Deploy, the targets and deploys it carries, and where each environment runs.
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { openScreen } from '@constructor-studio/mfe-shared';
import { stubResizeObserver } from '@constructor-studio/shell-sdk/testing';
import {
  service,
  calls,
  scope,
  read,
  env,
  deployment,
  readyPath,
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

  it('asks for a project when none is open', () => {
    scope.project = null;
    render(<ReleasesScreen bridge={null} />);
    expect(screen.getByText('no_project')).toBeTruthy();
  });

  describe('the project path, Build to Deploy', () => {
    it("draws the path step's states and causes numbered as on the whole path, and opens on the stage that failed", async () => {
      render(<ReleasesScreen bridge={null} />);
      const strip = await el('[data-project-path]');
      await waitFor(() =>
        expect([...strip.querySelectorAll('[data-stage]')].map((n) => `${n.getAttribute('data-stage')}:${n.getAttribute('data-stage-state')}`)).toEqual([
          'build:done',
          'images:done',
          'environment:done',
          'deploy:current',
        ])
      );
      // The server's words, under the same numbers as on Overview.
      expect(strip.querySelector('[data-stage="build"]')?.getAttribute('title')).toContain('6.');
      expect(strip.querySelector('[data-stage="build"]')?.getAttribute('title')).toContain('Build studio-2 passed.');
      expect(strip.querySelector('[data-stage="deploy"] [data-mark]')?.textContent).toBe('9');
      // The page opens on the stage its builds say needs attention: a chip is a tab of the panel.
      expect((await el('[data-release-stage]')).getAttribute('data-release-stage')).toBe('build');
      const build = document.getElementById('release-stage-build');
      expect(build?.getAttribute('aria-selected')).toBe('true');
      expect(build?.getAttribute('aria-controls')).toBe('release-stage-panel');
      expect(document.querySelector('[data-release-overview]')).toBeNull();
      expect(document.querySelector('[data-release-map]')).toBeNull();
    });

    it("draws the server's stages as sent", async () => {
      setUp({
        path: readyPath({
          stages: [
            { id: 'build', number: 6, state: 'done', cause: 'Build studio-2 passed.', tab: 'releases', focus: false },
            { id: 'images', number: 7, state: 'done', cause: '0.2.0 is published.', tab: 'releases', focus: false },
            { id: 'environment', number: 8, state: 'blocked', cause: '1 thing is missing before a deploy to dev.', tab: 'releases', focus: true, action: { kind: 'provide_secret', label: 'Provide it' } },
            { id: 'deploy', number: 9, state: 'todo', cause: 'Waits for the steps before it.', tab: 'releases', focus: false },
          ],
        }),
      });
      render(<ReleasesScreen bridge={null} />);
      await waitFor(() => expect(document.querySelector('[data-stage="environment"]')?.getAttribute('data-stage-state')).toBe('blocked'));
      expect(document.querySelector('[data-focus]')?.getAttribute('data-stage')).toBe('environment');
      // Picking it shows its stage under the strip, and its cause on the line.
      fireEvent.click(document.querySelector('[data-stage="environment"]') as HTMLElement);
      expect((await el('[data-release-stage]')).getAttribute('data-release-stage')).toBe('environment');
      expect(document.querySelector('[data-stage-detail]')?.textContent).toContain('1 thing is missing');
      // Its action is the screen's own: the Environment stage, where a secret is given.
      fireEvent.click(await el('[data-stage-action="provide_secret"]'));
      expect((await el('[data-release-stage]')).getAttribute('data-release-stage')).toBe('environment');
    });

    it('shows one stage at a time and keeps the stage in the address', async () => {
      render(<ReleasesScreen bridge={null} />);
      await openStage('environment');
      expect(document.querySelector('[data-stage-panel="build"]')).toBeNull();
      expect(window.location.search).toContain('rel.stage=environment');
      await openStage('deploy');
      expect(document.querySelector('[data-stage-panel="environment"]')).toBeNull();
      expect(window.location.search).toContain('rel.stage=deploy');
    });

    it('opens on the stage, the build and the environment the address names', async () => {
      window.history.replaceState(null, '', '/?screen=releases;project=p1&rel.stage=images&rel.build=studio-2');
      render(<ReleasesScreen bridge={null} />);
      const panel = await el('[data-release-stage="images"]');
      await waitFor(() => expect(panel.querySelector('[data-images-build]')?.getAttribute('data-images-build')).toBe('studio-2'));
      expect(panel.querySelector('[data-build-chart]')?.textContent).toContain('oci://ghcr.io/acme/charts/shop:0.2.0');
      expect(panel.querySelector('[data-images-fits]')?.textContent).toBe('images_fits_count_many 2');
    });

    it('Can go to opens Environment on the environments that take the images', async () => {
      setUp({
        extraEnvironments: [
          { environment: env({ id: 'e-research', name: 'research-ml', kind: 'research', research_project: 'rp', project_id: 'p1' }), namespace: 'shop' },
        ],
      });
      window.history.replaceState(null, '', '/?rel.stage=images&rel.build=studio-2');
      render(<ReleasesScreen bridge={null} />);
      fireEvent.click(await el('[data-images-fits="2"]'));
      const envs = await el('[data-release-stage="environment"]');
      expect(window.location.search).toContain('rel.envs.f.fits=yes');
      await waitFor(() =>
        expect([...envs.querySelectorAll('[data-ladder-row]')].map((r) => r.getAttribute('data-ladder-row'))).toEqual(['dev', 'prod'])
      );
    });
  });

  describe('targets and deploys from the path', () => {
    const asked = (name: string) => calls.filter((c) => c.name === name).length;

    it('takes them from the path answer and does not read them again', async () => {
      setUp({ carry: true });
      render(<ReleasesScreen bridge={null} />);
      await el('[data-stage="deploy"]');
      expect(calls.find((c) => c.name === 'projectPath')?.args).toEqual([
        { projectId: 'p1', include: 'targets,deployments' },
      ]);
      expect(asked('targets')).toBe(0);
      expect(asked('deployments')).toBe(0);
    });

    it('reads them on their own from a backend whose path does not carry them', async () => {
      render(<ReleasesScreen bridge={null} />);
      await el('[data-stage="deploy"]');
      expect(asked('targets')).toBe(1);
      expect(asked('deployments')).toBe(1);
    });

    it('reads them on their own when the path fails and shows an unreadable deployment history', async () => {
      Object.assign(service, {
        projectPath: read('projectPath', new Error('path is down')),
        deployments: read('deployments', new Error('deploys are down')),
      });
      render(<ReleasesScreen bridge={null} />);
      expect(await screen.findByText(/release_deployments_unavailable/)).toBeTruthy();
      expect(screen.getByText(/deploys are down/)).toBeTruthy();
      expect(asked('targets')).toBe(1);
      expect(asked('deployments')).toBe(1);
    });

    it('a 404 from the targets is a deployment without environments, not an error', async () => {
      Object.assign(service, {
        projectPath: read('projectPath', new Error('path is down')),
        targets: read('targets', Object.assign(new Error('not found'), { response: { status: 404 } })),
      });
      render(<ReleasesScreen bridge={null} />);
      expect(await screen.findByText('no_environments_here')).toBeTruthy();
    });
  });

  it('a missing secret is a checklist item on Environment, and Provide it stays there on its environment', async () => {
    setUp({
      path: readyPath({
        current: 'environment',
        steps: [
          {
            id: 'environment',
            state: 'blocked',
            reason: '1 thing is missing before a deploy to dev.',
            environment_id: 'e-dev',
            checklist: [
              { code: 'PROFILE_BOUND', text: 'A profile is bound to dev.', done: true },
              {
                code: 'SECRET',
                text: 'The product needs the secret SMTP_PASSWORD in dev.',
                done: false,
                action: { kind: 'provide_secret', label: 'Provide it', key: 'SMTP_PASSWORD', environment_id: 'e-dev' },
              },
            ],
            action: { kind: 'provide_secret', label: 'Provide it', key: 'SMTP_PASSWORD', environment_id: 'e-dev' },
          },
        ],
      }),
    });
    render(<ReleasesScreen bridge={null} />);
    await openStage('environment');
    const missing = await el('[data-path-checklist] [data-check="SECRET"]');
    expect(missing.getAttribute('data-check-done')).toBeNull();
    expect(missing.textContent).toContain('SMTP_PASSWORD');
    fireEvent.click(missing.querySelector('[data-path-action="provide_secret"]') as HTMLElement);
    expect(await el('[data-environment-chosen="dev"] [data-environment-config="dev"]')).toBeTruthy();
    expect(window.location.search).toContain('rel.env=e-dev');
  });

  describe('a deploy the address names (#1054)', () => {
    afterEach(() => window.history.replaceState(null, '', '/'));

    it('opens that deploy with its cause and log, as the Inbox links it', async () => {
      const id = '0b1f5c2a-6f0e-4d7e-9a43-2f5e8c1d9b10';
      setUp();
      service.deployment = read(
        'deployment',
        deployment({
          id,
          state: 'failed',
          research: true,
          outcome: 'the Constructor Research connection cannot be used: invalid_grant',
          cause: {
            code: 'RESEARCH_SIGN_IN_EXPIRED',
            summary: 'Your sign-in ran out.',
            lines: ['invalid_grant'],
            actions: [{ kind: 'sign_in', label: 'Sign in again' }],
          },
        })
      );
      window.history.replaceState(null, '', `/?screen=releases;org=o1;project=p1&deployment=${id}`);
      render(<ReleasesScreen bridge={null} />);
      const detail = await waitFor(() => {
        const d = document.querySelector(`[data-deployment-detail="${id}"] [data-failure-cause]`);
        if (!d) throw new Error('not yet');
        return d;
      });
      expect(detail.getAttribute('data-failure-cause')).toBe('RESEARCH_SIGN_IN_EXPIRED');
      expect(calls.find((c) => c.name === 'deployment')?.args).toEqual([{ projectId: 'p1', id }]);
      fireEvent.click(detail.querySelector('[data-path-action="sign_in"]') as HTMLElement);
      expect(openScreen).toHaveBeenCalledWith(null, '/connections');
    });
  });

  describe('where each environment runs', () => {
    const researchEnv = {
      environment: env({
        id: 'e-research',
        name: 'research-ml',
        kind: 'research',
        connection_id: 'c-research',
        research_project: 'rp',
        research_hardware: 'gpu',
        project_id: 'p1',
      }),
      namespace: 'shop-research-ml',
    };
    const kit = { research_kit: true, research: { state: 'signed_in' as const, connection_id: 'c-research' } };
    const rows = (root: ParentNode) => [...root.querySelectorAll('[data-ladder-row]')].map((r) => r.getAttribute('data-ladder-row'));
    const rowOf = (name: string) => document.querySelector(`[data-ladder-row="${name}"]`)?.closest('tr') as HTMLElement;

    it('lists every environment on the shared grid, Kubernetes first, each with where it runs', async () => {
      setUp({ path: readyPath(kit), extraEnvironments: [researchEnv] });
      render(<ReleasesScreen bridge={null} />);
      const envs = await openStage('environment');
      await waitFor(() => expect(rows(envs)).toEqual(['dev', 'prod', 'research-ml']));
      const dev = rowOf('dev');
      expect(dev.querySelector('[data-environment-kind]')?.getAttribute('data-environment-kind')).toBe('kubernetes');
      await waitFor(() => expect(rowOf('dev').querySelector('[data-environment-target="kubernetes"]')?.textContent).toContain('Acme cluster'));
      expect(rowOf('dev').textContent).toContain('shop-dev');
      const research = rowOf('research-ml');
      expect(research.querySelector('[data-environment-kind]')?.getAttribute('data-environment-kind')).toBe('research');
      // studio-2 has a chart and no Research images: the Research row says so.
      expect(research.querySelector('[data-ladder-fit]')?.getAttribute('data-ladder-fit')).toBe('research_only');
      await waitFor(() => expect(rowOf('research-ml').querySelector('[data-environment-target="research"]')?.textContent).toContain('ML team'));
      await waitFor(() => expect(rowOf('research-ml').querySelector('[data-environment-target="research"]')?.textContent).toContain('GPU'));
      expect(rowOf('research-ml').textContent).toContain('Research account');
      // The search narrows the list; a row's click chooses it.
      fireEvent.change(screen.getByPlaceholderText('search_environments'), { target: { value: 'research' } });
      await waitFor(() => expect(rows(envs)).toEqual(['research-ml']));
      fireEvent.click(rowOf('research-ml'));
      await waitFor(() => expect(window.location.search).toContain('rel.env=e-research'));
      expect(await el('[data-environment-chosen="research-ml"] [data-ladder-detail="research-ml"]')).toBeTruthy();
    });

    it('says how to get a Research environment when the kit applies and there is none', async () => {
      setUp({ path: readyPath(kit) });
      render(<ReleasesScreen bridge={null} />);
      await openStage('environment');
      expect((await el('[data-releases-empty="research"]')).textContent).toContain('group_research_empty');
    });

    it('without the kit says nothing of Research', async () => {
      render(<ReleasesScreen bridge={null} />);
      const envs = await openStage('environment');
      await waitFor(() => expect(rows(envs)).toEqual(['dev', 'prod']));
      expect(document.querySelector('[data-releases-empty="research"]')).toBeNull();
    });

    it('without a product says why and leaves Choose and Build and run waiting', async () => {
      setUp({
        path: readyPath({
          ...kit,
          current: 'product',
          steps: [
            { id: 'product', state: 'next', reason: 'No product.', checklist: [], action: { kind: 'open_product', label: '' } },
          ],
        }),
      });
      render(<ReleasesScreen bridge={null} />);
      const line = await el('[data-releases-no-product]');
      expect(line.textContent).toContain('no_product_actions');
      await waitFor(() => expect(document.querySelector('[data-stage="build"]')?.getAttribute('data-stage-state')).toBe('blocked'));
      expect(document.querySelector('[data-release-stage]')?.getAttribute('data-release-stage')).toBe('build');
      expect(((await el('[data-research-open]')) as HTMLButtonElement).disabled).toBe(true);
      await openStage('environment');
      const choose = (await el('[data-ladder-choose]')) as HTMLButtonElement;
      expect(choose.disabled).toBe(true);
      expect(choose.title).toBe('no_product_short');
      fireEvent.click(line.querySelector('[data-path-action="open_product"]') as HTMLElement);
      expect(openScreen).toHaveBeenCalledWith(null, '/product');
    });

    it('says what Builds and History will hold when there is nothing yet', async () => {
      setUp({ deployments: [], noBuilds: true });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      await waitFor(() => expect(document.querySelector('[data-releases-empty="builds"]')?.textContent).toContain('builds_empty'));
      await openStage('deploy');
      expect((await el('[data-releases-empty="history"]')).textContent).toContain('history_empty');
    });
  });
});
