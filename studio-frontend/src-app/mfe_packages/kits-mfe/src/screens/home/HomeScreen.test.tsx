import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import {
  FRONTX_SCREEN_DOMAIN,
  FRONTX_SHARED_PROPERTY_LANGUAGE,
  FRONTX_SHARED_PROPERTY_THEME,
} from '@gears-frontx/react';
import {
  STUDIO_ACTION_PREFERENCE_SET,
  STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION,
  STUDIO_SHARED_PROPERTY_UI_PREFERENCES,
} from '@constructor-studio/mfe-shared';
import { createMfeBridgeFixture } from '@frontx-test-utils/createMfeBridgeFixture';
import { stubResizeObserver } from '@frontx-test-utils/stubResizeObserver';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { useScreenTranslationsMock, useApiQueryMock } = vi.hoisted(() => ({
  useScreenTranslationsMock: vi.fn(),
  useApiQueryMock: vi.fn(),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: {
    getService: () => ({
      catalog: {},
      // Platform › Kits reads the platform's shelf (#1156): empty.
      platformShelf: { fetch: () => Promise.resolve({ items: [], total: 0 }) },
      // Nothing installed yet, wherever it is asked.
      installed: () => ({
        fetch: () => Promise.resolve({ organization_id: 'org-1', base: [], organization: [], project: [], effective: [] }),
      }),
    }),
  },
  useApiQuery: useApiQueryMock,
}));

vi.mock('../../i18n', () => ({
  useHomeTranslations: useScreenTranslationsMock,
}));

import { HomeScreen } from './HomeScreen';

// The kit's DataGrid measures its table.
stubResizeObserver();

/** What the SDLC kit brings, as the catalogue answers it with `include=contents`. */
const SDLC_DETAIL = {
  kit: { slug: 'sdlc' },
  manifest: '.cf-studio-kit.toml',
  contents: {
    screens: [{ kind: 'tab', level: 'project', label: 'Tests', route: '/tests', slot: null }],
    types: [],
    rules: [],
    functions: [],
    services: [],
    inbox: [],
    mcp_tools: [{ name: 'kits_describe', description: 'what a kit brings' }],
    permissions: { reads: ['studio-artifact-ingest runs'], writes: [], listens: [] },
    material: [{ path: 'templates/', description: 'artifact templates' }],
    kinds: ['PRD', 'ADR'],
    docs: [],
  },
};

// Neutral fixture values — test-controlled, not tied to any template placeholder.
const TEST_THEME = 'smoke-theme';
const TEST_LANGUAGE = 'en';
const TEST_DOMAIN_ID = 'smoke-domain';
const TEST_INSTANCE_ID = 'smoke-instance';

const SDLC = {
  slug: 'sdlc',
  name: 'SDLC',
  description: 'How a project goes from spec to release',
  publisher: 'Constructor',
  visibility: 'public',
  source: 'official',
  repository_url: 'https://github.com/example/sdlc',
  default_version: 'v1.2.0',
  manifest_path: '.cf-studio-kit.toml',
  shelf: 'official',
  levels: ['project'],
  icon: 'lucide:workflow',
  kind: 'material',
  brings: ['material'],
};

