import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DependencyMap, MapNode } from '../../api/types';

const { service, project } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  project: { value: 'p1' as string | null },
}));

vi.mock('../../i18n', () => {
  const t = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
  return { useDependencyMapTranslations: () => ({ t, loading: false }) };
});
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
  useSharedProperty: () => project.value,
}));

import { DependencyMapScreen } from './DependencyMapScreen';

const node = (id: string, kind: MapNode['kind'], name: string, extra: Partial<MapNode> = {}): MapNode => ({
  id,
  kind,
  name,
  repo: 'shop',
  path: id.split(':')[2] ?? '',
  stack: [],
  how: [],
  infrastructure: [],
  build: [],
  deploy: [],
  environments: [],
  files: [],
  facts: [],
  external: [],
  external_count: 0,
  ...extra,
});

const MAP: DependencyMap = {
  project_id: 'p1',
  summary: {
    title: 'Acme Shop',
    text: 'Acme Shop is an online store.',
    source: { repo: 'shop', path: 'README.md', role: 'readme' },
    docs: [],
  },
  overview: ['2 repositories: acme/shop, acme/infra', 'Runs on PostgreSQL (1 user)'],
  repositories: [
    { dir: 'shop', full_path: 'acme/shop', commit: 'c1', synced: true, truncated: false },
    { dir: 'infra', full_path: 'acme/infra', commit: null, synced: false, truncated: false },
  ],
  nodes: [
    node('repo:shop', 'repository', 'acme/shop', { stack: ['Rust', 'TypeScript'], facts: ['1 service, 1 library'] }),
    node('unit:shop:apps/web', 'service', '@acme/web', {
      stack: ['TypeScript', 'React', 'Docker'],
      built_as: 'container image (apps/web/Dockerfile)',
      how: ['Built as a container image (apps/web/Dockerfile)', 'Deployed by the Helm chart web'],
      infrastructure: ['PostgreSQL'],
      environments: ['prod'],
      build: [{ repo: 'shop', path: 'apps/web/Dockerfile', role: 'dockerfile' }],
      deploy: [{ repo: 'shop', path: 'deploy/web/Chart.yaml', role: 'chart' }],
      external: ['react'],
      external_count: 1,
    }),
    node('unit:shop:packages/ui', 'library', '@acme/ui'),
    node('chart:shop:deploy/web', 'chart', 'web'),
    node('repo:infra', 'repository', 'acme/infra', { repo: 'infra' }),
    node('ci:acme/ci/deploy-web@2', 'ci-definition', 'acme/ci/deploy-web', { repo: '', path: 'acme/ci/deploy-web@2' }),
    node('infra:postgresql', 'infrastructure', 'PostgreSQL', { repo: '', path: 'postgresql' }),
  ],
  edges: [
    { from: 'unit:shop:apps/web', to: 'unit:shop:packages/ui', kind: 'depends-on', via: 'package.json: @acme/ui' },
    { from: 'unit:shop:apps/web', to: 'chart:shop:deploy/web', kind: 'deployed-by', via: 'values image web' },
    { from: 'unit:shop:apps/web', to: 'infra:postgresql', kind: 'uses', via: 'package.json: pg' },
  ],
};

const answer = (value: unknown) => ({
  fetch: () => (value instanceof Error ? Promise.reject(value) : Promise.resolve(value)),
});

describe('Project › Dependency map', () => {
  beforeEach(() => {
    project.value = 'p1';
    service.map = vi.fn(() => answer(MAP));
  });

  it("draws the project's summary, its repositories and their parts", async () => {
    render(<DependencyMapScreen />);
    expect(await screen.findByText('Acme Shop')).toBeTruthy();
    expect(screen.getByText('Acme Shop is an online store.')).toBeTruthy();
    expect(service.map).toHaveBeenCalledWith({ projectId: 'p1' });
    const shop = document.querySelector('[data-repository="shop"]') as HTMLElement;
    expect(within(shop).getByText('acme/shop')).toBeTruthy();
    expect(within(shop).getByText('@acme/web')).toBeTruthy();
    expect(within(shop).getByText('@acme/ui')).toBeTruthy();
    expect(within(shop).getByText('web')).toBeTruthy();
    // A repository not synced yet is named, and has no lanes.
    expect(screen.getByText(/unsynced/).textContent).toContain('acme/infra');
    const infra = document.querySelector('[data-repository="infra"]') as HTMLElement;
    expect(within(infra).queryByText('runs')).toBeNull();
    // The project in short, and what is shared across its repositories.
    const overview = document.querySelector('[data-overview]') as HTMLElement;
    expect(within(overview).getByText('Runs on PostgreSQL (1 user)')).toBeTruthy();
    const common = document.querySelector('[data-shared]') as HTMLElement;
    expect(within(common).getByText('acme/ci/deploy-web')).toBeTruthy();
    expect(within(common).getByText('PostgreSQL')).toBeTruthy();
    expect(within(shop).getByText('container image (apps/web/Dockerfile)')).toBeTruthy();
  });

  it('opens a part: how it is built and deployed, and what it is related to', async () => {
    render(<DependencyMapScreen />);
    fireEvent.click(await screen.findByText('@acme/web'));
    const detail = document.querySelector('[data-detail="unit:shop:apps/web"]') as HTMLElement;
    expect(within(detail).getByText('shop › apps/web/Dockerfile')).toBeTruthy();
    expect(within(detail).getByText('shop › deploy/web/Chart.yaml')).toBeTruthy();
    expect(within(detail).getByText('package.json: @acme/ui')).toBeTruthy();
    expect(within(detail).getByText('values image web')).toBeTruthy();
    expect(within(detail).getByText('react')).toBeTruthy();
    // What building it makes, how it ships, what it needs.
    const how = detail.querySelector('[data-how]') as HTMLElement;
    expect(within(how).getByText('Deployed by the Helm chart web')).toBeTruthy();
    expect(within(detail).getByText('package.json: pg')).toBeTruthy();
    expect(within(detail).getAllByText('PostgreSQL').length).toBe(2);
    // Its neighbours are highlighted; the selection is pressed.
    const ui = document.querySelector('[data-node="unit:shop:packages/ui"]') as HTMLElement;
    expect(ui.className).toContain('related');
    expect(document.querySelector('[data-node="unit:shop:apps/web"]')?.getAttribute('aria-pressed')).toBe('true');
    // Following a relation opens the other part.
    fireEvent.click(within(detail).getByRole('button', { name: '@acme/ui' }));
    expect(document.querySelector('[data-detail="unit:shop:packages/ui"]')).toBeTruthy();
  });

  it('says why the map could not be read, and reads again', async () => {
    service.map = vi.fn(() => answer(new Error('no such project')));
    render(<DependencyMapScreen />);
    expect(await screen.findByText('no such project')).toBeTruthy();
    service.map = vi.fn(() => answer(MAP));
    fireEvent.click(screen.getByText('retry'));
    await waitFor(() => expect(screen.getByText('Acme Shop')).toBeTruthy());
  });

  it('asks for a project when none is open, and for repositories when it has none', async () => {
    project.value = null;
    const { unmount } = render(<DependencyMapScreen />);
    expect(screen.getByText('no_project')).toBeTruthy();
    unmount();
    project.value = 'p1';
    service.map = vi.fn(() =>
      answer({ ...MAP, summary: null, overview: [], repositories: [], nodes: [], edges: [] }),
    );
    render(<DependencyMapScreen />);
    expect(await screen.findByText('empty_title')).toBeTruthy();
  });
});
