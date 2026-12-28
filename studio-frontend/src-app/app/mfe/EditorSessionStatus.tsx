// @cpt-dod:cpt-studiofrontend-dod-editor-session-states:p1
/**
 * What the editor's session is doing, drawn by the shell over the editor's
 * slot while the editor is on screen. The slot stays mounted underneath.
 */
import { useEffect, useState, useSyncExternalStore } from 'react';
import { sizeChoice } from './sessionSizeChoice';
import { eventBus, useAppSelector } from '@gears-frontx/react';
import { Button } from '@gears-frontx/ui-kit/button';
import { Check, Circle, Copy, Download, LoaderCircle, ShieldCheck, X } from 'lucide-react';
import { env } from '@/app/config/env';
import type { ScreenText } from '@constructor-studio/mfe-shared';
import { useShellText } from '@/app/i18n/shellTranslations';
import {
  EDITOR_SESSION_SLICE_KEY,
  type EditorCloneProblem,
  type EditorSessionFailure,
  type EditorSessionState,
  type EditorSourceClone,
} from '@/app/slices/editorSessionSlice';
import { elapsedText, launchProgress, type LaunchProgress, type LaunchStepId } from './editorLaunchSteps';

/** The backend's own words where it gave some. Exhaustive: a new kind without a line here does not compile. */
function reason(failure: EditorSessionFailure, t: ScreenText): string {
  switch (failure.kind) {
    case 'refused':
      return failure.detail ?? t('editor_session_reason_refused');
    case 'run':
      return failure.error ?? t('editor_session_reason_run');
    case 'unavailable':
      return t('editor_session_reason_unavailable');
    case 'device':
      return t('editor_session_reason_device');
    case 'stopped':
      return t('editor_session_reason_stopped');
    case 'ended':
      return t('editor_session_reason_ended');
    case 'timeout':
      return t('editor_session_reason_timeout');
    case 'read':
      return t('editor_session_reason_read');
    case 'unanswered':
      return t('editor_session_reason_unanswered');
    case 'unexpected':
      return t('editor_session_reason_unexpected');
    case 'sources':
      return t('editor_session_reason_sources');
  }
}

/** Causes and actions the portal words itself (the backend's `CloneCause` / `CloneAction`); any other keeps the backend's sentence. */
const CLONE_CAUSES: ReadonlySet<string> = new Set([
  'no_connection',
  'connection_not_found',
  'connection_personal',
  'held_outside',
  'token_unreadable',
  'provider_refused',
  'repository_not_found',
  'unreachable',
  'provider_error',
  'not_http',
]);
const CLONE_ACTIONS: ReadonlySet<string> = new Set([
  'connect',
  'reconnect',
  'ask_admin',
  'check_repository',
  'retry',
  'pick_branch',
]);

/** One source that could not be cloned: which, why, and what fixes it. */
function cloneProblemText(problem: EditorCloneProblem, t: ScreenText): { cause: string; action: string | null } {
  const cause =
    problem.cause === 'branch_not_found' && problem.detail
      ? t('editor_clone_cause_branch_not_found', { branch: problem.detail })
      : problem.cause && CLONE_CAUSES.has(problem.cause)
        ? t(`editor_clone_cause_${problem.cause}`)
        : (problem.causeText ?? t('editor_clone_cause_unknown'));
  const action =
    problem.action && CLONE_ACTIONS.has(problem.action) ? t(`editor_clone_action_${problem.action}`) : problem.actionText;
  return { cause, action };
}

/** One source that could not be cloned: which, why, and what fixes it. */
function CloneProblem({ problem, t }: { problem: EditorSourceClone; t: ScreenText }) {
  const { cause, action } = cloneProblemText(problem, t);
  return (
    <div data-editor-clone-problem={problem.repository}>
      <div className="font-medium text-foreground">{t('editor_clone_failed', { repository: problem.repository })}</div>
      <div className="text-muted-foreground">{cause}</div>
      {action && <div className="text-muted-foreground">{action}</div>}
    </div>
  );
}

/**
 * The project's sources and how each last clone went: cloned, failed (why,
 * and what fixes it), or still to come. A source that failed is opened
 * without, or the IDE never answers; the list says which.
 */
