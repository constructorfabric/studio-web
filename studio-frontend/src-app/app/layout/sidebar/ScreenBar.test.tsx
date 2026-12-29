import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render } from '@testing-library/react';

const { editorShown } = vi.hoisted(() => ({ editorShown: { value: false } }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useAppSelector: (select: (root: Record<string, unknown>) => unknown) =>
    select({
      'app/context': {
        org: { name: 'Constructor Labs' },
        workspace: { name: 'FRONTX PROJECTS' },
        project: { id: 'p1', name: 'frontx-showcase' },
      },
    }),
  useDomainExtensions: () => [],
}));
vi.mock('@/app/i18n/shellTranslations', () => ({ useShellText: () => (key: string) => key }));
vi.mock('../useScreenLevel', () => ({ useScreenLevel: () => 'project' }));
vi.mock('../useLevelTabs', () => ({
  useLevelTabs: () => ({ mounted: { id: 'ide' }, active: { presentation: { label: 'IDE' } } }),
}));
vi.mock('../useSearchEntry', () => ({ useSearchEntry: () => ({ open: () => undefined, extension: undefined }) }));
vi.mock('../ContextChain', () => ({ ContextChain: () => <span data-context-chain /> }));
vi.mock('../KitSlot', () => ({ ProjectStatusSlot: () => null, KitSlot: () => null }));
vi.mock('../LevelTabs', () => ({
  LevelTabActions: ({ compact }: { compact?: boolean }) => <span data-level-actions={compact ? 'compact' : 'full'} />,
}));
vi.mock('./ShellSidebar', () => ({ ShellSidebar: () => null }));
vi.mock('@/app/mfe/screenLevels', () => ({
  placementOf: () => 'level',
  isPlatformScope: (level: string) => level === 'platform' || level === 'admin',
  isOrganizationAdministration: () => false,
}));
vi.mock('@/app/mfe/EditorActions', () => ({
  EditorActions: () => <span data-editor-actions-probe />,
  useEditorShown: () => editorShown.value,
}));

import { ScreenBar } from './SidebarLayout';

const bar = (narrow = false) =>
  render(<ScreenBar rail={false} narrow={narrow} drawerOpen={false} onOpenDrawer={() => undefined} withScreen />);

describe('ScreenBar over the editor', () => {
  afterEach(() => {
    cleanup();
    editorShown.value = false;
  });

  it('is one slim line: the path and the name together, the level’s actions as icons, the editor’s beside them', () => {
    editorShown.value = true;
    bar();
    const root = document.querySelector('[data-screen-bar]') as HTMLElement;
    expect(root.hasAttribute('data-slim')).toBe(true);
    expect(root.textContent).toContain('Constructor Labs / FRONTX PROJECTS / frontx-showcase');
    expect(document.querySelector('[data-screen-name]')?.textContent).toBe('IDE');
    expect(document.querySelector('[data-level-actions]')?.getAttribute('data-level-actions')).toBe('compact');
    expect(document.querySelector('[data-editor-actions-probe]')).toBeTruthy();
  });

  it('keeps them at phone width, behind the drawer’s button', () => {
    editorShown.value = true;
    bar(true);
    expect(document.querySelector('[data-sidebar-open]')).toBeTruthy();
    expect(document.querySelector('[data-editor-actions-probe]')).toBeTruthy();
  });

  it('is the usual bar off the editor', () => {
    bar();
    expect(document.querySelector('[data-screen-bar]')?.hasAttribute('data-slim')).toBe(false);
    expect(document.querySelector('[data-level-actions]')?.getAttribute('data-level-actions')).toBe('full');
    expect(document.querySelector('[data-editor-actions-probe]')).toBeNull();
  });
});
