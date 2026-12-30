// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { sourceSpecsFilter } from './specsFilter';

describe("a source's specs, as Sources opens them", () => {
  it("search the source's path, show confirmed types only, and drop the type chosen before", () => {
    expect(sourceSpecsFilter('acme/web')).toEqual({
      search: 'acme/web',
      filter: 'type_confirmed',
      documentType: null,
    });
  });
});
