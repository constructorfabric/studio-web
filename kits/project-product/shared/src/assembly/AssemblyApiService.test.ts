// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { ASSEMBLY_API_BASE_URL, AssemblyApiService, startsGearMatch, withOrganization } from './AssemblyApiService';

describe('withOrganization', () => {
  it('names the organization it is given, once, and none when there is none', () => {
    expect(withOrganization('/assembly-strategy', 'o 1')).toBe('/assembly-strategy?organization_id=o%201');
    expect(withOrganization('/gear-matches?project_id=p1', 'o1')).toBe('/gear-matches?project_id=p1&organization_id=o1');
    expect(withOrganization('/assembly-strategy?organization_id=a', 'b')).toBe('/assembly-strategy?organization_id=a');
    expect(withOrganization('/assembly-strategy', null)).toBe('/assembly-strategy');
  });
});

describe('AssemblyApiService', () => {
  it('takes the organization from each read, so one organization never reads under another', () => {
    const svc = new AssemblyApiService();
    const first = svc.assemblyStrategy({ projectId: 'p1', org: 'o1' });
    const second = svc.assemblyStrategy({ projectId: 'p1', org: 'o2' });
    expect(first.key).toContain('/project-assembly-strategy?project_id=p1&organization_id=o1');
    expect(second.key).toContain('/project-assembly-strategy?project_id=p1&organization_id=o2');
    expect(svc.organizationAssemblyStrategy({ organizationId: 'o2' }).key).toContain(
      '/assembly-strategy?organization_id=o2'
    );
  });

  it('names a strategy other than the shipped one, and not the shipped one', () => {
    const svc = new AssemblyApiService();
    expect(svc.gearMatches({ projectId: 'p1', org: 'o1' }).key).toContain('/gear-matches?project_id=p1&organization_id=o1');
    expect(svc.gearMatches({ projectId: 'p1', strategy: 'gears_matcher', org: 'o1' }).key).toContain(
      '/gear-matches?project_id=p1&organization_id=o1'
    );
    expect(svc.gearMatch({ projectId: 'p1', matchId: 'latest', strategy: 'acme', org: null }).key).toContain(
      '/gear-matches/latest?project_id=p1&strategy=acme'
    );
  });

  it('gives only the start of a match an idempotency key', () => {
    expect(startsGearMatch(`${ASSEMBLY_API_BASE_URL}/gear-matches?project_id=p1`)).toBe(true);
    expect(startsGearMatch(`${ASSEMBLY_API_BASE_URL}/gear-matches`)).toBe(true);
    expect(startsGearMatch(`${ASSEMBLY_API_BASE_URL}/gear-matches/m1/cancel?project_id=p1`)).toBe(false);
    expect(startsGearMatch(`${ASSEMBLY_API_BASE_URL}/gear-match-decisions?project_id=p1`)).toBe(false);
  });
});
