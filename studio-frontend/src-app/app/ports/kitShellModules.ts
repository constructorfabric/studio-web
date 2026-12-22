/**
 * Every kit's shell module, `kits/<slug>/shell/src/index.ts` beside
 * studio-frontend, by its path: what `main.tsx` hands `contributeKits`
 * (ADR-0079 §4). Vite reads the pattern when it builds, so it is spelled
 * here; a pattern that matched nothing would build, pass every other test
 * and leave the shell with no ports, so `kitShellModules.test.ts` holds it
 * to the kits' shell packages (`listKitLibraries`).
 */
export const kitShellModules = import.meta.glob<{ default?: unknown }>('../../../../kits/*/shell/src/index.ts', {
  eager: true,
});
