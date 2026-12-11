import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';

const { mockEmit, store } = vi.hoisted(() => ({
  mockEmit: vi.fn(),
  store: { state: {} as Record<string, unknown> },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useAppSelector: (select: (root: Record<string, unknown>) => unknown) => select(store.state),
  eventBus: { on: vi.fn(), emit: mockEmit },
}));

// The strings are the dictionary's; what is under test is which key is asked for.
// A browser's name shows as `key[name]`, so the tests see it was passed.
vi.mock('@/app/i18n/shellTranslations', () => ({
  useShellText: () => (key: string, params?: Record<string, unknown>) =>
    params?.browser ? `${key}[${String(params.browser)}]` : key,
}));

import { EDITOR_SESSION_SLICE_KEY, type EditorSessionState } from '@/app/slices/editorSessionSlice';
import { EditorSessionStatus } from './EditorSessionStatus';
import DICTIONARY from '@/app/i18n/en.json';
import RU from '@/app/i18n/ru.json';

function show(state: Partial<EditorSessionState>): void {
  store.state = {
    [EDITOR_SESSION_SLICE_KEY]: { phase: 'idle', failure: null, shown: true, clones: [], stage: null, runtime: null, reloaded: false, ...state } satisfies EditorSessionState,
  };
}

describe('EditorSessionStatus', () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    store.state = {};
  });

  it('draws nothing off the editor, before the slice exists, or while the session is idle or ready', () => {
    const { container, rerender } = render(<EditorSessionStatus />);
    expect(container.innerHTML).toBe('');

    show({ phase: 'launching', shown: false });
    rerender(<EditorSessionStatus />);
    expect(container.innerHTML).toBe('');

    for (const phase of ['idle', 'ready'] as const) {
      show({ phase });
      rerender(<EditorSessionStatus />);
      expect(container.innerHTML).toBe('');
    }
  });

  it('draws the loader before the backend has said anything: the first step under way, a bar and the time', () => {
    show({ phase: 'launching' });
    render(<EditorSessionStatus />);

    const status = screen.getByRole('status');
    expect(status.getAttribute('data-editor-launch-step')).toBe('workspace');
    expect(document.querySelector('[data-editor-launch-headline]')?.textContent).toBe('editor_launch_step_workspace');
    expect(document.querySelector('[data-editor-launch-elapsed]')?.textContent).toBe('0 s');
    expect(screen.getByRole('progressbar').getAttribute('aria-valuenow')).toBe('13');
    const steps = [...document.querySelectorAll('[data-step]')].map((li) => [
      li.getAttribute('data-step'),
      li.getAttribute('data-editor-launch-step-state'),
    ]);
    expect(steps).toEqual([
      ['workspace', 'active'],
      ['volume', 'pending'],
      ['editor', 'pending'],
      ['opening', 'pending'],
    ]);
    // Every key the loader asks for is in the dictionary.
    for (const key of ['editor_launch_step_workspace', 'editor_launch_step_volume', 'editor_launch_step_editor', 'editor_launch_step_opening']) {
      expect(DICTIONARY).toHaveProperty(key);
    }
  });

  it('says so while the IDE is opened once more after it did not answer, and only then', () => {
    show({ phase: 'launching', stage: 'opening' });
    const { rerender } = render(<EditorSessionStatus />);
    expect(document.querySelector('[data-editor-launch-reloaded]')).toBeNull();

    show({ phase: 'launching', stage: 'opening', reloaded: true });
    rerender(<EditorSessionStatus />);
    expect(document.querySelector('[data-editor-launch-reloaded]')?.textContent).toBe('editor_launch_reloaded');
    expect(DICTIONARY).toHaveProperty('editor_launch_reloaded');
  });

  it('counts the time the launch has taken', () => {
    vi.useFakeTimers();
    try {
      show({ phase: 'launching', stage: 'volume' });
      render(<EditorSessionStatus />);
      act(() => vi.advanceTimersByTime(65_000));
      expect(document.querySelector('[data-editor-launch-elapsed]')?.textContent).toBe('1:05');
    } finally {
      vi.useRealTimers();
    }
  });

  it('names the source being cloned, and lists each with its outcome', () => {
    show({
      phase: 'launching',
      stage: 'editor',
      clones: [
        { repository: 'acme/api', state: 'cloned', cause: null, causeText: null, action: null, actionText: null, detail: null },
        { repository: 'acme/web', state: 'never', cause: null, causeText: null, action: null, actionText: null, detail: null },
      ],
    });
    render(<EditorSessionStatus />);

    expect(document.querySelector('[data-step="clone"]')?.getAttribute('data-editor-launch-step-state')).toBe('active');
    expect(document.querySelector('[data-step="clone"]')?.textContent).toBe('editor_launch_step_cloning');
    const list = [...document.querySelectorAll('[data-editor-clone]')].map((li) => [li.getAttribute('data-editor-clone'), li.textContent]);
    expect(list).toEqual([
      ['cloned', 'editor_clone_cloned'],
      ['never', 'editor_clone_waiting'],
    ]);
    expect(DICTIONARY).toHaveProperty('editor_launch_step_cloning');
    expect(DICTIONARY).toHaveProperty('editor_clone_cloned');
    expect(DICTIONARY).toHaveProperty('editor_clone_waiting');
  });

  it('names a source that could not be cloned, why, and what fixes it, instead of only waiting', () => {
    show({
      phase: 'launching',
      clones: [
        {
          repository: 'acme/web',
          state: 'failed',
          cause: 'branch_not_found',
          causeText: 'The branch the source names no longer exists.',
          action: 'pick_branch',
          actionText: null,
          detail: 'feature/gone',
        },
        {
          repository: 'acme/api',
          state: 'failed',
          cause: 'later_cause',
          causeText: 'A cause the portal has no words for.',
          action: null,
          actionText: null,
          detail: null,
        },
      ],
    });
    render(<EditorSessionStatus />);

    const web = document.querySelector('[data-editor-clone-problem="acme/web"]');
    expect(web?.textContent).toBe('editor_clone_failededitor_clone_cause_branch_not_foundeditor_clone_action_pick_branch');
    const api = document.querySelector('[data-editor-clone-problem="acme/api"]');
    expect(api?.textContent).toBe('editor_clone_failedA cause the portal has no words for.');
  });

  it('keeps the failed sources and their fixes under a failure, and only those', () => {
    show({
      phase: 'failed',
      failure: { kind: 'unanswered' },
      clones: [
        { repository: 'acme/api', state: 'cloned', cause: null, causeText: null, action: null, actionText: null, detail: null },
        { repository: 'acme/web', state: 'failed', cause: 'provider_refused', causeText: null, action: 'reconnect', actionText: null, detail: null },
      ],
    });
    render(<EditorSessionStatus />);

    expect(document.querySelector('[data-editor-clone-problem="acme/api"]')).toBeNull();
    expect(document.querySelector('[data-editor-clone-problem="acme/web"]')?.textContent).toBe(
      'editor_clone_failededitor_clone_cause_provider_refusededitor_clone_action_reconnect'
    );
  });

  it.each([
    ["the backend's own detail", { kind: 'refused', detail: 'IDE sessions are off here' }, 'IDE sessions are off here'],
    ['a refusal with nothing said', { kind: 'refused', detail: null }, 'editor_session_reason_refused'],
    ["the run's own error", { kind: 'run', error: 'still starting after 3 minutes' }, 'still starting after 3 minutes'],
    ['a run that ended with nothing said', { kind: 'run', error: null }, 'editor_session_reason_run'],
    ['a project out of reach', { kind: 'unavailable' }, 'editor_session_reason_unavailable'],
    ['a session that stopped', { kind: 'stopped' }, 'editor_session_reason_stopped'],
    ['a session the person stopped', { kind: 'ended' }, 'editor_session_reason_ended'],
    ['a record that never said running', { kind: 'timeout' }, 'editor_session_reason_timeout'],
    ['a state that could not be read', { kind: 'read' }, 'editor_session_reason_read'],
    ['an IDE that never answered', { kind: 'unanswered' }, 'editor_session_reason_unanswered'],
    ["the portal's own error", { kind: 'unexpected' }, 'editor_session_reason_unexpected'],
    ['sources that could not be read', { kind: 'sources' }, 'editor_session_reason_sources'],
  ] as const)('explains %s', (_case, failure, reason) => {
    show({ phase: 'failed', failure });
    render(<EditorSessionStatus />);

    const alert = screen.getByRole('alert');
    expect(alert.textContent).toContain('editor_session_failed');
    expect(alert.textContent).toContain(reason);
    // A key the component asks for must be in the dictionary, or a raw key renders.
    if (reason.startsWith('editor_session_')) expect(DICTIONARY).toHaveProperty(reason);
  });

  describe('where the installation opens an IDE only in another browser', () => {
    afterEach(() => {
      delete window.__STUDIO_ENV__;
    });

    it('names the browser the installation names, sends this one to download it, with this page to open there', () => {
      window.__STUDIO_ENV__ = {
        REQUIRED_BROWSER_NAME: 'Construct Browser',
        REQUIRED_BROWSER_DOWNLOAD_URL: 'https://example.test/browser/releases',
      };
      show({ phase: 'failed', failure: { kind: 'device' } });
      render(<EditorSessionStatus />);

      const alert = screen.getByRole('alert');
      expect(alert.getAttribute('data-editor-session')).toBe('browser-required');
      expect(alert.textContent).toContain('editor_browser_required_title[Construct Browser]');
      expect(alert.textContent).not.toContain('editor_session_failed');
      expect(alert.textContent).not.toContain('_unnamed');
      const download = screen.getByRole('link', { name: 'editor_browser_required_download[Construct Browser]' });
      expect(download.getAttribute('href')).toBe('https://example.test/browser/releases');
      expect(download.getAttribute('target')).toBe('_blank');
      // The address itself is shown under the button, a link too.
      expect(document.querySelector('[data-browser-download-url]')?.textContent).toBe('https://example.test/browser/releases');
      expect(screen.getByRole('button', { name: 'editor_browser_required_copy_link' })).toBeTruthy();
    });

    it('words it neutrally and offers no download where the installation names no browser and no address', () => {
      show({ phase: 'failed', failure: { kind: 'device' } });
      render(<EditorSessionStatus />);

      const alert = screen.getByRole('alert');
      expect(alert.textContent).toContain('editor_browser_required_title_unnamed');
      expect(alert.textContent).toContain('editor_browser_required_then_unnamed');
      expect(alert.textContent).not.toMatch(/construct/i);
      expect(screen.queryByRole('link')).toBeNull();
      expect(document.querySelector('[data-browser-download-url]')).toBeNull();
      expect(screen.getByRole('button', { name: 'editor_browser_required_copy_link' })).toBeTruthy();
    });

    it('has every sentence it asks for in both dictionaries, the named ones taking the name', () => {
      for (const dictionary of [DICTIONARY, RU] as Record<string, string>[]) {
        for (const key of ['title', 'body', 'download', 'then']) {
          expect(dictionary[`editor_browser_required_${key}`]).toContain('{browser}');
          expect(dictionary).toHaveProperty(`editor_browser_required_${key}_unnamed`);
          expect(dictionary[`editor_browser_required_${key}_unnamed`]).not.toContain('{browser}');
        }
        expect(dictionary).toHaveProperty('editor_browser_required_copy_link');
        expect(dictionary).toHaveProperty('editor_browser_required_copied');
      }
    });
  });

  it('asks the shell to try again', () => {
    show({ phase: 'failed', failure: { kind: 'run', error: null } });
    render(<EditorSessionStatus />);

    fireEvent.click(screen.getByRole('button', { name: 'editor_session_retry' }));

    expect(mockEmit).toHaveBeenCalledWith('app/editor/session/retry');
  });
});