function SourceChecklist({ clones, t }: { clones: EditorSourceClone[]; t: ScreenText }) {
  if (clones.length === 0) return null;
  return (
    <ul className="flex flex-col gap-2 text-label" data-editor-clone-list>
      {clones.map((clone) => (
        <li key={clone.repository} className="flex min-w-0 items-start gap-2" data-editor-clone={clone.state}>
          {clone.state === 'cloned' && <Check className="mt-0.5 size-4 shrink-0 text-success" aria-hidden="true" />}
          {clone.state === 'failed' && <X className="mt-0.5 size-4 shrink-0 text-destructive" aria-hidden="true" />}
          {clone.state === 'never' && <Circle className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden="true" />}
          <div className="min-w-0 break-words">
            {clone.state === 'failed' ? (
              <CloneProblem problem={clone} t={t} />
            ) : (
              <span className={clone.state === 'cloned' ? 'text-foreground' : 'text-muted-foreground'}>
                {t(clone.state === 'cloned' ? 'editor_clone_cloned' : 'editor_clone_waiting', { repository: clone.repository })}
              </span>
            )}
          </div>
        </li>
      ))}
    </ul>
  );
}

/** A step's words: the clone step names the source under way and its place among them. */
function stepText(id: LaunchStepId, progress: LaunchProgress, t: ScreenText): string {
  if (id === 'clone' && progress.cloning) {
    const { repository, index, total } = progress.cloning;
    return t('editor_launch_step_cloning', { repository, index, total });
  }
  return t(`editor_launch_step_${id}`);
}

/** Seconds since the loader appeared, ticking once a second. */
function useElapsed(): number {
  const [since] = useState(() => Date.now());
  const [now, setNow] = useState(since);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  return Math.floor((now - since) / 1000);
}

/**
 * The loader while the session comes up and until the IDE in the frame
 * answers: a bar, the step under way in words, the time it has taken, the
 * steps, and the sources' checklist.
 */
function Launching({ session, t }: { session: EditorSessionState; t: ScreenText }) {
  const clones = session.clones ?? [];
  const progress = launchProgress(session.stage ?? null, clones);
  const elapsed = useElapsed();
  return (
    // Until the IDE in the frame answers, not only until the backend says ready (editor-bridge.md).
    <div
      className="absolute inset-0 flex items-center justify-center overflow-auto bg-card px-4 py-6"
      role="status"
      data-editor-session="launching"
      data-editor-launch-step={progress.current}
    >
      <div className="flex w-full max-w-md flex-col gap-4">
        <div className="flex items-center gap-3">
          <LoaderCircle className="size-5 shrink-0 animate-spin text-primary" aria-hidden="true" />
          <div className="min-w-0 flex-1 text-body font-medium text-foreground" data-editor-launch-headline>
            {stepText(progress.current, progress, t)}
          </div>
          <div className="shrink-0 text-label tabular-nums text-muted-foreground" data-editor-launch-elapsed>
            {elapsedText(elapsed)}
          </div>
        </div>
        <div
          className="h-1 w-full overflow-hidden rounded-full bg-muted"
          role="progressbar"
          aria-label={t('editor_session_launching')}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(progress.fraction * 100)}
        >
          <div className="h-full rounded-full bg-primary transition-[width] duration-500" style={{ width: `${Math.round(progress.fraction * 100)}%` }} />
        </div>
        <ol className="flex flex-col gap-1.5 text-label" data-editor-launch-steps>
          {progress.steps.map((step) => (
            <li key={step.id} className="flex items-center gap-2" data-editor-launch-step-state={step.state} data-step={step.id}>
              {step.state === 'done' && <Check className="size-4 shrink-0 text-success" aria-hidden="true" />}
              {step.state === 'active' && <LoaderCircle className="size-4 shrink-0 animate-spin text-primary" aria-hidden="true" />}
              {step.state === 'pending' && <Circle className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />}
              <span className={step.state === 'pending' ? 'text-muted-foreground' : 'text-foreground'}>{stepText(step.id, progress, t)}</span>
            </li>
          ))}
        </ol>
        {session.reloaded && (
          <div className="text-label text-muted-foreground" data-editor-launch-reloaded>
            {t('editor_launch_reloaded')}
          </div>
        )}
        <SourceChecklist clones={clones} t={t} />
      </div>
    </div>
  );
}

/**
 * The installation opens an IDE only in one browser and this is another:
 * why, where to get it, and this page's address to open there. Which browser
 * and where it is downloaded are the installation's (`env.requiredBrowserName`,
 * `env.requiredBrowserDownloadUrl`, set by the edition's values): unnamed, the
 * screen says "the browser this installation requires"; with no address, it
 * offers no download.
 */
