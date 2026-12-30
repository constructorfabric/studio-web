// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { nextStep, type ProjectPathStep, type ProjectStatus } from './projectStatus';

const step = (id: string, state: ProjectPathStep['state']): ProjectPathStep => ({
  step: id,
  title: id,
  state,
  flow: state,
  status: '',
  tab: 'sources',
  action: 'Open Sources',
});

describe('project status', () => {
  it('finds the step the server names as next', () => {
    const status = { next: 'types', path: [step('repos', 'done'), step('types', 'current')] } as ProjectStatus;
    expect(nextStep(status)?.step).toBe('types');
    expect(nextStep({ ...status, next: null })).toBeNull();
  });
});
