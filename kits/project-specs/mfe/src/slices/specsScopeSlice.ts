/**
 * The project the Specs tab's state is for. In the project frame the Specs
 * slices started over on its nav slice's `openProject`; this realm learns its
 * project from the host in its root, so a change of project is an action of
 * its own (`effects/specsScopeEffects.ts`), and the root draws the tab once
 * the store has caught up with it.
 */

import { createSlice, type ReducerPayload } from '@gears-frontx/react';

export interface SpecsScopeState {
  /** The project the Specs slices hold state for; null before the first. */
  projectId: string | null;
}

const SLICE_KEY = 'projects/specsScope' as const;

const initialState: SpecsScopeState = { projectId: null };

const { slice, specsProjectOpened } = createSlice({
  name: SLICE_KEY,
  initialState,
  reducers: {
    /** Another project, or none: the Specs slices start over (their `extraReducers`). */
    specsProjectOpened: (state: SpecsScopeState, action: ReducerPayload<string | null>) => {
      state.projectId = action.payload;
    },
  },
});

export const specsScopeSlice = slice;
export { specsProjectOpened };
export const SPECS_SCOPE_SLICE_KEY = SLICE_KEY;

declare module '@gears-frontx/react' {
  interface RootState {
    'projects/specsScope': SpecsScopeState;
  }
}

export default slice.reducer;