describe('HomeScreen', () => {
  beforeEach(() => {
    useScreenTranslationsMock.mockReturnValue({ t: Object.assign((key: string) => key, { count: (key: string) => key }), loading: false });
    useApiQueryMock.mockReturnValue({
      isLoading: false,
      isError: false,
      data: { total: 1, items: [SDLC], details: [SDLC_DETAIL] },
    });
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  it('renders the localized title, description, and a row per catalogue kit with its icon', async () => {
    const { bridge } = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [FRONTX_SHARED_PROPERTY_THEME]: TEST_THEME,
        [FRONTX_SHARED_PROPERTY_LANGUAGE]: TEST_LANGUAGE,
      },
    });

    const { container } = render(<HomeScreen bridge={bridge} />);

    // The key-echoing translation mock makes the i18n keys directly assertable.
    expect(await screen.findByText('title')).toBeTruthy();
    // The scope's description is the help behind the title's "?".
    expect(screen.getByRole('button', { name: 'help_label' })).toBeTruthy();
    // The table is the default view: the kit's row, with its icon, version and the search.
    const name = await screen.findByRole('button', { name: 'SDLC' });
    const row = name.closest('tr')!;
    expect(row).toBeTruthy();
    expect(within(row).getByText('v1.2.0')).toBeTruthy();
    expect(row.querySelector('[data-kit-icon="lucide:workflow"]')).toBeTruthy();
    expect(screen.getByPlaceholderText('search')).toBeTruthy();
    // The Kit type column: a short label, its tier explained in the tooltip.
    expect(screen.getAllByText('col_kind').length).toBeGreaterThan(0);
    const kind = row.querySelector('[data-kit-kind="material"]') as HTMLElement;
    expect(within(kind).getByText('kind_material')).toBeTruthy();
    expect(kind.getAttribute('title')).toBe('kind_material_hint');

    // An unknown host theme bridges to the kit's light scope.
    expect((container.firstChild as HTMLElement).getAttribute('data-theme')).toBe('light');
  });

  it('draws the tiles the person chose, with the icon a kit bundles, and remembers a switch', async () => {
    const fixture = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [FRONTX_SHARED_PROPERTY_THEME]: TEST_THEME,
        [FRONTX_SHARED_PROPERTY_LANGUAGE]: TEST_LANGUAGE,
        [STUDIO_SHARED_PROPERTY_UI_PREFERENCES]: { 'mfe.kits.view': 'tiles' } as never,
      },
    });
    useApiQueryMock.mockReturnValue({
      isLoading: false,
      isError: false,
      data: {
        total: 1,
        items: [
          {
            ...SDLC,
            icon: 'mfe/sdlc/icon.svg',
            icon_url: '/cf/studio-kits/v1/kits/sdlc/v1.2.0/mfe/grant/sdlc/icon.svg',
          },
        ],
      },
    });
    render(<HomeScreen bridge={fixture.bridge} />);
    // The card carries the kit's type and bundled SVG.
    const tile = await waitFor(() => {
      const found = document.querySelector('[data-kit-tiles] [data-kit="sdlc"]');
      expect(found).toBeTruthy();
      return found as HTMLElement;
    });
    expect(tile.querySelector('[data-kit-kind="material"]')).toBeTruthy();
    expect(tile.querySelector('img')?.getAttribute('src')).toBe(
      '/cf/studio-kits/v1/kits/sdlc/v1.2.0/mfe/grant/sdlc/icon.svg'
    );
    // Back to the table: the shell is asked to remember it (the table is the default, so it forgets).
    fireEvent.click(screen.getByLabelText('Table view'));
    await waitFor(() =>
      expect(fixture.executeActionsChain).toHaveBeenCalledWith({
        action: {
          type: STUDIO_ACTION_PREFERENCE_SET,
          target: FRONTX_SCREEN_DOMAIN,
          payload: { key: 'mfe.kits.view', value: '' },
        },
      })
    );
    expect(await screen.findByRole('button', { name: 'SDLC' })).toBeTruthy();
    expect(document.querySelector('[data-kit-tiles]')).toBeNull();
  });

  it('marks a kit the deployment does not run, and offers no install of it, saying why', async () => {
    useApiQueryMock.mockReturnValue({
      isLoading: false,
      isError: false,
      data: {
        total: 2,
        items: [
          { ...SDLC, available_in_deployment: false },
          { ...SDLC, slug: 'compete', name: 'Competitive Analysis', available_in_deployment: true },
        ],
      },
    });
    const { bridge } = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION]: { id: 'org-1', name: 'Acme' } as never,
      },
    });
    render(<HomeScreen bridge={bridge} />);
    const off = (await screen.findByRole('button', { name: 'SDLC' })).closest('tr')!;
    const on = screen.getByRole('button', { name: 'Competitive Analysis' }).closest('tr')!;
    expect(within(off).getByText('not_in_deployment')).toBeTruthy();
    expect(within(on).queryByText('not_in_deployment')).toBeNull();
    // On the platform's Kits tab the install action is "make a base kit".
    const install = await within(off).findByRole('button', { name: 'make_base' });
    expect((install as HTMLButtonElement).disabled).toBe(true);
    expect(install.getAttribute('title')).toBe('not_in_deployment_reason');
    expect(within(off).getByText('not_in_deployment_reason')).toBeTruthy();
    expect((within(on).getByRole('button', { name: 'make_base' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('filters the kits by the search', async () => {
    useApiQueryMock.mockReturnValue({
      isLoading: false,
      isError: false,
      data: {
        total: 2,
        items: [SDLC, { ...SDLC, slug: 'compete', name: 'Competitive Analysis', icon: 'lucide:scale' }],
      },
    });
    const { bridge } = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [FRONTX_SHARED_PROPERTY_THEME]: TEST_THEME,
        [FRONTX_SHARED_PROPERTY_LANGUAGE]: TEST_LANGUAGE,
      },
    });
    render(<HomeScreen bridge={bridge} />);
    expect(await screen.findByRole('button', { name: 'Competitive Analysis' })).toBeTruthy();
    fireEvent.change(screen.getByPlaceholderText('search'), { target: { value: 'compet' } });
    await waitFor(() => expect(screen.queryByRole('button', { name: 'SDLC' })).toBeNull());
    expect(screen.getByRole('button', { name: 'Competitive Analysis' })).toBeTruthy();
  });

  it('groups visible tiles and keeps the category filter when switching to the table', async () => {
    const kits = [
      SDLC,
      { ...SDLC, slug: 'compete', name: 'Competitive Analysis' },
      { ...SDLC, slug: 'team-notes', name: 'Team Notes', shelf: 'organization' },
    ];
    useApiQueryMock.mockReturnValue({ isLoading: false, isError: false, data: { items: kits, total: kits.length } });
    const { bridge } = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [STUDIO_SHARED_PROPERTY_UI_PREFERENCES]: { 'mfe.kits.view': 'tiles' } as never,
      },
    });
    render(<HomeScreen bridge={bridge} />);

    const other = await screen.findByRole('region', { name: 'category_other' });
    expect(within(other).getByRole('button', { name: 'Team Notes' })).toBeTruthy();
    expect(screen.getAllByRole('region').map((section) => section.getAttribute('aria-label'))).toEqual([
      'category_planning', 'category_research', 'category_other',
    ]);

    fireEvent.click(screen.getByText('filter_category'));
    fireEvent.click(await screen.findByText('category_research', { selector: 'button, [role="option"], label, span' }));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'category_other' })).toBeNull());
    expect(screen.queryByRole('region', { name: 'category_planning' })).toBeNull();

    fireEvent.click(screen.getByLabelText('Table view'));
    await waitFor(() => expect(document.querySelector('[data-kit-tiles]')).toBeNull());
    expect(screen.getByRole('button', { name: 'Competitive Analysis' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'SDLC' })).toBeNull();
    expect(within(screen.getByRole('row', { name: /Competitive Analysis/ })).getByText('category_research')).toBeTruthy();
  });

  it.each(['dark', 'dracula', 'dracula-large'])(
    'bridges the %s host theme to the kit dark scope',
    (hostTheme) => {
      const { bridge } = createMfeBridgeFixture({
        domainId: TEST_DOMAIN_ID,
        instanceId: TEST_INSTANCE_ID,
        initialProperties: {
          [FRONTX_SHARED_PROPERTY_THEME]: hostTheme,
          [FRONTX_SHARED_PROPERTY_LANGUAGE]: TEST_LANGUAGE,
        },
      });

      const { container } = render(<HomeScreen bridge={bridge} />);

      expect((container.firstChild as HTMLElement).getAttribute('data-theme')).toBe('dark');
    }
  );

  it('renders the translation-loading skeleton before localized content is ready', () => {
    useScreenTranslationsMock.mockReturnValue({ t: Object.assign((key: string) => key, { count: (key: string) => key }), loading: true });

    const { bridge } = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [FRONTX_SHARED_PROPERTY_THEME]: TEST_THEME,
        [FRONTX_SHARED_PROPERTY_LANGUAGE]: TEST_LANGUAGE,
      },
    });

    const { container } = render(<HomeScreen bridge={bridge} />);

    expect(container.querySelector('[data-page-loading]')).toBeTruthy();
    expect(screen.queryByText('title')).toBeNull();
  });

  it('re-reads current properties when the host swaps the bridge instance', async () => {
    const first = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [FRONTX_SHARED_PROPERTY_THEME]: TEST_THEME,
        [FRONTX_SHARED_PROPERTY_LANGUAGE]: 'en',
      },
    });
    const second = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [FRONTX_SHARED_PROPERTY_THEME]: 'swapped-theme',
        [FRONTX_SHARED_PROPERTY_LANGUAGE]: 'ar',
      },
    });
    const host = document.createElement('div');
    const shadowRoot = host.attachShadow({ mode: 'open' });
    const mountNode = document.createElement('div');
    shadowRoot.appendChild(mountNode);
    document.body.appendChild(host);
    const shadowQueries = within(mountNode);

    const { rerender } = render(<HomeScreen bridge={first.bridge} />, {
      container: mountNode,
    });

    expect(await shadowQueries.findByText('title')).toBeTruthy();
    expect(host.dir).toBe('ltr');

    rerender(<HomeScreen bridge={second.bridge} />);

    // The new bridge's current language is re-read during render — its
    // subscriptions only deliver future changes and never fire here.
    expect(host.dir).toBe('rtl');

    // Theme, language, the organization and the project in scope (the installer reads them),
    // and the remembered view (table or tiles).
    // The old bridge's subscriptions were torn down and re-registered on the
    // new instance.
    expect(first.unsubscriptions).toHaveLength(5);
    for (const { unsubscribe } of first.unsubscriptions) {
      expect(unsubscribe).toHaveBeenCalledTimes(1);
    }
    expect(second.subscribeToProperty).toHaveBeenCalledTimes(5);

    host.remove();
  });

  it('reacts to bridge language updates and unsubscribes on unmount', async () => {
    const bridgeFixture = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [FRONTX_SHARED_PROPERTY_THEME]: TEST_THEME,
        [FRONTX_SHARED_PROPERTY_LANGUAGE]: TEST_LANGUAGE,
      },
    });
    const host = document.createElement('div');
    const shadowRoot = host.attachShadow({ mode: 'open' });
    const mountNode = document.createElement('div');
    shadowRoot.appendChild(mountNode);
    document.body.appendChild(host);
    const shadowQueries = within(mountNode);

    const { unmount } = render(<HomeScreen bridge={bridgeFixture.bridge} />, {
      container: mountNode,
    });

    expect(await shadowQueries.findByText('title')).toBeTruthy();
    expect(host.dir).toBe('ltr');

    act(() => {
      bridgeFixture.setProperty(FRONTX_SHARED_PROPERTY_LANGUAGE, 'ar');
      bridgeFixture.setProperty(FRONTX_SHARED_PROPERTY_THEME, 'dark');
    });

    expect(host.dir).toBe('rtl');
    expect((mountNode.firstChild as HTMLElement).getAttribute('data-theme')).toBe('dark');

    act(() => {
      bridgeFixture.setProperty(FRONTX_SHARED_PROPERTY_LANGUAGE, 'en');
      bridgeFixture.setProperty(FRONTX_SHARED_PROPERTY_THEME, 'light');
    });

    expect(host.dir).toBe('ltr');
    expect((mountNode.firstChild as HTMLElement).getAttribute('data-theme')).toBe('light');

    unmount();
    // Theme, language, the organization, the project in scope and the remembered view.

    expect(bridgeFixture.unsubscriptions).toHaveLength(5);
    for (const { unsubscribe } of bridgeFixture.unsubscriptions) {
      expect(unsubscribe).toHaveBeenCalledTimes(1);
    }

    host.remove();
  });

  it('says on the card what the kit brings, and opens its page with every section and the icon', async () => {
    const { bridge } = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: {
        [FRONTX_SHARED_PROPERTY_THEME]: TEST_THEME,
        [FRONTX_SHARED_PROPERTY_LANGUAGE]: TEST_LANGUAGE,
        [STUDIO_SHARED_PROPERTY_UI_PREFERENCES]: { 'mfe.kits.view': 'tiles' } as never,
      },
    });
    render(<HomeScreen bridge={bridge} />);
    // The card's one line, from the kit's contents.
    expect(await screen.findByText(/sum_screens/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'SDLC' }));
    // The page: one block per manifest section, an empty one says so.
    expect(await screen.findByText('sec_screens')).toBeTruthy();
    expect(screen.getByRole('link', { name: 'github.com/example/sdlc' }).getAttribute('href')).toBe(
      'https://github.com/example/sdlc'
    );
    // The kit page carries the icon beside its name.
    expect(document.querySelector('[data-kit-detail="sdlc"] [data-kit-icon="lucide:workflow"]')).toBeTruthy();
    expect(screen.getByText('sec_permissions')).toBeTruthy();
    // The tool, among the agent's items and again in Contents with its description.
    expect(screen.getAllByText('kits_describe')).toHaveLength(2);
    const contents = document.querySelector('[data-kit-block="contents"]') as HTMLElement;
    expect(within(contents).getByText('what a kit brings')).toBeTruthy();
    expect(within(contents).getByRole('button', { name: 'contents_archive' })).toBeTruthy();
    expect(screen.getByText('templates/')).toBeTruthy();
    expect(screen.getByText('PRD')).toBeTruthy();
    expect(screen.getByText('.cf-studio-kit.toml')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /back/ }));
    expect(await screen.findByRole('button', { name: 'SDLC' })).toBeTruthy();
  });
});

describe('the level a Kits screen is opened on', () => {
  it('is said by the extension the shell mounted', async () => {
    const { scopeOf } = await import('./HomeScreen');
    expect(scopeOf('gts…~constructor_studio.kits.screens.main.v1')).toBe('platform');
    expect(scopeOf('gts…~constructor_studio.kits.screens.organization.v1')).toBe('organization');
    expect(scopeOf('gts…~constructor_studio.kits.screens.project.v1')).toBe('project');
    expect(scopeOf(undefined)).toBe('platform');
  });
});
