import { describe, expect, it } from 'vitest';
import { checkKitShared, compatibleLine, kitSharedOf, sharedMismatches } from './kitShared';

describe('compatibleLine', () => {
  it('is the major from 1.0 on, and 0.<minor> below it', () => {
    expect(compatibleLine('19.2.4')).toBe('19');
    expect(compatibleLine('0.2.0-alpha.16')).toBe('0.2');
    expect(compatibleLine('^5.90.0')).toBe('5');
    expect(compatibleLine('v0.4.0')).toBe('0.4');
  });

  it('is null for what does not read as a version', () => {
    expect(compatibleLine('latest')).toBeNull();
    expect(compatibleLine('file:../x.tgz')).toBeNull();
  });
});

describe('kitSharedOf', () => {
  it('reads the field beside config before the one inside it', () => {
    expect(kitSharedOf({ config: { kit_shared: { react: '19.0.0' } }, kit_shared: { react: '18.0.0' } })).toEqual({ react: '18.0.0' });
    expect(kitSharedOf({ config: { kit_shared: { react: '19.0.0' } } })).toEqual({ react: '19.0.0' });
  });

  it('is null when neither says anything, and drops what is not a string', () => {
    expect(kitSharedOf({ config: { manifest: {} } })).toBeNull();
    expect(kitSharedOf({ config: null, kit_shared: null })).toBeNull();
    expect(kitSharedOf({ config: { kit_shared: { react: 19, 'react-dom': '19.2.4' } } })).toEqual({ 'react-dom': '19.2.4' });
  });
});

describe('sharedMismatches', () => {
  const shell = { react: '19.2.4', '@gears-frontx/mfes': '0.4.0' };

  it('names each module on another line', () => {
    expect(sharedMismatches({ react: '18.3.1', '@gears-frontx/mfes': '0.5.1' }, shell)).toEqual([
      'react 18.3.1 (this Studio runs 19.2.4)',
      '@gears-frontx/mfes 0.5.1 (this Studio runs 0.4.0)',
    ]);
  });

  it('accepts the same line at another minor or patch', () => {
    expect(sharedMismatches({ react: '19.0.0', '@gears-frontx/mfes': '0.4.7' }, shell)).toEqual([]);
  });

  it('skips a module the shell has no version of, and a version that does not read', () => {
    expect(sharedMismatches({ lodash: '3.0.0', react: 'next' }, shell)).toEqual([]);
  });
});

describe('checkKitShared', () => {
  it('throws with every mismatch and what to do', () => {
    expect(() => checkKitShared({ config: { kit_shared: { react: '18.3.1' } } }, { react: '19.2.4' })).toThrow(
      "the kit was built against react 18.3.1 (this Studio runs 19.2.4); rebuild it with this Studio's kit SDK (kit-sdk.json)",
    );
  });

  it('passes a package that says nothing, and a shell that knows no versions', () => {
    expect(() => checkKitShared({ config: {} }, { react: '19.2.4' })).not.toThrow();
    expect(() => checkKitShared({ config: { kit_shared: { react: '18.3.1' } } }, {})).not.toThrow();
  });
});
