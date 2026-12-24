// What the boundary has switched on, readable without the services that switch it:
// the terminal and the Explorer ask on every action and must stay light to load.

import { boundaryShowsFile } from '../common/glasshouse-boundary';

/** Whether the Glasshouse boundary is on. */
export function glasshouseBoundaryOn(): boolean {
    return document.body.dataset.glasshouseBoundary === 'on';
}

/** Whether the boundary keeps the terminal closed: it is on, and its policy has no terminal. */
export function glasshouseTerminalOff(): boolean {
    return document.body.dataset.glasshouseTerminal === 'off';
}

/** Whether only plain documents are shown and opened. */
export function glasshouseTextOnly(): boolean {
    return document.body.dataset.glasshouseTextOnly === 'on';
}

let textFiles: readonly string[] = [];

/** The file kinds "text files only" keeps, from the session's boundary policy. */
export function setGlasshouseTextFiles(kinds: readonly string[]): void {
    textFiles = kinds;
}

export function glasshouseTextFiles(): readonly string[] {
    return textFiles;
}

/** Whether "text files only" leaves this file name visible under the session's policy. */
export function glasshouseShowsFile(name: string): boolean {
    return boundaryShowsFile(name, textFiles);
}
