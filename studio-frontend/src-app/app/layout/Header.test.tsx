import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';

const OVERLAY_DOMAIN = 'gts.frontx.mfes.ext.domain.v1~frontx.screensets.layout.overlay.v1';
const SCREEN_DOMAIN = 'gts.frontx.mfes.ext.domain.v1~frontx.screensets.layout.screen.v1';

/** One organization-level screen, so the level in scope has tabs to show. */
const peopleScreen = {
  id: 'ext.people',
  domain: SCREEN_DOMAIN,
  entry: 'entry.people',
  presentation: {
    label: 'People',
    icon: 'lucide:users',
    route: '/people',
    order: 30,
    level: 'organization',
  },
};

/** Overlay extensions declare presentation too; the shell matches on the route. */
const searchOverlay = {
  id: 'ext.search.overlay',
  domain: OVERLAY_DOMAIN,
  entry: 'entry.search',
  presentation: {
    label: 'Search Constructor Studio',
    icon: 'lucide:search',
    route: '/search',
  },
};

const { mockEventBus, mockDispatch, mockRegistry, overlayExtensions, screenExtensions, inboxEntry, shellLanguage } =
  vi.hoisted(() => ({
    shellLanguage: { value: 'en' },
    inboxEntry: {
      value: { screen: undefined as unknown, count: null as number | null, open: () => undefined as void },
    },
    mockEventBus: { emit: vi.fn() },
    mockDispatch: vi.fn(),
    mockRegistry: { executeActionsChain: vi.fn() },
    overlayExtensions: { value: [] as unknown[] },
    screenExtensions: { value: [] as unknown[] },
  }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useFrontX: () => ({ mfeRegistry: mockRegistry }),
  useAppDispatch: () => mockDispatch,
  useAppSelector: () => undefined,
  useDomainExtensions: (domain: string) =>
    domain === SCREEN_DOMAIN ? screenExtensions.value : overlayExtensions.value,
  eventBus: mockEventBus,
}));
vi.mock('@/app/mfe/domainOccupancy', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/app/mfe/domainOccupancy')>()),
  useMountedExtensions: () => screenExtensions.value.slice(0, 1),
}));

// The right-hand cluster is covered by its own suites; the top bar's job here is
// composition, so identity is stubbed out to keep this focused.
vi.mock('./UserMenu', () => ({ UserMenu: () => <div data-testid="user-menu" /> }));
// The shell's English words, in the language the test sets.
vi.mock('@/app/i18n/shellTranslations', async () => {
  const { dictionaryText } = await import('@frontx-test-utils/dictionaryText');
  const { default: en } = await import('@/app/i18n/en.json');
  return { useShellText: () => dictionaryText(en, shellLanguage.value) };
});
// Which kits apply is a backend read; here nothing is known, so nothing is hidden.
vi.mock('./useInstalledKits', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./useInstalledKits')>()),
  useInstalledKits: () => null,
  useInstalledTypes: () => null,
}));
// The kits' status slot has its own suite (KitSlot.test.tsx).
vi.mock('./KitSlot', () => ({ ProjectStatusSlot: () => null }));
// The Inbox entry's own reads are covered by useInboxEntry.test.tsx.
vi.mock('./useInboxEntry', () => ({ useInboxEntry: () => inboxEntry.value }));
vi.mock('./ContextChain', () => ({
  ContextChain: () => <div data-testid="context-chain" />,
}));

import { Header } from './Header';

