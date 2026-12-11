/**
 * The editor's actions: what the old prototype put beside an open IDE space —
 * Reload (a fresh frame, the session keeps running), Stop (the session ends
 * and releases what it holds, asked first), and Desktop app (the project in the
 * desktop Studio, ADR-0027 §6) with where the project is open on desktops now.
 *
 * Compact icon buttons with tooltips, drawn in the bar the shell already has
 * over the screen (the sidebar layout's screen bar, the top layout's tab row)
 * rather than in a bar of their own: the IDE gets the height back.
 *
 * Not carried: "open in tab" — the session's address carries its gate's token,
 * which the shell keeps out of every address bar; and one tab per open
 * session — the shell has one editor, the project in scope's.
 */

import { useEffect, useRef, useState } from 'react';
import { apiRegistry, eventBus, useAppSelector } from '@gears-frontx/react';
import { runWhenVisible } from '@constructor-studio/mfe-shared';
import { Check, Monitor, RotateCw, Square, X } from 'lucide-react';
import { DesktopApiService } from '@/app/api/DesktopApiService';
import { DESKTOP_DOWNLOAD_URL, NO_APP_AFTER_MS, desktopLink, desktopNames, type DesktopSession } from '@/app/desktop/desktopLink';
import { DEFAULT_ISSUER } from '@/app/auth/keycloakOidcProvider';
import { env } from '@/app/config/env';
import { useShellText } from '@/app/i18n/shellTranslations';
import { APP_CONTEXT_SLICE_KEY, type AppContextState } from '@/app/slices/appContextSlice';
import { APP_SESSION_SLICE_KEY, type AppSessionState } from '@/app/slices/appSessionSlice';
import { EDITOR_SESSION_SLICE_KEY, type EditorSessionState } from '@/app/slices/editorSessionSlice';
import { editorCan } from '@/app/ports/editorPort';

/** How often the desktops are read when the backend does not say (its heartbeat). */
const DEFAULT_HEARTBEAT_SECS = 30;

/**
 * The desktops a project is open on, re-read as often as they renew (not while
 * the tab is hidden); none on a Studio without them.
 */
function useDesktopSessions(projectId: string | null): DesktopSession[] {
  const [sessions, setSessions] = useState<{ project: string; items: DesktopSession[] } | null>(null);
  useEffect(() => {
    if (!projectId || !apiRegistry.has(DesktopApiService)) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let shown: (() => void) | undefined;
    const read = async () => {
      let every = DEFAULT_HEARTBEAT_SECS;
      try {
        const found =
          (await apiRegistry.getService(DesktopApiService).sessions({ projectId }).fetch({ staleTime: 0 }))?.items ?? [];
        if (!alive) return;
        setSessions({ project: projectId, items: found });
        every = found[0]?.heartbeat_secs ?? every;
      } catch {
        // Nothing to show, and no error: the button is still the way to open one.
        if (alive) setSessions({ project: projectId, items: [] });
      }
      if (alive) timer = setTimeout(() => (shown = runWhenVisible(() => void read())), every * 1000);
    };
    void read();
    return () => {
      alive = false;
      clearTimeout(timer);
      shown?.();
    };
  }, [projectId]);
  return sessions && sessions.project === projectId ? sessions.items : [];
}

/** Hands a link to the desktop app, and notices when nothing took it: the app taking it takes the focus. */
function useDesktopLauncher(): { launch: (link: string) => void; missing: boolean } {
  const [missing, setMissing] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const launch = (link: string) => {
    setMissing(false);
    clearTimeout(timer.current);
    const taken = () => clearTimeout(timer.current);
    window.addEventListener('blur', taken, { once: true });
    timer.current = setTimeout(() => {
      window.removeEventListener('blur', taken);
      setMissing(true);
    }, NO_APP_AFTER_MS);
    window.location.assign(link);
  };
  return { launch, missing };
}

/** Whether the editor is the screen on display: the bar over it is then the slim one. */
export function useEditorShown(): boolean {
  return useAppSelector((state) => !!(state[EDITOR_SESSION_SLICE_KEY] as EditorSessionState | undefined)?.shown);
}

/** One compact action: an icon, its name for a screen reader, its tooltip; a finger's size on a phone. */
const ICON_BUTTON =
  'inline-flex size-7 shrink-0 items-center justify-center rounded-md text-muted-foreground outline-none ' +
  'hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring ' +
  'disabled:pointer-events-none disabled:opacity-40 max-[899px]:size-9';

