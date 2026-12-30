// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import { type FrontXApp } from '@gears-frontx/react';
import {
  STUDIO_SHARED_PROPERTY_CONTEXT_ARTIFACT,
  STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  STUDIO_SHARED_PROPERTY_CONTEXT_SECTION,
  STUDIO_SHARED_PROPERTY_CONTEXT_WORKSPACE,
  STUDIO_SHARED_PROPERTY_SESSION_PROFILE,
  STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL,
  STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY,
} from '@constructor-studio/mfe-shared';
import { APP_CONTEXT_SLICE_KEY } from '@/app/slices/appContextSlice';
import { publishFrameUrl, publishSelectedArtifact, publishStudioContext } from './sharedContext';

describe('publishStudioContext', () => {
  it('seeds every context property the MFEs may declare as required', () => {
    const updateSharedProperty = vi.fn();
    const app = {
      // Nothing is in scope yet at bootstrap: this is the empty session.
      store: { getState: () => ({}) },
      mfeRegistry: { updateSharedProperty },
    } as unknown as FrontXApp;

    publishStudioContext(app);

    const seeded = updateSharedProperty.mock.calls.map(([property]) => property);
    // The section used to be the one left out, so an MFE requiring it read
    // `undefined` where every sibling property read `null`.
    expect(seeded).toEqual(
      expect.arrayContaining([
        STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION,
        STUDIO_SHARED_PROPERTY_CONTEXT_WORKSPACE,
        STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
        STUDIO_SHARED_PROPERTY_CONTEXT_SECTION,
        STUDIO_SHARED_PROPERTY_CONTEXT_ARTIFACT,
        STUDIO_SHARED_PROPERTY_SESSION_PROFILE,
      ])
    );
    expect(updateSharedProperty).toHaveBeenCalledWith(
      STUDIO_SHARED_PROPERTY_CONTEXT_SECTION,
      null
    );
    expect(updateSharedProperty).toHaveBeenCalledWith(
      STUDIO_SHARED_PROPERTY_CONTEXT_ARTIFACT,
      null
    );
  });
});

describe('publishSelectedArtifact', () => {
  it('publishes the artifact the slice holds, field for field', () => {
    const artifact = { artifactId: 'n-1', repository: 'group/repo', path: 'docs/a.md', kind: 'file' };
    const updateSharedProperty = vi.fn();
    const app = {
      store: { getState: () => ({ [APP_CONTEXT_SLICE_KEY]: { artifact } }) },
      mfeRegistry: { updateSharedProperty },
    } as unknown as FrontXApp;

    publishSelectedArtifact(app);

    expect(updateSharedProperty).toHaveBeenCalledWith(STUDIO_SHARED_PROPERTY_CONTEXT_ARTIFACT, artifact);
  });
});

describe('publishFrameUrl', () => {
  it('publishes the frame address under the property and the id it had before', () => {
    const updateSharedProperty = vi.fn();
    const app = { mfeRegistry: { updateSharedProperty } } as unknown as FrontXApp;

    publishFrameUrl(app, 'http://localhost:3080/');

    // A kit bundle built before the property had its id still reads the old one.
    expect(updateSharedProperty.mock.calls).toEqual([
      [STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL, 'http://localhost:3080/'],
      [STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY, 'http://localhost:3080/'],
    ]);
  });

  it('publishes null when there is no address', () => {
    const updateSharedProperty = vi.fn();
    const app = { mfeRegistry: { updateSharedProperty } } as unknown as FrontXApp;

    publishFrameUrl(app, null);

    expect(updateSharedProperty).toHaveBeenCalledWith(STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL, null);
    expect(updateSharedProperty).toHaveBeenCalledWith(STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY, null);
  });
});
