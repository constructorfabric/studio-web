// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { ideUrlFor } from './ideLayout';

const SESSION = '/session/ide/s-1/?token=abc';

describe("the IDE's address per edition", () => {
  it('asks for the Glasshouse layout on that edition, the token kept', () => {
    expect(ideUrlFor(SESSION, 'glasshouse')).toBe(
      '/session/ide/s-1/?token=abc&studioLayout=glasshouse'
    );
    expect(ideUrlFor(SESSION, ' GlassHouse ')).toContain('studioLayout=glasshouse');
  });

  it('leaves the address alone on studio, an unknown edition and none', () => {
    expect(ideUrlFor(SESSION, 'studio')).toBe(SESSION);
    expect(ideUrlFor(SESSION, 'someday')).toBe(SESSION);
    expect(ideUrlFor(SESSION, undefined)).toBe(SESSION);
  });

  it('keeps every other parameter and the fragment, on an absolute address too', () => {
    const url = 'https://studio.example/session/ide/s-1/?token=a%2Bb&x=1#/workspace';
    const out = ideUrlFor(url, 'glasshouse');
    expect(out).toBe(
      'https://studio.example/session/ide/s-1/?token=a%2Bb&x=1&studioLayout=glasshouse#/workspace'
    );
    expect(new URL(out).searchParams.get('token')).toBe('a+b');
  });

  it('adds the parameter to an address with no query', () => {
    expect(ideUrlFor('/session/ide/s-1/', 'glasshouse')).toBe(
      '/session/ide/s-1/?studioLayout=glasshouse'
    );
  });

  it('does not say it twice, and replaces another layout', () => {
    const once = ideUrlFor(SESSION, 'glasshouse');
    expect(ideUrlFor(once, 'glasshouse')).toBe(once);
    expect(ideUrlFor('/ide/?studioLayout=workbench&token=t', 'glasshouse')).toBe(
      '/ide/?token=t&studioLayout=glasshouse'
    );
  });
});
