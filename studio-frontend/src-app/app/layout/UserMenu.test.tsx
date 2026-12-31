import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { clearUser } from '@gears-frontx/react';

/**
 * Identity used to live at the foot of the left menu. The menu became a drawer
 * that is closed most of the time, so sign-out moved to the top bar — these are
 * the menu's old user-block tests, following the control to its new home.
 */

interface TestUser {
  displayName?: string;
  email?: string;
  avatarUrl?: string;
}

const { mockAuth, mockDispatch, mockEventBus, headerState, appContext, mockApiRegistry, screens, theme, mockSetLanguage } = vi.hoisted(() => ({
  /** The shell's context: whether the person is the platform administrator. */
  appContext: { platformAdmin: true },
  mockSetLanguage: vi.fn(),
  /** The shell's theme, as `useTheme` answers. */
  theme: { currentTheme: 'default' as string | undefined, themes: [], setTheme: vi.fn() },
  /** The screens registered in the shell: what decides the Platform and Admin entries. */
  screens: [] as Array<{ id: string; presentation: { label: string; route: string; level?: string } }>,
  mockApiRegistry: { has: vi.fn(() => false), getService: vi.fn() },
  mockAuth: { logout: vi.fn() },
  mockEventBus: { emit: vi.fn() },
  mockDispatch: vi.fn(),
  headerState: {
    user: { displayName: 'Alexander Johanson', email: 'alex@studio' } as TestUser | null,
    loading: false,
  },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useFrontX: () => ({ auth: mockAuth }),
  useAppDispatch: () => mockDispatch,
  useAppSelector: (selector: (state: Record<string, unknown>) => unknown) =>
    selector({ 'layout/header': headerState, 'app/context': appContext }),
  eventBus: mockEventBus,
  apiRegistry: mockApiRegistry,
  useDomainExtensions: () => screens,
  useTheme: () => theme,
  useTranslation: () => ({ language: 'en', setLanguage: mockSetLanguage, t: (k: string) => k, isRTL: false }),
}));

vi.mock('@/app/i18n/shellTranslations', () => import('@frontx-test-utils/shellText'));

import { UserMenu } from './UserMenu';

/** The identity block and sign-out live behind the avatar trigger. */
function openMenu(label = 'Alexander Johanson') {
  fireEvent.click(screen.getByLabelText(label));
}

