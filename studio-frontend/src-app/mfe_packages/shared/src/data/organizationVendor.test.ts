// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import { gatewayKey } from './gateway';
import { invalidateOrganizationVendor, organizationVendorPath } from './organizationVendor';

// ADR-0073 Amendment 4: Admin and the shell read the flag under one key.
describe("an organization's vendor flag", () => {
  it('is read by its gateway path, and invalidated under that key', () => {
    expect(organizationVendorPath('o 1')).toBe('/studio-organizations/v1/vendor?organization_id=o+1');
    const cache = { invalidate: vi.fn() };
    invalidateOrganizationVendor(cache, 'o1');
    expect(cache.invalidate).toHaveBeenCalledWith(gatewayKey('/studio-organizations/v1/vendor?organization_id=o1'));
  });
});