/** Reload, Stop and Desktop app as icons, for the bar over the editor; nothing off the editor. */
export function EditorActions() {
  const t = useShellText();
  const session = useAppSelector((state) => state[EDITOR_SESSION_SLICE_KEY] as EditorSessionState | undefined);
  const project = useAppSelector(
    (state) => (state[APP_CONTEXT_SLICE_KEY] as AppContextState | undefined)?.project ?? null
  );
  const me = useAppSelector((state) => (state[APP_SESSION_SLICE_KEY] as AppSessionState | undefined)?.profile?.id);
  const desktops = useDesktopSessions(session?.shown ? (project?.id ?? null) : null);
  const { launch, missing } = useDesktopLauncher();
  const [confirming, setConfirming] = useState(false);
  const [stopping, setStopping] = useState(false);

  if (!session?.shown || !project) return null;
  const up = session.phase === 'ready' || session.phase === 'launching';
  // The desktop hand-off is the runtime's to offer (ADR-0080 §2): an IDE without a desktop app has none.
  const desktop = editorCan(session.runtime, 'desktop');
  const names = desktopNames(desktops, me, {
    unnamed: t('editor_desktop_unnamed'),
    you: (device) => t('editor_desktop_you', { device }),
  });
  const presence =
    names.length > 0 ? t.count('editor_desktop_open_on', names.length, { names: names.join(', ') }) : null;

  const stop = async () => {
    setStopping(true);
    try {
      await new Promise<void>((resolve) => {
        eventBus.emit('app/editor/session/stop', { done: resolve });
      });
    } finally {
      setStopping(false);
      setConfirming(false);
    }
  };

  if (confirming) {
    return (
      <span
        className="inline-flex min-w-0 items-center gap-1 text-label"
        role="group"
        data-editor-actions
        data-editor-stop-confirm
      >
        <span className="truncate text-muted-foreground max-[639px]:sr-only">{t('editor_stop_confirm')}</span>
        <button
          type="button"
          className={`${ICON_BUTTON} text-destructive hover:text-destructive`}
          disabled={stopping}
          title={t('editor_stop_confirm')}
          onClick={() => void stop()}
        >
          <Check aria-hidden="true" className="size-4" />
          <span className="sr-only">{t('editor_stop')}</span>
        </button>
        <button
          type="button"
          className={ICON_BUTTON}
          disabled={stopping}
          title={t('editor_stop_cancel')}
          onClick={() => setConfirming(false)}
        >
          <X aria-hidden="true" className="size-4" />
          <span className="sr-only">{t('editor_stop_cancel')}</span>
        </button>
      </span>
    );
  }

  return (
    <span className="inline-flex min-w-0 items-center gap-0.5 text-label" role="group" data-editor-actions>
      <button
        type="button"
        className={ICON_BUTTON}
        disabled={!up}
        title={t('editor_reload_title')}
        onClick={() => eventBus.emit('app/editor/session/reload')}
      >
        <RotateCw aria-hidden="true" className="size-4" />
        <span className="sr-only">{t('editor_reload')}</span>
      </button>
      <button
        type="button"
        className={ICON_BUTTON}
        disabled={!up}
        title={t('editor_stop_title')}
        onClick={() => setConfirming(true)}
      >
        <Square aria-hidden="true" className="size-3.5" />
        <span className="sr-only">{t('editor_stop')}</span>
      </button>
      {desktop && (
        <button
          type="button"
          className={`${ICON_BUTTON} relative`}
          title={presence ? `${t('editor_desktop_title')}\n${presence}` : t('editor_desktop_title')}
          data-open-desktop
          onClick={() =>
            launch(
              desktopLink(
                { id: project.id, name: project.name },
                { origin: window.location.origin, issuer: env.oidcIssuer ?? DEFAULT_ISSUER }
              )
            )
          }
        >
          <Monitor aria-hidden="true" className="size-4" />
          <span className="sr-only">{t('editor_desktop')}</span>
          {/* Open on a desktop now: a dot here, the names in the tooltip. */}
          {presence && (
            <span className="absolute right-1 top-1 size-1.5 rounded-full bg-primary" aria-hidden="true" />
          )}
        </button>
      )}
      {desktop && presence && (
        <span className="sr-only" data-desktop-presence>
          {presence}
        </span>
      )}
      {desktop && missing && (
        <span className="min-w-0 truncate text-muted-foreground" data-desktop-missing>
          <span className="max-[639px]:sr-only">{t('editor_desktop_missing')} </span>
          <a className="underline" href={DESKTOP_DOWNLOAD_URL} target="_blank" rel="noreferrer">
            {t('editor_desktop_get')}
          </a>
        </span>
      )}
    </span>
  );
}
