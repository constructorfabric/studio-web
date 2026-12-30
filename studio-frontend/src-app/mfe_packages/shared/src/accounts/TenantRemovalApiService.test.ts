// @vitest-environment node
import { describe, expect, it } from 'vitest';
import {
  confirmsName,
  organizationRemovalPath,
  projectRemovalPath,
  workspaceRemovalPath,
} from './TenantRemovalApiService';

describe('deleting tenants through studio-organizations', () => {
  it('asks for the cascade only when it is meant', () => {
    expect(projectRemovalPath('p-1')).toBe('/projects?project_id=p-1');
    expect(workspaceRemovalPath('w-1')).toBe('/workspaces?workspace_id=w-1');
    expect(workspaceRemovalPath('w-1', true)).toBe('/workspaces?workspace_id=w-1&cascade=true');
    expect(organizationRemovalPath('o-1')).toBe('/organizations/o-1');
    expect(organizationRemovalPath('o-1', true)).toBe('/organizations/o-1?cascade=true');
  });

  it('encodes an id it is handed', () => {
    expect(projectRemovalPath('a/b')).toBe('/projects?project_id=a%2Fb');
  });

  it('confirms with the name itself, spaces around it aside, and never with an empty one', () => {
    expect(confirmsName('Billing', 'Billing')).toBe(true);
    expect(confirmsName('  Billing ', 'Billing')).toBe(true);
    expect(confirmsName('billing', 'Billing')).toBe(false);
    expect(confirmsName('Billin', 'Billing')).toBe(false);
    expect(confirmsName('', '')).toBe(false);
    expect(confirmsName('  ', ' ')).toBe(false);
  });
});