function BrowserRequired({ t }: { t: ScreenText }) {
  const [copied, setCopied] = useState(false);
  const browser = env.requiredBrowserName;
  const downloadUrl = env.requiredBrowserDownloadUrl;
  // A named browser fills `{browser}`; an unnamed one has its own sentences,
  // since a description does not decline like a name in every language.
  const said = (key: string) => (browser ? t(key, { browser }) : t(`${key}_unnamed`));
  const copy = () => {
    void navigator.clipboard?.writeText(window.location.href).then(
      () => setCopied(true),
      () => undefined
    );
  };
  return (
    <div className="absolute inset-0 flex items-center justify-center overflow-auto bg-card px-4 py-6" role="alert" data-editor-session="browser-required">
      <div className="flex w-full max-w-md flex-col gap-4">
        <div className="flex size-12 items-center justify-center rounded-full bg-primary/10 text-primary">
          <ShieldCheck className="size-6" aria-hidden="true" />
        </div>
        <div className="flex flex-col gap-1.5">
          <div className="text-lg font-semibold text-foreground">{said('editor_browser_required_title')}</div>
          <div className="text-body text-muted-foreground">{said('editor_browser_required_body')}</div>
        </div>
        <div className="flex flex-wrap gap-2">
          {/* A link, not the kit's Button: it is a place to go, and drawn by the
              shell's own classes it shows on every theme. */}
          {downloadUrl && (
            <a
              href={downloadUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-2 rounded-md bg-primary px-4 py-2 text-body font-medium text-primary-foreground no-underline hover:bg-primary/90"
              data-browser-download
            >
              <Download className="size-4 shrink-0" aria-hidden="true" />
              {said('editor_browser_required_download')}
            </a>
          )}
          <button
            type="button"
            onClick={copy}
            className="inline-flex items-center gap-2 rounded-md border border-border bg-card px-4 py-2 text-body font-medium text-foreground hover:bg-muted"
            data-browser-copy-link
          >
            {copied ? <Check className="size-4 shrink-0" aria-hidden="true" /> : <Copy className="size-4 shrink-0" aria-hidden="true" />}
            {copied ? t('editor_browser_required_copied') : t('editor_browser_required_copy_link')}
          </button>
        </div>
        {downloadUrl && (
          <a
            href={downloadUrl}
            target="_blank"
            rel="noopener noreferrer"
            className="break-all text-label text-primary underline-offset-2 hover:underline"
            data-browser-download-url
          >
            {downloadUrl}
          </a>
        )}
        <div className="text-label text-muted-foreground">{said('editor_browser_required_then')}</div>
      </div>
    </div>
  );
}

export function EditorSessionStatus() {
  const t = useShellText();
  const session = useAppSelector(
    (state) => state[EDITOR_SESSION_SLICE_KEY] as EditorSessionState | undefined
  );
  const choice = useSyncExternalStore(sizeChoice.subscribe, sizeChoice.current);
  if (!session?.shown) return null;
  if (choice) return (
    <div className="absolute inset-0 z-10 flex flex-col items-center justify-center gap-3 bg-background" role="group" aria-label={t('editor_choose_size')}>
      <h2 className="font-semibold">{t('editor_choose_size')}</h2>
      {choice.sizes.map((size) => (
        <Button key={size.id} onClick={() => choice.select(size.id)}>
          {size.runtime && <>{t(size.runtime === 'vm' ? 'editor_runtime_vm' : 'editor_runtime_pod')} · </>}
          {size.id} · {size.vcpus} vCPU · {size.memory_gib} GiB · {size.gpus} GPU
        </Button>
      ))}
    </div>
  );
  const clones = session.clones ?? [];

  if (session.phase === 'launching') return <Launching session={session} t={t} />;

  if (session.phase !== 'failed' || !session.failure) return null;
  if (session.failure.kind === 'device') return <BrowserRequired t={t} />;
  const failed = clones.filter((clone) => clone.state === 'failed');
  return (
    <div className="absolute inset-0 flex items-center justify-center overflow-auto bg-card px-4 py-6" role="alert" data-editor-session="failed">
      <div className="flex w-full max-w-md flex-col gap-3">
        <div className="flex items-center gap-2 text-body font-medium text-foreground">
          <X className="size-5 shrink-0 text-destructive" aria-hidden="true" />
          {t('editor_session_failed')}
        </div>
        <div className="text-label text-muted-foreground">{reason(session.failure, t)}</div>
        {failed.length > 0 && (
          <ul className="flex flex-col gap-2 text-label" data-editor-clone-problems>
            {failed.map((problem) => (
              <li key={problem.repository}>
                <CloneProblem problem={problem} t={t} />
              </li>
            ))}
          </ul>
        )}
        <div>
          <Button onClick={() => eventBus.emit('app/editor/session/retry')}>{t('editor_session_retry')}</Button>
        </div>
      </div>
    </div>
  );
}
