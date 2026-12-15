import { describe, expect, it } from 'vitest';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';
import { vendorFits } from './useOrganizationVendor';

const tab = (vendorOnly?: boolean) =>
  ({ id: 'x', presentation: { label: 'x', route: '/x', level: 'project', kit: 'vendor-code', vendorOnly } }) as unknown as StudioScreenExtension;

// ADR-0073 Amendment 4: a vendor's tab (Shared with) is a vendor organization's alone.
describe("a vendor's tab", () => {
  it('shows only where the organization is a vendor, and not while that is unknown', () => {
    expect(vendorFits(tab(true), true)).toBe(true);
    expect(vendorFits(tab(true), false)).toBe(false);
    expect(vendorFits(tab(true), undefined)).toBe(false);
  });

  it('leaves every other tab to every organization', () => {
    expect(vendorFits(tab(), false)).toBe(true);
    expect(vendorFits(tab(false), undefined)).toBe(true);
  });
});
