// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { buildOnChoice, buildOnInForce, withBuildOn } from './build-on';

describe('buildOn', () => {
  it('reads what the project chose', () => {
    expect(buildOnChoice({})).toBe('default');
    expect(buildOnChoice({ build_on: null })).toBe('default');
    expect(buildOnChoice({ build_on: { kind: 'ci' } })).toBe('ci');
    expect(buildOnChoice({ build_on: { kind: 'environment', environment_id: 'env-1' } })).toBe('environment');
  });

  it('changes build_on alone and sends the rest back as read', () => {
    const read = { build_on: { kind: 'environment' as const, environment_id: 'env-1' }, publish_to: { kind: 'environment' as const, environment_id: 'env-2' }, parts: [{ id: 'api' }] };
    expect(withBuildOn(read, 'ci')).toEqual({ ...read, build_on: { kind: 'ci' } });
    const cleared = withBuildOn(read, 'default');
    expect(cleared).toEqual({ publish_to: read.publish_to, parts: read.parts });
    expect('build_on' in cleared).toBe(false);
  });

  it("falls back to the organization's default", () => {
    expect(buildOnInForce({}, 'environment')).toBe('environment');
    expect(buildOnInForce({ build_on: { kind: 'ci' } }, 'environment')).toBe('ci');
    expect(buildOnInForce({}, undefined)).toBeNull();
  });
});
