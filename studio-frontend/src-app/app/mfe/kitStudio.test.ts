// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { checkKitStudio, kitStudioOf } from './kitStudio';

describe('kitStudioOf', () => {
  it('reads the range the pack wrote at the top of mfe-manifest.json', () => {
    expect(kitStudioOf({ config: { kit_studio: '^0.1' } })).toBe('^0.1');
  });

  it('is null when the bundle records none', () => {
    expect(kitStudioOf({ config: { manifest: {} } })).toBeNull();
    expect(kitStudioOf({ config: null })).toBeNull();
    expect(kitStudioOf({ config: { kit_studio: 1 } })).toBeNull();
  });
});

describe('checkKitStudio', () => {
  const item = (range: string | undefined) => ({
    kit_slug: 'hello-kit',
    config: range === undefined ? { manifest: {} } : { kit_studio: range },
  });

  it('passes a bundle built for this Studio, or one that says nothing', () => {
    expect(() => checkKitStudio(item('>=0.1.0, <0.3.0'), '0.2.5')).not.toThrow();
    expect(() => checkKitStudio(item(undefined), '0.2.5')).not.toThrow();
  });

  it('refuses one built for other Studio versions, naming both', () => {
    expect(() => checkKitStudio(item('^0.1'), '0.2.0')).toThrow(
      '`hello-kit` is built for Studio ^0.1, and this Studio is 0.2.0: install a version of the kit built for it',
    );
  });

  it('checks nothing when the shell does not know its version', () => {
    expect(() => checkKitStudio(item('^0.1'), null)).not.toThrow();
  });
});
