/**
 * The steps of an IDE launch as the loader over the editor shows them, from
 * what the backend says (the `session.await_ready` run's phase) and the
 * project's clone status. Pure, so the order and the wording keys are tested
 * without a screen.
 */
import type { EditorLaunchStage, EditorSourceClone } from '@/app/slices/editorSessionSlice';

/**
 * The readiness run's phase as a stage (`studio_session/ready_task.rs`,
 * `starting_phase`); `null` for a phase this portal has no step for, which
 * leaves the stage where it was.
 */
export function launchStageOf(phase: string | null | undefined): EditorLaunchStage | null {
  switch (phase) {
    case 'starting':
    case 'scheduling':
      return 'workspace';
    case 'attaching_volume':
      return 'volume';
    case 'creating_disk':
      return 'disk';
    case 'booting':
      return 'booting';
    case 'starting_editor':
      return 'editor';
    default:
      return null;
  }
}

export type LaunchStepId = 'workspace' | 'volume' | 'disk' | 'booting' | 'clone' | 'editor' | 'opening';
export type LaunchStepState = 'done' | 'active' | 'pending';

export interface LaunchStep {
  id: LaunchStepId;
  state: LaunchStepState;
}

export interface LaunchProgress {
  steps: LaunchStep[];
  /** The step the headline names: the furthest one under way. */
  current: LaunchStepId;
  /** The source being cloned while clones run: which, and its place among them (1-based). */
  cloning: { repository: string; index: number; total: number } | null;
  /** 0..1, for the bar: done steps count whole, the one under way half. */
  fraction: number;
}

const ORDER: readonly LaunchStepId[] = ['workspace', 'volume', 'disk', 'booting', 'clone', 'editor', 'opening'];

/**
 * Where a launch is. The sources are cloned by the session once its container
 * runs, beside the editor booting (the entrypoint clones behind the IDE), so
 * their step is under way from `editor` on until every source has an outcome,
 * and is left out for a project without sources.
 */
export function launchProgress(stage: EditorLaunchStage | null, clones: readonly EditorSourceClone[]): LaunchProgress {
  const at: LaunchStepId = stage ?? 'workspace';
  const atIndex = ORDER.indexOf(at);
  const settled = clones.filter((c) => c.state !== 'never').length;
  const clonesRunning = ORDER.indexOf('editor') <= atIndex;

  const steps: LaunchStep[] = ORDER.filter((id) => {
    // A virtual machine's own steps show while they are under way.
    if (id === 'booting' || id === 'disk') return at === id;
    return id !== 'clone' || clones.length > 0;
  }).map((id) => {
    if (id === 'clone') {
      const state: LaunchStepState = settled === clones.length ? 'done' : clonesRunning ? 'active' : 'pending';
      return { id, state };
    }
    const index = ORDER.indexOf(id);
    return { id, state: index < atIndex ? 'done' : index === atIndex ? 'active' : 'pending' };
  });

  const pending = clones.find((c) => c.state === 'never');
  const cloning =
    clonesRunning && pending ? { repository: pending.repository, index: settled + 1, total: clones.length } : null;

  const worth = steps.reduce((sum, step) => sum + (step.state === 'done' ? 1 : step.state === 'active' ? 0.5 : 0), 0);
  return { steps, current: at, cloning, fraction: steps.length ? worth / steps.length : 0 };
}

/** Seconds as the loader shows them: `42 s`, `1:05`. */
export function elapsedText(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  if (s < 60) return `${s} s`;
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}