describe('Header (global top bar)', () => {
  beforeEach(() => {
    overlayExtensions.value = [];
    screenExtensions.value = [peopleScreen];
    inboxEntry.value = { screen: undefined, count: null, open: vi.fn() };
    shellLanguage.value = 'en';
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it('names the product', () => {
    render(<Header />);
    expect(screen.getByText('Constructor Studio')).toBeTruthy();
  });

  it('carries no navigation of its own: the level tabs are below it now', () => {
    render(<Header />);
    expect(screen.queryByLabelText('Open global navigation')).toBeNull();
  });

  it('no longer titles the mounted screen — the MFE owns its own heading', () => {
    render(<Header />);
    expect(screen.queryByRole('heading')).toBeNull();
  });

  it('carries the context slot and the identity control', () => {
    render(<Header />);
    expect(screen.getByTestId('context-chain')).toBeTruthy();
    expect(screen.getByTestId('user-menu')).toBeTruthy();
  });

  describe('search', () => {
    it('is inert while no overlay extension claims the route', () => {
      render(<Header />);
      // 'Search' is the shell naming the empty place, not the MFE's own label.
      const button = screen.getByLabelText('Search');
      // aria-disabled rather than the native attribute: the kit dims a natively
      // disabled button to 42% opacity, which turned the muted circle into a
      // different colour instead of the same control in another state.
      expect(button.getAttribute('aria-disabled')).toBe('true');
      expect(button.hasAttribute('disabled')).toBe(false);
      fireEvent.click(button);
      expect(mockRegistry.executeActionsChain).not.toHaveBeenCalled();
    });

    it('takes its name from the extension that claims the route, not from the shell', () => {
      overlayExtensions.value = [searchOverlay];
      render(<Header />);
      // Renaming search-mfe renames this control; nothing here restates its name.
      expect(screen.getByLabelText('Search Constructor Studio')).toBeTruthy();
      expect(screen.queryByLabelText('Search')).toBeNull();
    });

    it("takes the extension's own word for the person's language", () => {
      shellLanguage.value = 'ru';
      overlayExtensions.value = [
        { ...searchOverlay, presentation: { ...searchOverlay.presentation, label: 'Find', labels: { ru: 'Найти' } } },
      ];
      render(<Header />);
      expect(screen.getByLabelText('Найти')).toBeTruthy();
      expect(screen.queryByLabelText('Find')).toBeNull();
    });

    it('mounts the extension that claims /search into the overlay domain', async () => {
      overlayExtensions.value = [searchOverlay];
      render(<Header />);
      fireEvent.click(screen.getByLabelText('Search Constructor Studio'));
      await vi.waitFor(() =>
        expect(mockRegistry.executeActionsChain).toHaveBeenCalledWith(
          expect.objectContaining({
            action: expect.objectContaining({
              target: OVERLAY_DOMAIN,
              payload: { subject: 'ext.search.overlay' },
            }),
          })
        )
      );
    });
  });

  describe('inbox', () => {
    it('opens the Inbox screen and shows how many wait, as the server counts them', () => {
      const open = vi.fn();
      inboxEntry.value = { screen: { id: 'ext.inbox', presentation: { route: '/inbox' } }, count: 3, open };
      const { container } = render(<Header />);
      const button = screen.getByLabelText('Inbox');
      expect(button.getAttribute('aria-disabled')).toBeNull();
      expect(button.getAttribute('title')).toBe('Inbox: 3 waiting for you');
      expect(container.querySelector('[data-inbox-count]')?.textContent).toBe('3');
      fireEvent.click(button);
      expect(open).toHaveBeenCalledTimes(1);
    });

    it('shows no number while the count is unknown or nothing waits', () => {
      inboxEntry.value = { screen: { id: 'ext.inbox', presentation: { route: '/inbox' } }, count: 0, open: vi.fn() };
      const { container } = render(<Header />);
      expect(container.querySelector('[data-inbox-count]')).toBeNull();
    });

    it('is present but inert where no Inbox screen is registered', () => {
      render(<Header />);
      const button = screen.getByLabelText('Inbox');
      expect(button.getAttribute('aria-disabled')).toBe('true');
      fireEvent.click(button);
      expect(mockRegistry.executeActionsChain).not.toHaveBeenCalled();
    });

    it('keeps the same circle as search, so an unavailable state is not a different colour', () => {
      render(<Header />);
      const inbox = screen.getByLabelText('Inbox');
      const search = screen.getByLabelText('Search');
      // Both carry the surface knob; only the glyph colour differs by state.
      for (const button of [inbox, search]) {
        expect(button.className).toContain('[--button-bg:var(--muted)]');
        expect(button.hasAttribute('disabled')).toBe(false);
      }
    });

    it('claims no unread messages while there is no inbox to count them', () => {
      const { container } = render(<Header />);
      // A hardcoded indicator would announce messages nobody has.
      expect(container.querySelector('.bg-primary')).toBeNull();
    });
  });
});