describe('UserMenu', () => {
  beforeEach(() => {
    headerState.user = { displayName: 'Alexander Johanson', email: 'alex@studio' };
    headerState.loading = false;
    appContext.platformAdmin = true;
    mockAuth.logout.mockResolvedValue({ type: 'none' });
    mockApiRegistry.has.mockReturnValue(false);
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it('labels the trigger with the signed-in identity', () => {
    render(<UserMenu />);
    expect(screen.getByLabelText('Alexander Johanson')).toBeTruthy();
  });

  it('falls back to the email when no display name is known', () => {
    headerState.user = { email: 'alex@studio' };
    render(<UserMenu />);
    expect(screen.getByLabelText('alex@studio')).toBeTruthy();
  });

  it.each([
    ['two words of the display name', { displayName: 'alexander johanson', email: 'a@studio' }, 'AJ'],
    ['a one-word display name', { displayName: 'alexander' }, 'A'],
    ['the email when the display name is blank', { displayName: '  ', email: 'alex@studio' }, 'A'],
    ['a question mark when nothing is known', {}, '?'],
  ])('shows initials from %s', (_case, user, initials) => {
    headerState.user = user;
    render(<UserMenu />);
    expect(screen.getByText(initials)).toBeTruthy();
  });

  it('shows a placeholder rather than an identity while the user is loading', () => {
    headerState.user = null;
    headerState.loading = true;
    render(<UserMenu />);
    expect(screen.queryByLabelText('User')).toBeNull();
  });

  it('names the user and their email once opened', async () => {
    render(<UserMenu />);
    openMenu();
    await waitFor(() => expect(screen.getByText('alex@studio')).toBeTruthy());
  });

  // The path has no organization slot; this is the way back from any depth.
  it('leads to the organization by asking the shell for that level', async () => {
    render(<UserMenu />);
    openMenu();
    fireEvent.click(await screen.findByText('Organization'));

    expect(mockEventBus.emit).toHaveBeenCalledWith('app/context/level/requested', {
      level: 'organization',
    });
  });

  it('offers the platform only once a platform screen is registered', async () => {
    screens.length = 0;
    const { unmount } = render(<UserMenu />);
    openMenu();
    await screen.findByText('Organization');
    expect(screen.queryByText('Platform')).toBeNull();
    unmount();

    screens.push({ id: 'kits', presentation: { label: 'Kits', route: '/kits', level: 'platform' } });
    render(<UserMenu />);
    openMenu();
    fireEvent.click(await screen.findByText('Platform'));
    expect(mockEventBus.emit).toHaveBeenCalledWith('app/context/level/requested', { level: 'platform' });
    screens.length = 0;
  });

  // The platform and Administration are the platform administrator's alone.
  it('offers the platform and Administration to the platform administrator, and neither to anybody else', async () => {
    screens.push(
      { id: 'kits', presentation: { label: 'Kits', route: '/kits', level: 'platform' } },
      { id: 'orgs', presentation: { label: 'Organizations', route: '/admin/organizations', level: 'admin' } }
    );
    const { unmount } = render(<UserMenu />);
    openMenu();
    expect(await screen.findByText('Platform')).toBeTruthy();
    expect(screen.getByText('Platform administration')).toBeTruthy();
    unmount();

    appContext.platformAdmin = false;
    render(<UserMenu />);
    openMenu();
    await screen.findByText('Organization');
    expect(screen.queryByText('Platform')).toBeNull();
    expect(screen.queryByText('Platform administration')).toBeNull();
    screens.length = 0;
  });

  it('opens Profile, the hidden screen at /profile, the way a tab click asks for a screen', async () => {
    screens.length = 0;
    const { unmount } = render(<UserMenu />);
    openMenu();
    await screen.findByText('Organization');
    // Without the screen registered there is nothing to open.
    expect(screen.queryByText('Profile')).toBeNull();
    unmount();

    screens.push({ id: 'profile-ext', presentation: { label: 'Profile', route: '/profile', level: 'organization' } });
    render(<UserMenu />);
    openMenu();
    fireEvent.click(await screen.findByText('Profile'));
    expect(mockEventBus.emit).toHaveBeenCalledWith('app/context/screen/requested', { extensionId: 'profile-ext' });
    screens.length = 0;
  });

  it('switches to the dark theme and remembers it as the prototype did (app.theme)', async () => {
    window.localStorage.removeItem('studio.ui-preferences.v1');
    theme.currentTheme = 'default';
    render(<UserMenu />);
    openMenu();
    fireEvent.click(await screen.findByText('Dark theme'));
    expect(theme.setTheme).toHaveBeenCalledWith('dark');
    expect(JSON.parse(window.localStorage.getItem('studio.ui-preferences.v1') ?? '{}')).toMatchObject({ 'app.theme': 'dark' });
  });

  it('switches the language and remembers it in their preferences (app.language)', async () => {
    window.localStorage.removeItem('studio.ui-preferences.v1');
    render(<UserMenu />);
    openMenu();
    const languages = document.querySelector('[data-language-menu]') as HTMLElement;
    expect(languages.textContent).toContain('English');
    fireEvent.click(languages);
    await screen.findByText('العربية');
    const english = document.querySelector('[data-language-choice="en"]');
    expect(english?.getAttribute('aria-checked')).toBe('true');
    expect(document.querySelector('[data-language-choice="ar"] [dir]')?.getAttribute('dir')).toBe('rtl');
    fireEvent.click(await screen.findByText('Русский'));
    expect(mockSetLanguage).toHaveBeenCalledWith('ru');
    expect(JSON.parse(window.localStorage.getItem('studio.ui-preferences.v1') ?? '{}')).toMatchObject({ 'app.language': 'ru' });
  });

  it('switches the layout to the sidebar and back, and remembers it (shell.layout)', async () => {
    window.localStorage.removeItem('studio.ui-preferences.v1');
    render(<UserMenu />);
    openMenu();
    const top = await screen.findByText('Top bar');
    expect(top.closest('[role="menuitemradio"]')?.getAttribute('aria-checked')).toBe('true');
    fireEvent.click(await screen.findByText('Sidebar'));
    expect(JSON.parse(window.localStorage.getItem('studio.ui-preferences.v1') ?? '{}')).toMatchObject({ 'shell.layout': 'sidebar' });
    openMenu();
    fireEvent.click(await screen.findByText('Top bar'));
    // The default is stored as nothing.
    expect(JSON.parse(window.localStorage.getItem('studio.ui-preferences.v1') ?? '{}')).not.toHaveProperty('shell.layout');
  });

  it('sign-out clears the user and logs out via the auth runtime', async () => {
    render(<UserMenu />);
    openMenu();
    fireEvent.click(await screen.findByText('Sign out'));

    await waitFor(() => expect(mockAuth.logout).toHaveBeenCalled());
    expect(mockDispatch).toHaveBeenCalledWith(clearUser());
  });

  it('follows the IdP redirect returned by logout', async () => {
    mockAuth.logout.mockResolvedValue({ type: 'redirect', redirectUrl: 'https://idp/logout' });
    const assign = vi.fn();
    vi.spyOn(window, 'location', 'get').mockReturnValue({
      ...window.location,
      set href(value: string) {
        assign(value);
      },
    } as unknown as Location);

    render(<UserMenu />);
    openMenu();
    fireEvent.click(await screen.findByText('Sign out'));

    await waitFor(() => expect(assign).toHaveBeenCalledWith('https://idp/logout'));
    vi.restoreAllMocks();
  });

  describe('organization requests (ADR-0051 §5)', () => {
    function capabilities(decides: boolean) {
      mockApiRegistry.has.mockReturnValue(true);
      mockApiRegistry.getService.mockReturnValue({
        capabilities: {
          fetch: vi.fn().mockResolvedValue({ self_service: false, decides_requests: decides }),
        },
        organizationRequests: () => ({
          fetch: vi.fn().mockResolvedValue({ items: [], total: 0 }),
        }),
      });
    }

    it('are offered to a platform administrator, and open over everything', async () => {
      capabilities(true);
      render(<UserMenu />);
      // The capability answers after the first render.
      await waitFor(() => expect(mockApiRegistry.getService).toHaveBeenCalled());
      await new Promise((resolve) => setTimeout(resolve, 0));
      openMenu();
      fireEvent.click(await screen.findByText('Organization requests'));
      expect(await screen.findByRole('dialog')).toBeTruthy();
      expect(await screen.findByText('Nobody is waiting for an answer.')).toBeTruthy();
    });

    it('are not offered to anybody else', async () => {
      capabilities(false);
      render(<UserMenu />);
      await waitFor(() => expect(mockApiRegistry.getService).toHaveBeenCalled());
      await new Promise((resolve) => setTimeout(resolve, 0));
      openMenu();
      await screen.findByText('Sign out');
      expect(screen.queryByText('Organization requests')).toBeNull();
    });
  });
});
