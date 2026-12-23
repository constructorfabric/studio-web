import { beforeEach, describe, expect, it } from 'vitest';
import { noteSourcesAttached, sourcesAttachedInTab } from './sourcesAttached';

beforeEach(() => window.sessionStorage.clear());

describe('the sources this tab attached', () => {
  it('remembers each project once, for the whole tab', () => {
    expect(sourcesAttachedInTab('p-1')).toBe(false);
    noteSourcesAttached('p-1');
    noteSourcesAttached('p-1');
    expect(sourcesAttachedInTab('p-1')).toBe(true);
    expect(sourcesAttachedInTab('p-2')).toBe(false);
    expect(JSON.parse(window.sessionStorage.getItem('project/sources-attached-in-tab') ?? '[]')).toEqual(['p-1']);
  });
});
