// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { EditorSourceClone } from '@/app/slices/editorSessionSlice';
import { elapsedText, launchProgress, launchStageOf } from './editorLaunchSteps';

const clone = (repository: string, state: EditorSourceClone['state']): EditorSourceClone => ({
  repository,
  state,
  cause: null,
  causeText: null,
  action: null,
  actionText: null,
  detail: null,
});

const states = (stage: Parameters<typeof launchProgress>[0], clones: EditorSourceClone[] = []) =>
  launchProgress(stage, clones).steps.map((step) => `${step.id}:${step.state}`);

describe('launchStageOf', () => {
  it("reads the readiness run's phases (studio_session/ready_task.rs) as steps", () => {
    expect(launchStageOf('starting')).toBe('workspace');
    expect(launchStageOf('scheduling')).toBe('workspace');
    expect(launchStageOf('attaching_volume')).toBe('volume');
    expect(launchStageOf('booting')).toBe('booting');
    expect(states('booting')).toContain('booting:active');
    expect(states('volume')).not.toContain('booting:pending');
    expect(launchStageOf('starting_editor')).toBe('editor');
  });

  it("shows a virtual machine's disk being made from its guest image as its own step", () => {
    expect(launchStageOf('creating_disk')).toBe('disk');
    expect(states('disk')).toEqual(['workspace:done', 'volume:done', 'disk:active', 'editor:pending', 'opening:pending']);
    expect(states('volume')).not.toContain('disk:pending');
  });

  it('has no step for a phase it does not know, or none', () => {
    expect(launchStageOf('something_new')).toBeNull();
    expect(launchStageOf(null)).toBeNull();
    expect(launchStageOf(undefined)).toBeNull();
  });
});

describe('launchProgress', () => {
  it('walks the steps in order, the clone step left out without sources', () => {
    expect(states(null)).toEqual(['workspace:active', 'volume:pending', 'editor:pending', 'opening:pending']);
    expect(states('volume')).toEqual(['workspace:done', 'volume:active', 'editor:pending', 'opening:pending']);
    expect(states('opening')).toEqual(['workspace:done', 'volume:done', 'editor:done', 'opening:active']);
  });

  it('clones beside the editor booting: pending before its container runs, under way after, done once each has an outcome', () => {
    const two = [clone('acme/web', 'never'), clone('acme/api', 'never')];
    expect(states('volume', two)).toContain('clone:pending');
    expect(states('editor', two)).toEqual([
      'workspace:done',
      'volume:done',
      'clone:active',
      'editor:active',
      'opening:pending',
    ]);
    expect(states('opening', [clone('acme/web', 'cloned'), clone('acme/api', 'failed')])).toContain('clone:done');
  });

  it('names the source being cloned and its place among them', () => {
    const progress = launchProgress('editor', [clone('acme/api', 'cloned'), clone('acme/web', 'never'), clone('acme/ui', 'never')]);
    expect(progress.current).toBe('editor');
    expect(progress.cloning).toEqual({ repository: 'acme/web', index: 2, total: 3 });
    expect(launchProgress('volume', [clone('acme/web', 'never')]).cloning).toBeNull();
  });

  it('fills the bar by the steps done, the one under way half', () => {
    expect(launchProgress(null, []).fraction).toBeCloseTo(0.125);
    expect(launchProgress('opening', []).fraction).toBeCloseTo(0.875);
  });
});

describe('elapsedText', () => {
  it('shows seconds, then minutes and seconds', () => {
    expect(elapsedText(0)).toBe('0 s');
    expect(elapsedText(42.7)).toBe('42 s');
    expect(elapsedText(65)).toBe('1:05');
    expect(elapsedText(-3)).toBe('0 s');
  });
});
