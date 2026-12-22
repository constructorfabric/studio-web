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

const {
  useScreenTranslationsMock,
  useApiQueryMock,
  platformShelfMock,
  installedMock,
  refreshShelfKitMock,
  removeShelfKitMock,
  editionMock,
} = vi.hoisted(() => ({
    useScreenTranslationsMock: vi.fn(),
    // The deployment's edition (#1222); none unless a test says.
    editionMock: vi.fn((): Promise<unknown> => Promise.resolve(null)),
    useApiQueryMock: vi.fn(),
    platformShelfMock: vi.fn(),
    installedMock: vi.fn(),
    refreshShelfKitMock: vi.fn(),
    removeShelfKitMock: vi.fn(),
  }));

/** Nothing installed yet, wherever it is asked. */
const NOTHING_INSTALLED = { organization_id: 'org-1', base: [], organization: [], project: [], effective: [] };

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: {
    getService: () => ({
      catalog: {},
      // Platform › Kits reads the platform's shelf (#1156); empty unless a test says.
      platformShelf: { fetch: () => platformShelfMock() },
      // An organization's own shelf: empty here.
      shelf: () => ({ fetch: () => Promise.resolve({ items: [], total: 0 }) }),
      installed: () => ({ fetch: () => installedMock() }),
      edition: { fetch: () => editionMock() },
      refreshShelfKit: (slug: string, organizationId: string | null) => ({
        fetch: () => refreshShelfKitMock(slug, organizationId),
      }),
      removeShelfKit: (slug: string, organizationId: string | null) => ({
        fetch: () => removeShelfKitMock(slug, organizationId),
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
    platformShelfMock.mockResolvedValue({ items: [], total: 0 });
    installedMock.mockResolvedValue(NOTHING_INSTALLED);
    refreshShelfKitMock.mockResolvedValue({});
    removeShelfKitMock.mockResolvedValue(undefined);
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
    // Each kit's section is the one its manifest names; one that names none is other.
    const kits = [
      { ...SDLC, category: 'planning' },
      { ...SDLC, slug: 'compete', name: 'Competitive Analysis', category: 'research' },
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

/** A kit a platform administrator added to the platform's shelf (#1156). */
const OPS = {
  ...SDLC,
  slug: 'ops',
  name: 'Ops',
  source: 'github',
  repository_url: 'https://github.com/acme/kits',
  default_version: '1111111111111111111111111111111111111111',
  manifest_path: 'kits/ops/kit.json',
  shelf: 'platform',
  levels: ['organization', 'project'],
};
const OPS_DETAIL = { ...SDLC_DETAIL, kit: OPS, manifest: 'kit.json' };

describe('Platform › Kits: the platform shelf (#1156)', () => {
  const catalogRefetch = vi.fn();
  beforeEach(() => {
    useScreenTranslationsMock.mockReturnValue({ t: Object.assign((key: string) => key, { count: (key: string) => key }), loading: false });
    catalogRefetch.mockResolvedValue(undefined);
    useApiQueryMock.mockReturnValue({
      isLoading: false,
      isError: false,
      data: { total: 2, items: [SDLC, OPS], details: [SDLC_DETAIL, OPS_DETAIL] },
      refetch: catalogRefetch,
    });
    platformShelfMock.mockResolvedValue({ items: [OPS_DETAIL], total: 1 });
    installedMock.mockResolvedValue(NOTHING_INSTALLED);
    refreshShelfKitMock.mockResolvedValue(OPS_DETAIL);
    removeShelfKitMock.mockResolvedValue(undefined);
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  const renderPlatform = (withOrganization = true) => {
    const { bridge } = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      instanceId: TEST_INSTANCE_ID,
      initialProperties: withOrganization
        ? { [STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION]: { id: 'root', name: 'Platform' } as never }
        : {},
    });
    render(<HomeScreen bridge={bridge} />);
  };

  const rowOf = async (name: string) => (await screen.findByRole('button', { name })).closest('tr')!;

  it('refreshes a platform shelf kit through the platform shelf, then reads the shelf again', async () => {
    renderPlatform();
    const ops = await rowOf('Ops');
    await waitFor(() => expect(ops.querySelector('[data-shelf-refresh]')).toBeTruthy());
    // A kit of the library is not on the shelf: nothing to refresh there.
    // Checked once the shelf has loaded, so the absence means something.
    const sdlc = await rowOf('SDLC');
    expect(sdlc.querySelector('[data-shelf-refresh]')).toBeNull();
    const reads = platformShelfMock.mock.calls.length;
    fireEvent.click(ops.querySelector('[data-shelf-refresh]') as HTMLElement);
    // `null`: the platform's shelf, not an organization's.
    await waitFor(() => expect(refreshShelfKitMock).toHaveBeenCalledWith('ops', null));
    await waitFor(() => expect(platformShelfMock.mock.calls.length).toBeGreaterThan(reads));
    // The catalogue lists the kit too: it is read again.
    await waitFor(() => expect(catalogRefetch).toHaveBeenCalled());
  });

  it('offers the shelf controls to a platform administrator in no organization', async () => {
    renderPlatform(false);
    const ops = await rowOf('Ops');
    await waitFor(() => expect(ops.querySelector('[data-shelf-refresh]')).toBeTruthy());
    expect(ops.querySelector('[data-shelf-remove]')).toBeTruthy();
  });

  it('removes a platform shelf kit that is not a base kit', async () => {
    renderPlatform();
    const ops = await rowOf('Ops');
    await waitFor(() => expect(ops.querySelector('[data-shelf-remove]')).toBeTruthy());
    fireEvent.click(ops.querySelector('[data-shelf-remove]') as HTMLElement);
    await waitFor(() => expect(removeShelfKitMock).toHaveBeenCalledWith('ops', null));
    await waitFor(() => expect(catalogRefetch).toHaveBeenCalled());
  });

  it('keeps a base kit on the shelf: refresh is offered, removal is not', async () => {
    installedMock.mockResolvedValue({
      ...NOTHING_INSTALLED,
      base: [{ kit_slug: 'ops', version: OPS.default_version, shelf: 'platform', kind: 'base', by_default: false }],
    });
    renderPlatform();
    const ops = await rowOf('Ops');
    await waitFor(() => expect(within(ops).getByRole('button', { name: 'remove_base' })).toBeTruthy());
    expect(ops.querySelector('[data-shelf-refresh]')).toBeTruthy();
    expect(ops.querySelector('[data-shelf-remove]')).toBeNull();
  });

  it('marks a kit the edition requires and offers no removal of it, saying why (#1222)', async () => {
    useApiQueryMock.mockReturnValue({
      isLoading: false,
      isError: false,
      data: {
        total: 2,
        items: [SDLC, { ...OPS, required_by_edition: 'glasshouse' }],
        details: [SDLC_DETAIL, OPS_DETAIL],
      },
      refetch: catalogRefetch,
    });
    installedMock.mockResolvedValue({
      ...NOTHING_INSTALLED,
      base: [
        { kit_slug: 'sdlc', version: SDLC.default_version, shelf: 'builtin', kind: 'base', by_default: true },
        {
          kit_slug: 'ops',
          version: OPS.default_version,
          shelf: 'platform',
          kind: 'base',
          by_default: false,
          required_by_edition: 'glasshouse',
        },
      ],
    });
    renderPlatform();
    const ops = await rowOf('Ops');
    const sdlc = await rowOf('SDLC');
    const remove = await within(ops).findByRole('button', { name: 'remove_base' });
    expect((remove as HTMLButtonElement).disabled).toBe(true);
    expect(remove.getAttribute('title')).toBe('required_by_edition_reason');
    expect(ops.querySelector('[data-kit-required-by-edition]')?.textContent).toBe('required_by_edition');
    expect(sdlc.querySelector('[data-kit-required-by-edition]')).toBeNull();
    expect((within(sdlc).getByRole('button', { name: 'remove_base' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('shows each built-in kit\'s level in the deployment\'s edition, and keeps a required one (#1222)', async () => {
    const BUILTIN_A = { ...SDLC, slug: 'guard', name: 'Guard', shelf: 'builtin' };
    const BUILTIN_B = { ...SDLC, slug: 'extra', name: 'Extra', shelf: 'builtin' };
    useApiQueryMock.mockReturnValue({
      isLoading: false,
      isError: false,
      data: { total: 3, items: [BUILTIN_A, BUILTIN_B, OPS], details: [] },
      refetch: catalogRefetch,
    });
    editionMock.mockResolvedValue({
      edition: 'glasshouse',
      levels: ['required', 'default', 'optional'],
      total: 2,
      kits: [
        { slug: 'guard', name: 'Guard', level: 'required', reason: 'the guard keeps the code', runs: true },
        { slug: 'extra', name: 'Extra', level: 'optional', reason: null, runs: true },
      ],
    });
    installedMock.mockResolvedValue({
      ...NOTHING_INSTALLED,
      base: [{ kit_slug: 'guard', version: SDLC.default_version, shelf: 'builtin', kind: 'base', by_default: true }],
    });
    renderPlatform();
    const guard = await rowOf('Guard');
    await waitFor(() => expect(guard.querySelector('[data-kit-edition-level]')).toBeTruthy());
    const level = guard.querySelector('[data-kit-edition-level]') as HTMLElement;
    expect(level.getAttribute('data-kit-edition-level')).toBe('required');
    expect(level.textContent).toBe('edition_level_required');
    expect(level.getAttribute('title')).toBe('the guard keeps the code');
    // Required by the edition: its base kit is not removed here.
    const remove = await within(guard).findByRole('button', { name: 'remove_base' });
    expect((remove as HTMLButtonElement).disabled).toBe(true);
    const extra = await rowOf('Extra');
    expect(extra.querySelector('[data-kit-edition-level]')?.getAttribute('data-kit-edition-level')).toBe('optional');
    // A shelf kit is no kit of the edition.
    const ops = await rowOf('Ops');
    expect(ops.querySelector('[data-kit-edition-level]')).toBeNull();
  });

  it('shows the refusal the gear answers', async () => {
    refreshShelfKitMock.mockRejectedValue(new Error('the repository cannot be read'));
    renderPlatform();
    const ops = await rowOf('Ops');
    await waitFor(() => expect(ops.querySelector('[data-shelf-refresh]')).toBeTruthy());
    fireEvent.click(ops.querySelector('[data-shelf-refresh]') as HTMLElement);
    expect(await within(ops).findByText('the repository cannot be read')).toBeTruthy();
  });
});

describe('Organization › Kits: a kit the edition requires (#1222)', () => {
  /** SDLC and Ops, as the catalogue lists them; `required` names the ones the edition requires. */
  const catalogWith = (...required: string[]) => {
    const mark = <K extends { slug: string }>(k: K) =>
      required.includes(k.slug) ? { ...k, required_by_edition: 'glasshouse' } : k;
    useApiQueryMock.mockReturnValue({
      isLoading: false,
      isError: false,
      data: { total: 2, items: [mark(SDLC), mark(OPS)], details: [SDLC_DETAIL, OPS_DETAIL] },
      refetch: vi.fn().mockResolvedValue(undefined),
    });
  };
  const installation = (slug: string, kind: 'base' | 'organization', extra: Record<string, unknown> = {}) => ({
    kit_slug: slug,
    version: 'v1',
    shelf: 'official',
    kind,
    ...extra,
  });

  beforeEach(() => {
    useScreenTranslationsMock.mockReturnValue({ t: Object.assign((key: string) => key, { count: (key: string) => key }), loading: false });
    platformShelfMock.mockResolvedValue({ items: [], total: 0 });
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  const renderOrganization = () => {
    const { bridge } = createMfeBridgeFixture({
      domainId: TEST_DOMAIN_ID,
      // The extension the shell mounted says the level.
      instanceId: 'gts…~constructor_studio.kits.screens.organization.v1',
      initialProperties: { [STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION]: { id: 'org-1', name: 'Acme' } as never },
    });
    render(<HomeScreen bridge={bridge} />);
  };
  const rowOf = async (name: string) => (await screen.findByRole('button', { name })).closest('tr')!;
  const removal = (row: HTMLElement) => row.querySelector('[data-kit-remove-organization]') as HTMLButtonElement | null;

  it('offers no removal of a required base kit, saying the platform installs it', async () => {
    catalogWith('ops');
    installedMock.mockResolvedValue({
      ...NOTHING_INSTALLED,
      base: [
        installation('sdlc', 'base', { removable_by_organization: true }),
        installation('ops', 'base', { removable_by_organization: true, required_by_edition: 'glasshouse' }),
      ],
    });
    renderOrganization();
    const sdlc = await rowOf('SDLC');
    const ops = await rowOf('Ops');
    // A base kit it may uninstall for itself is offered, once what is installed is read.
    await waitFor(() => expect(removal(sdlc)?.disabled).toBe(false));
    expect(removal(ops)).toBeNull();
    expect(within(ops).getByText('from_platform')).toBeTruthy();
    expect(ops.querySelector('[data-kit-required-by-edition]')?.textContent).toBe('required_by_edition');
    expect(sdlc.querySelector('[data-kit-required-by-edition]')).toBeNull();
  });

  it('removes its own installation of a required kit only while the base install keeps it', async () => {
    catalogWith('sdlc', 'ops');
    installedMock.mockResolvedValue({
      ...NOTHING_INSTALLED,
      base: [installation('sdlc', 'base', { required_by_edition: 'glasshouse' })],
      organization: [installation('sdlc', 'organization'), installation('ops', 'organization')],
    });
    renderOrganization();
    const sdlc = await rowOf('SDLC');
    const ops = await rowOf('Ops');
    await waitFor(() => expect(removal(sdlc)).not.toBeNull());
    // The base install remains: the organization's own one may go.
    expect(removal(sdlc)!.disabled).toBe(false);
    // Its only installation: the server would refuse, so the button says why instead.
    expect(removal(ops)!.disabled).toBe(true);
    expect(removal(ops)!.getAttribute('title')).toBe('required_by_edition_reason');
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
