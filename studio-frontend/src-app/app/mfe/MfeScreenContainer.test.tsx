import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen, waitFor } from '@testing-library/react';
// Static, not inside the first test: the cold import of the container's module
// graph is paid at collection, where no test timeout applies; inside the first
// test it took past 5 s on a loaded machine.
import { MfeScreenContainer } from './MfeScreenContainer';

// Hoisted: the container is imported statically above, so the mock factories
// run before this module's own top-level code.
const { mockBootstrapMFE, mockUseFrontX, mockScreenDomain, mockEmit } = vi.hoisted(() => ({
  mockBootstrapMFE: vi.fn(),
  mockUseFrontX: vi.fn(),
  mockScreenDomain: { id: 'screen-domain' },
  mockEmit: vi.fn(),
}));

vi.mock('./bootstrap', () => ({
  bootstrapMFE: (...args: never[]) => mockBootstrapMFE(...args),
}));

vi.mock('./EditorSessionStatus', () => ({ EditorSessionStatus: () => null }));
vi.mock('@/app/layout/KitSlot', () => ({ KitSlot: () => null }));
vi.mock('@/app/layout/UnresolvedScreen', () => ({ UnresolvedScreen: () => null }));
vi.mock('@/app/layout/KitAbsentScreen', () => ({ KitAbsentScreen: () => null }));

vi.mock('@/app/i18n/shellTranslations', () => import('@frontx-test-utils/shellText'));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<Record<string, never>>()),
  useFrontX: () => mockUseFrontX(),
  screenDomain: mockScreenDomain,
  eventBus: { on: vi.fn(), emit: mockEmit },
  ExtensionDomainSlot: ({
    registry,
    domainId,
    className,
    onAttached,
  }: {
    registry: { mfeRegistry: Record<string, never> } | null;
    domainId: string;
    className?: string;
    onAttached?: (root: Element) => void;
  }) => {
    // The real slot attaches the domain root and then reports it; the initial
    // mount hangs off that report, so the stub has to make it too.
    const report = (element: HTMLDivElement | null): void => {
      if (element) onAttached?.(element);
    };
    return (
      <div
        ref={report}
        data-testid="extension-domain-slot"
        data-registry-present={registry ? 'yes' : 'no'}
        data-domain-id={domainId}
        data-class-name={className}
      />
    );
  },
}));

describe('MfeScreenContainer', () => {
  let registry: {
    getExtensionsForDomain: ReturnType<typeof vi.fn>;
    executeActionsChain: ReturnType<typeof vi.fn>;
  };
  let app: { mfeRegistry: typeof registry };

  beforeEach(() => {
    registry = {
      getExtensionsForDomain: vi.fn().mockReturnValue([
        {
          id: 'people',
          presentation: { route: '/people', order: 30, level: 'organization' },
        },
        {
          id: 'organization',
          presentation: {
            route: '/organization',
            order: 100,
            level: 'organization',
            placement: 'settings',
          },
        },
        // The workspace level's screen: never the entry point of a session.
        { id: 'projects', presentation: { route: '/projects', order: 20, level: 'workspace' } },
      ]),
      executeActionsChain: vi.fn(),
    };
    app = { mfeRegistry: registry };
    mockUseFrontX.mockReturnValue(app);
    mockBootstrapMFE.mockReset();
    mockBootstrapMFE.mockResolvedValue(undefined);
    mockEmit.mockClear();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('renders nothing while bootstrap is pending', async () => {
    let resolveBootstrap: (() => void) | undefined;
    mockBootstrapMFE.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          resolveBootstrap = resolve;
        }),
    );

    render(<MfeScreenContainer />);

    expect(screen.queryByTestId('extension-domain-slot')).toBeNull();

    // Settled inside the test, so its render is not left to land in the next one.
    await act(async () => resolveBootstrap?.());
  });

  it('bootstraps the MFE runtime only once across re-renders', async () => {

    const { rerender } = render(<MfeScreenContainer />);
    rerender(<MfeScreenContainer />);
    rerender(<MfeScreenContainer />);

    await waitFor(() => {
      expect(mockBootstrapMFE).toHaveBeenCalledTimes(1);
    });
    expect(mockBootstrapMFE).toHaveBeenCalledWith(app);
  });

  it('renders the screen-domain ExtensionDomainSlot after bootstrap succeeds', async () => {

    render(<MfeScreenContainer />);

    await waitFor(() => {
      const slot = screen.getByTestId('extension-domain-slot');
      expect(slot.dataset.domainId).toBe(mockScreenDomain.id);
      expect(slot.dataset.registryPresent).toBe('yes');
      // It fills its frame, which takes what the kits' panels and the editor's
      // bar above it leave.
      expect(slot.dataset.className).toContain('h-full');
      expect(slot.parentElement?.className).toContain('flex-1');
    });
  });

  // Which screen opens is the address's to say: the container only tells the
  // effects that the slot is there and the manifests are in (ADR-0028).
  it('asks the effects to start routing once the slot reports its root', async () => {

    render(<MfeScreenContainer />);

    await waitFor(() => {
      expect(mockEmit).toHaveBeenCalledWith('app/routing/start');
    });
  });

  it('says the screens could not be loaded when bootstrap rejects', async () => {
    const error = new Error('boom');
    mockBootstrapMFE.mockRejectedValue(error);
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});

    render(<MfeScreenContainer />);

    // A blank content area is the one thing this must not be: the shell has no
    // other place left to report a manifest that did not load.
    const note = await screen.findByRole('alert');
    expect(note.textContent).toMatch(/could not be loaded/i);
    expect(screen.queryByTestId('extension-domain-slot')).toBeNull();
    expect(errorSpy).toHaveBeenCalled();
  });

  it('says nothing of the sort while bootstrap is still pending', () => {
    mockBootstrapMFE.mockImplementation(() => new Promise<void>(() => {}));

    render(<MfeScreenContainer />);

    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByTestId('extension-domain-slot')).toBeNull();
  });
});
