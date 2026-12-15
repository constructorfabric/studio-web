/**
 * Whether the organization in scope is a vendor (ADR-0073 Amendment 4), for
 * the tabs only a vendor's projects have (Vendor code's Shared with): unknown
 * hides the tab, a failed read is tried again and then hides it, logged.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';

const { state, queries } = vi.hoisted(() => ({
  state: {
    org: 'o-1' as string | null,
    data: undefined as { vendor: boolean } | undefined,
    isError: false,
    isFetching: false,
    refetch: (() => Promise.resolve()) as () => Promise<unknown>,
  },
  queries: [] as { key: unknown; enabled: unknown }[],
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useAppSelector: (selector: (s: Record<string, unknown>) => unknown) =>
    selector({ 'app/context': { org: state.org ? { id: state.org } : null } }),
  useApiQuery: (descriptor: { key: unknown }, options: { enabled?: boolean }) => {
    queries.push({ key: descriptor.key, enabled: options?.enabled });
    return { data: state.data, error: state.isError ? new Error('down') : null, isError: state.isError, isFetching: state.isFetching, isLoading: false, refetch: state.refetch };
  },
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  organizationVendor: (orgId: string) => ({ key: ['vendor', orgId] }),
}));

import { VENDOR_READ_RETRIES, useOrganizationVendor, vendorFits } from './useOrganizationVendor';

afterEach(() => {
  state.org = 'o-1';
  state.data = undefined;
  state.isError = false;
  state.isFetching = false;
  state.refetch = () => Promise.resolve();
  queries.length = 0;
  vi.restoreAllMocks();
});

describe('useOrganizationVendor', () => {
  it('is unknown with no organization in scope, and asks nothing', () => {
    state.org = null;
    const { result } = renderHook(() => useOrganizationVendor());
    expect(result.current).toBeUndefined();
    expect(queries[queries.length - 1]?.enabled).toBe(false);
  });

  it("answers the organization's flag", () => {
    state.data = { vendor: true };
    const { result } = renderHook(() => useOrganizationVendor());
    expect(result.current).toBe(true);
    expect(queries[queries.length - 1]).toEqual({ key: ['vendor', 'o-1'], enabled: true });
  });

  it('asks nothing while no screen on the level is for vendors only', () => {
    state.data = { vendor: true };
    const { result } = renderHook(() => useOrganizationVendor(false));
    expect(result.current).toBeUndefined();
    expect(queries[queries.length - 1]?.enabled).toBe(false);
  });

  it('tries a failed read again, then answers false and says why', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const refetch = vi.fn(() => Promise.resolve());
    state.refetch = refetch;
    state.isError = true;
    const { result, rerender } = renderHook(() => useOrganizationVendor());
    for (let i = 0; i < VENDOR_READ_RETRIES; i += 1) {
      // Still trying: the tab stays hidden, nothing logged yet.
      expect(result.current).toBeUndefined();
      expect(warn).not.toHaveBeenCalled();
      // The retry's flight, failing again.
      act(() => { state.isFetching = true; rerender(); });
      act(() => { state.isFetching = false; rerender(); });
    }
    expect(refetch).toHaveBeenCalledTimes(VENDOR_READ_RETRIES);
    await waitFor(() => expect(result.current).toBe(false));
    expect(warn).toHaveBeenCalledTimes(1);
  });
});

const tab = (vendorOnly?: boolean, kit = 'vendor-code') =>
  ({ id: 'x', presentation: { label: 'x', route: '/x', level: 'project', kit, vendorOnly } }) as unknown as StudioScreenExtension;
const running = new Set(['vendor-code']);

// ADR-0073 Amendment 4: a vendor's tab (Shared with) is a vendor organization's alone.
describe("a vendor's tab", () => {
  it('shows only where the organization is a vendor, and not while that is unknown', () => {
    expect(vendorFits(tab(true), true, running)).toBe(true);
    expect(vendorFits(tab(true), false, running)).toBe(false);
    expect(vendorFits(tab(true), undefined, running)).toBe(false);
  });

  it('needs its kit running in the deployment, not installed in the project', () => {
    expect(vendorFits(tab(true), true, new Set())).toBe(false);
    expect(vendorFits(tab(true), true, null)).toBe(false);
  });

  it('leaves every other tab to every organization', () => {
    expect(vendorFits(tab(), false)).toBe(true);
    expect(vendorFits(tab(false), undefined)).toBe(true);
  });
});
