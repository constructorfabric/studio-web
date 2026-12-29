import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';

const { screens, appContext, mockEventBus } = vi.hoisted(() => ({
  screens: [] as Array<{ id: string; presentation: { label: string; route: string; level?: string } }>,
  appContext: { platformAdmin: false },
  mockEventBus: { emit: vi.fn() },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  eventBus: mockEventBus,
  useDomainExtensions: () => screens,
  useAppSelector: (selector: (state: Record<string, unknown>) => unknown) => selector({ 'app/context': appContext }),
}));
vi.mock('@/app/i18n/shellTranslations', () => import('@frontx-test-utils/shellText'));
vi.mock('@/app/mfe/domainOccupancy', () => ({ useMountedExtensions: () => [] }));
vi.mock('./useInstalledKits', () => ({ screenShows: () => true, useInstalledKits: () => null }));

import { ProductMenu } from './ProductMenu';

function openMenu() {
  fireEvent.click(screen.getByRole('button', { name: 'Switch product' }));
}

describe('ProductMenu', () => {
  afterEach(() => {
    cleanup();
    screens.length = 0;
    appContext.platformAdmin = false;
  });

  // The platform and Administration are the platform administrator's alone.
  it('offers the platform and Administration to the platform administrator, and neither to anybody else', async () => {
    screens.push(
      { id: 'kits', presentation: { label: 'Kits', route: '/kits', level: 'platform' } },
      { id: 'orgs', presentation: { label: 'Organizations', route: '/admin/organizations', level: 'admin' } }
    );
    appContext.platformAdmin = true;
    const { unmount } = render(<ProductMenu />);
    openMenu();
    const admin = await screen.findByText('Platform administration');
    expect(document.querySelector('[data-product-menu-platform]')).toBeTruthy();
    fireEvent.click(admin);
    expect(mockEventBus.emit).toHaveBeenCalledWith('app/context/level/requested', { level: 'admin' });
    unmount();

    appContext.platformAdmin = false;
    render(<ProductMenu />);
    openMenu();
    await screen.findByRole('menu');
    expect(screen.queryByText('Platform administration')).toBeNull();
    expect(document.querySelector('[data-product-menu-platform]')).toBeNull();
  });
});
