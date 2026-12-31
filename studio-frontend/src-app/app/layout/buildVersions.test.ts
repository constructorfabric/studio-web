// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { DeployedVersions } from '@/app/api/AssemblyApiService';
import { buildReport, commitsDiffer, imageRef, portalBuildOf } from './buildVersions';

const versions: DeployedVersions = {
  backend: {
    commit: 'b'.repeat(40),
    source_ref: 'main',
    built_at: '2026-12-18T10:00:00Z',
    version: '0.1.0',
    features: ['graph', 'theia-bridge'],
  },
  chart: { name: 'studio-web', version: '0.1.0', app_version: '0.1.0', revision: 12 },
  edition: 'glasshouse',
  kits: [{ slug: 'audit', version: '0.1.0', level: 'required' }],
  images: [
    { component: 'backend', name: 'studio-backend', tag: 'sha-b' },
    { component: 'session', runtime: 'theia', name: 'cf-studio-theia-glasshouse', tag: 'sha-b', digest: 'sha256:00' },
  ],
  upstreams: [
    { name: 'gears-rust', commit: 'c'.repeat(40) },
    { name: 'toolkit', version: '0.16.0' },
  ],
};

describe('About this Studio', () => {
  it('reads the portal build, and nothing from what is not one', () => {
    expect(portalBuildOf({ commit: 'abc', source_ref: '', built_at: null })).toEqual({
      commit: 'abc',
      source_ref: null,
      built_at: null,
    });
    expect(portalBuildOf('<!doctype html>')).toBeNull();
    expect(portalBuildOf(null)).toBeNull();
  });

  it('warns only when both commits are known and differ', () => {
    expect(commitsDiffer('ABC', 'abc')).toBe(false);
    expect(commitsDiffer('abc', 'def')).toBe(true);
    expect(commitsDiffer(null, 'def')).toBe(false);
    expect(commitsDiffer('abc', undefined)).toBe(false);
  });

  it('names an image as a person pulls it, without a registry', () => {
    expect(imageRef(versions.images[1]!)).toBe('cf-studio-theia-glasshouse:sha-b@sha256:00');
  });

  it('copies every part as plain text, the mismatch said', () => {
    const report = buildReport({ commit: 'a'.repeat(40), source_ref: 'main', built_at: null }, versions);
    expect(report).toContain(`Portal: ${'a'.repeat(40)} (main)`);
    expect(report).toContain(`Backend: ${'b'.repeat(40)} (main, built 2026-12-18T10:00:00Z), version 0.1.0`);
    expect(report).toContain('different commits');
    expect(report).toContain('Chart: studio-web 0.1.0, app 0.1.0, revision 12');
    expect(report).toContain('Edition: glasshouse');
    expect(report).toContain('Kits: audit 0.1.0 (required)');
    expect(report).toContain('  session (theia): cf-studio-theia-glasshouse:sha-b@sha256:00');
    expect(report).toContain(`Upstreams: gears-rust ${'c'.repeat(40)}, toolkit 0.16.0`);
  });

  it('says what it does not know', () => {
    expect(buildReport(null, null)).toBe('Portal: unknown\nBackend: unknown');
  });
});
