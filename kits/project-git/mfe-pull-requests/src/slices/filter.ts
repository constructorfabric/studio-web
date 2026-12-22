import { createSlice, type ReducerPayload } from '@gears-frontx/react';
export type Filter = 'all' | 'open' | 'merged' | 'closed';
interface FilterState {
  project: string;
  filter: Filter;
}
const initialState: FilterState = { project: '', filter: 'all' };
const { slice, chooseFilter } = createSlice({
  name: 'pulls/filter',
  initialState,
  reducers: {
    chooseFilter: (_: FilterState, action: ReducerPayload<FilterState>) => action.payload,
  },
});
export { slice as pullSlice, chooseFilter };
declare module '@gears-frontx/react' {
  interface RootState {
    'pulls/filter': FilterState;
  }
}
