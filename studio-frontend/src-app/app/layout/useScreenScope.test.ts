import { describe, expect, it } from 'vitest';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';
import { screenScopeOf } from './useScreenScope';

const screen = (level: string, extra: Record<string, unknown> = {}): StudioScreenExtension =>
  ({ id: `ext.${level}`, entry: 'entry', presentation: { route: '/x', label: 'X', level, ...extra } }) as unknown as StudioScreenExtension;

const acme = { name: 'Acme' };

describe('screenScopeOf', () => {
  it('calls the platform and Admin screens the platform’s, whatever organization is picked', () => {
    expect(screenScopeOf('admin', screen('admin'), acme)).toEqual({ kind: 'platform' });
    expect(screenScopeOf('platform', screen('platform'), acme)).toEqual({ kind: 'platform' });
  });

  it('names the organization on its administration screens alone', () => {
    expect(screenScopeOf('organization', screen('organization', { administration: true }), acme)).toEqual({
      kind: 'organization',
      name: 'Acme',
    });
    expect(screenScopeOf('organization', screen('organization'), acme)).toBeNull();
    expect(screenScopeOf('organization', screen('organization', { administration: true }), null)).toBeNull();
    expect(screenScopeOf('project', screen('project'), acme)).toBeNull();
  });
});
