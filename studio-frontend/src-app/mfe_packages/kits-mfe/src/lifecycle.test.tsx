import React from 'react';
import { render, screen } from '@testing-library/react';
import {
  FRONTX_SHARED_PROPERTY_LANGUAGE,
  FRONTX_SHARED_PROPERTY_THEME,
} from '@gears-frontx/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createMfeBridgeFixture } from '../../../__test-utils__/createMfeBridgeFixture';
import { stubResizeObserver } from '../../../__test-utils__/stubResizeObserver';

// The kit's DataGrid measures its table.
stubResizeObserver();

type BridgeFixture = ReturnType<typeof createMfeBridgeFixture>;
type TestBridge = BridgeFixture['bridge'];
type TestApp = { id: string };

const superMountSpy = vi.fn();
const {
  getServiceMock,
  useApiQueryMock,
  useScreenTranslationsMock,
} = vi.hoisted(() => ({
  getServiceMock: vi.fn(),
  useApiQueryMock: vi.fn(),
  useScreenTranslationsMock: vi.fn(),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@gears-frontx/react')>();
  return {
    ...actual,
    apiRegistry: {
      getService: getServiceMock,
    },
    useApiQuery: useApiQueryMock,
  };
});

vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: TestApp) {}

    mount(container: Element | ShadowRoot, bridge: TestBridge): void {
      superMountSpy(container, bridge);
    }
  },
}));

vi.mock('./init', () => ({
  mfeApp: { id: 'blank-mfe-app' },
}));

vi.mock('./api/_BlankApiService', () => ({
  _BlankApiService: class MockBlankApiService {
    static {
      void 0;
    }
  },
}));

vi.mock('./i18n', () => ({
  useHomeTranslations: useScreenTranslationsMock,
}));

describe('blank-mfe lifecycle', () => {
  beforeEach(() => {
    getServiceMock.mockReturnValue({
      getStatus: { type: 'status' },
      platformShelf: { fetch: () => Promise.resolve({ items: [], total: 0 }) },
      // The deployment's edition (#1222).
      edition: { fetch: () => Promise.resolve({ edition: 'studio', levels: [], kits: [], total: 0 }) },
      // Platform › Kits reads what is installed without an organization too.
      installed: () => ({
        fetch: () => Promise.resolve({ organization_id: 'root', base: [], organization: [], project: [], effective: [] }),
      }),
    });
    useScreenTranslationsMock.mockReturnValue({ t: Object.assign((key: string) => key, { count: (key: string) => key }), loading: false });
    useApiQueryMock.mockReturnValue({
      data: {
        message: 'Blank MFE query example is active.',
        generatedAt: '2026-03-23T12:00:00.000Z',
        capabilities: ['query-key-factory'],
      },
      isLoading: false,
      isError: false,
      error: null,
    });
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  // The first import compiles the kit's DataGrid and its plugins: more than the default 15 s on a cold run.
  it('binds the shared MFE app to the lifecycle instance', { timeout: 60_000 }, async () => {
    const module = await import('./lifecycle');
    const lifecycle = module.default;

    expect(Reflect.get(lifecycle, 'app')).toEqual({ id: 'blank-mfe-app' } satisfies TestApp);
  });

  it('renders the real home screen with the provided bridge', async () => {
    const module = await import('./lifecycle');
    const lifecycle = module.default;
    const renderContent = Reflect.get(lifecycle, 'renderContent');
    const { bridge } = createMfeBridgeFixture({
      domainId: 'blank-domain',
      instanceId: 'blank-instance',
      initialProperties: {
        [FRONTX_SHARED_PROPERTY_THEME]: 'blank-theme',
        [FRONTX_SHARED_PROPERTY_LANGUAGE]: 'en',
      },
    });

    expect(typeof renderContent).toBe('function');
    render(<>{renderContent(bridge) as React.ReactNode}</>);

    // The key-echoing translation mock makes the placeholder's i18n keys
    // directly assertable.
    expect(await screen.findByText('title')).toBeTruthy();
    // The scope's description is the help behind the title's "?".
    expect(screen.getByRole('button', { name: 'help_label' })).toBeTruthy();
    // The catalogue read answered nothing here: the library says it is empty.
    expect(screen.getByText('empty')).toBeTruthy();
  });

  it('inherits base mount behavior from StudioMfeLifecycle', async () => {
    const module = await import('./lifecycle');
    const lifecycle = module.default as {
      mount: (container: Element, bridge: TestBridge) => void;
    };
    const container = document.createElement('div');
    const { bridge } = createMfeBridgeFixture({
      domainId: 'blank-domain',
      instanceId: 'blank-instance',
    });

    lifecycle.mount(container, bridge);

    expect(superMountSpy).toHaveBeenCalledWith(container, bridge);
  });
});
