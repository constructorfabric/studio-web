// @vitest-environment node
/**
 * What the ide kit's shell module fills: the shell runs it once at start and
 * reads each port where it needs it.
 */

import { describe, expect, it, vi } from 'vitest';
import type { KitShellContext, ShellPortName } from '@constructor-studio/shell-sdk/ports';

const { register } = vi.hoisted(() => ({ register: vi.fn() }));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { register, getService: vi.fn() },
}));

import ide from './index';
import { IdeControlApiService } from './ideControlApi';

function run(): Map<ShellPortName, unknown> {
  const filled = new Map<ShellPortName, unknown>();
  const context: KitShellContext = {
    fill: (kit, port, value) => {
      expect(kit).toBe('ide');
      filled.set(port, value);
    },
  };
  ide(context);
  return filled;
}

describe("the ide kit's shell module", () => {
  it('registers its control client and fills the editor and desktop ports', () => {
    const filled = run();
    expect(register).toHaveBeenCalledWith(IdeControlApiService);
    expect([...filled.keys()].sort()).toEqual(['desktop.openFile', 'editor.connect', 'editor.url']);
  });

  it("gives the editor's frame the Glasshouse layout on that edition only", () => {
    const editorUrl = run().get('editor.url') as (url: string, edition: string | undefined) => string;
    expect(editorUrl('/session/ide/s-1/?token=abc', 'glasshouse')).toBe('/session/ide/s-1/?token=abc&studioLayout=glasshouse');
    expect(editorUrl('/session/ide/s-1/?token=abc', 'studio')).toBe('/session/ide/s-1/?token=abc');
  });
});
