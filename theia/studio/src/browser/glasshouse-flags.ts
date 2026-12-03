// What the boundary has switched on, readable without the services that switch it:
// the terminal and the Explorer ask on every action and must stay light to load.

/** Whether the Glasshouse boundary is on. */
export function glasshouseBoundaryOn(): boolean {
    return document.body.dataset.glasshouseBoundary === 'on';
}

/** Whether only plain documents are shown and opened. */
export function glasshouseTextOnly(): boolean {
    return document.body.dataset.glasshouseTextOnly === 'on';
}
