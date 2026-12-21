/**
 * Opening and closing Connect source, and what it asks for.
 */

// @cpt-dod:cpt-studiofrontend-dod-project-sources-connect-overlay:p1
// @cpt-dod:cpt-studiofrontend-dod-project-sources-no-connection:p1
import { eventBus, type ChildMfeBridge } from '@gears-frontx/react';
import {
  STUDIO_EXTENSION_CONNECTION_CREATE,
  STUDIO_EXTENSION_PROJECT_SOURCES_CONNECT,
  closeOverlay,
  openOverlay,
} from '@constructor-studio/mfe-shared';
import type { RepositoryPick } from '../model/projectDraft';
import '../events/sourcesConnectEvents';

/**
 * This MFE's fourth extension. Must match `mfe.json`. Named in mfe-shared,
 * since the Specs kit's empty list opens it too.
 */
export const SOURCES_CONNECT_EXTENSION_ID = STUDIO_EXTENSION_PROJECT_SOURCES_CONNECT;

export function openSourcesConnect(bridge: ChildMfeBridge | null): void {
  openOverlay(bridge, SOURCES_CONNECT_EXTENSION_ID);
}

export function closeSourcesConnect(bridge: ChildMfeBridge | null): void {
  closeOverlay(bridge, SOURCES_CONNECT_EXTENSION_ID);
}

export function openConnectionForm(bridge: ChildMfeBridge | null): void {
  openOverlay(bridge, STUDIO_EXTENSION_CONNECTION_CREATE);
}

export function requestSourcesConnect(projectId: string, picks: RepositoryPick[]): void {
  eventBus.emit('mfe/projects/sources-connect-requested', { projectId, picks });
}
