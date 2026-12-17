import { describe, expect, it } from 'vitest';
import { SHARED_SINGLETONS } from '@constructor-studio/shell-sdk';
import { checkKitShared, describeSharedMismatches, kitSharedOf } from './kitShared';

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

describe('describeSharedMismatches: the shell SDK contract', () => {
  const shell = { react: '19.2.4', '@gears-frontx/mfes': '0.4.0' };

  it("names each module outside the contract's range, with the range and what the shell runs", () => {
    expect(describeSharedMismatches({ react: '18.3.1', '@gears-frontx/mfes': '0.5.1', '@reduxjs/toolkit': '3.0.0' }, shell)).toEqual([
      `react 18.3.1 (this Studio takes ${SHARED_SINGLETONS.react}, runs 19.2.4)`,
      `@gears-frontx/mfes 0.5.1 (this Studio takes ${SHARED_SINGLETONS['@gears-frontx/mfes']}, runs 0.4.0)`,
      `@reduxjs/toolkit 3.0.0 (this Studio takes ${SHARED_SINGLETONS['@reduxjs/toolkit']})`,
    ]);
  });

  it('accepts any version inside the range, a pre-release of the line included', () => {
    expect(describeSharedMismatches({ react: '19.0.0', '@gears-frontx/mfes': '0.4.7', '@gears-frontx/react': '0.2.0-alpha.3' }, shell)).toEqual([]);
  });

  it("refuses a pre-release of the next line", () => {
    expect(describeSharedMismatches({ '@gears-frontx/react': '0.3.0-alpha.1' }, {})).toHaveLength(1);
  });

  it('skips a module the contract does not list, even one the shell runs on another line, and what does not read', () => {
    expect(describeSharedMismatches({ lodash: '3.0.0', react: 'next' }, shell)).toEqual([]);
    expect(describeSharedMismatches({ extra: '2.0.0' }, { extra: '1.4.0' })).toEqual([]);
  });
});

describe('checkKitShared', () => {
  it('throws with every mismatch and what to do', () => {
    expect(() => checkKitShared({ config: { kit_shared: { react: '18.3.1' } } }, { react: '19.2.4' })).toThrow(
      `the kit was built against react 18.3.1 (this Studio takes ${SHARED_SINGLETONS.react}, runs 19.2.4); rebuild it with this Studio's shell SDK (kit-sdk.json)`,
    );
  });

  it('passes a package that says nothing, and holds one that does to the contract even outside a Vite build', () => {
    expect(() => checkKitShared({ config: {} }, { react: '19.2.4' })).not.toThrow();
    expect(() => checkKitShared({ config: { kit_shared: { react: '19.1.0' } } }, {})).not.toThrow();
    expect(() => checkKitShared({ config: { kit_shared: { react: '18.3.1' } } }, {})).toThrow(/react 18\.3\.1/);
  });
});
