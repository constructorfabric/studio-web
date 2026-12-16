// What a kit's (or a portal MFE's) Vite build takes from the contract: the
// shared singletons it leaves external, so the bundle keeps their bare
// specifiers and the shell's handler hands it the shell's own instances.
//
//   import { sharedExternals } from '@constructor-studio/shell-sdk/vite';
//   build: { rollupOptions: { external: sharedExternals() } }
//
// Module Federation's own `shared` stays `{}`: the shell does not use it.

import { SHARED_MODULES } from './contract.js';

/** The modules a bundle must not carry: a fresh array, the contract's order. */
export function sharedExternals() {
  return [...SHARED_MODULES];
}
