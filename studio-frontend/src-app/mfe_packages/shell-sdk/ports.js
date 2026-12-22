// The shell's ports (ADR-0079 §4), as a kit's part in the shell
// (`kits/<slug>/shell`) fills them. The types are ports.d.ts; the one value is
// here, so the shell and a kit read a runtime's capabilities the same way.

/**
 * Whether the runtime can do `capability`; an unknown runtime (older backend) can do everything.
 * @param {import('./ports').EditorRuntime | null | undefined} runtime
 * @param {string} capability
 * @returns {boolean}
 */
export function editorCan(runtime, capability) {
  return !runtime || runtime.capabilities.includes(capability);
}
