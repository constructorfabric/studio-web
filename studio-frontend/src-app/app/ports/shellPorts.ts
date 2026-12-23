/**
 * The shell's ports (ADR-0079 §4, the portal's side): what a kit hands the
 * shell, read where the shell needs it. The shell declares the port and never
 * names who fills it; a kit fills it from its shell module,
 * `kits/<slug>/shell/src/index.ts`, which `main.tsx` collects by pattern, so
 * adding a kit changes no shell file. The ports' types are the shell SDK's
 * (`@constructor-studio/shell-sdk/ports`), which the kit builds against.
 *
 * A port nobody filled is absent, and the shell works without it: no kit is
 * needed for an empty Studio (ADR-0079 §1). A filled port may still find its
 * kit's gear absent (404/503, `KIT_NOT_INSTALLED`): it answers as it would for
 * nothing to say, never with an error the shell shows.
 */

import type { KitShell, KitShellContext, ShellPortName, ShellPorts } from '@constructor-studio/shell-sdk/ports';

export type { KitShell, KitShellContext, ShellPortName, ShellPorts };

const filled = new Map<ShellPortName, { kit: string; value: unknown }>();

export const shellPortsContext: KitShellContext = {
  fill(kit, port, value) {
    const before = filled.get(port);
    if (before && before.kit !== kit) {
      console.warn(`[shell-ports] ${port}: ${kit} replaces ${before.kit}`);
    }
    filled.set(port, { kit, value });
  },
};

/** The port as a kit filled it, or `undefined` where no kit did. */
export function shellPort<K extends ShellPortName>(port: K): ShellPorts[K] | undefined {
  return filled.get(port)?.value as ShellPorts[K] | undefined;
}

/** Run every kit's shell module (`import.meta.glob` of `kits/*\/shell/src/index.ts`). */
export function contributeKits(modules: Record<string, { default?: unknown }>): void {
  for (const [path, module] of Object.entries(modules)) {
    if (typeof module.default !== 'function') {
      console.warn(`[shell-ports] ${path} has no default export to run`);
      continue;
    }
    (module.default as KitShell)(shellPortsContext);
  }
}

/** Empty every port: for tests. */
export function resetShellPorts(): void {
  filled.clear();
}
