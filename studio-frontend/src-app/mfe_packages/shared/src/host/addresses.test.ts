import { describe, expect, it } from 'vitest';
import { projectPlaceOf, pullRequestAddress } from './addresses';

describe("the shell's address of a pull request", () => {
  const place = { organizationId: 'o1', workspaceId: 'w1', projectId: 'p1' };

  it('names the project, its section and the pull request, each value encoded', () => {
    expect(pullRequestAddress(place, { repo: 'acme/web', number: 42 })).toBe(
      '?screen=projects;org=o1;workspace=w1;project=p1;section=pull-requests&repo=acme%2Fweb&number=42'
    );
    expect(pullRequestAddress({ ...place, projectId: 'a;b' }, { repo: 'g/app', number: 7 })).toBe(
      '?screen=projects;org=o1;workspace=w1;project=a%3Bb;section=pull-requests&repo=g%2Fapp&number=7'
    );
  });

  it("reads the project an address is at, and nothing where it names no project", () => {
    expect(projectPlaceOf('?screen=projects;org=o1;workspace=w1;project=p1;section=activity&act.q=x')).toEqual(place);
    expect(projectPlaceOf('?screen=projects;org=o1;workspace=w1;section=overview')).toBeNull();
    expect(projectPlaceOf('?screen=projects;workspace=w1;project=p1')).toBeNull();
    expect(projectPlaceOf('')).toBeNull();
  });

  it('builds again the address it reads', () => {
    const here = pullRequestAddress(place, { repo: 'g/app', number: 7 });
    expect(projectPlaceOf(here)).toEqual(place);
  });
});
