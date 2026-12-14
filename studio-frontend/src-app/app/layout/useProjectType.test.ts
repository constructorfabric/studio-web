import { describe, expect, it } from 'vitest';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';
import { projectTypeFits } from './useProjectType';

const PRODUCT = 'gts.cf.studio.domain.project.v1~cf.studio.kit_vendor_code.vendor_product.v1~';
const COMPANY = 'gts.cf.studio.domain.project.v1~cf.studio.kit_vendor_code.project.v1~';
const tab = (projectTypes?: string[]) =>
  ({ id: 'x', presentation: { label: 'x', route: '/x', level: 'project', kit: 'vendor-code', projectTypes } }) as unknown as StudioScreenExtension;

// A kit may declare several project types (ADR-0073 Amendment 3): a tab of one is not another's.
describe('a tab of one project type', () => {
  it('shows only in a project of that type, and not while the type is unknown', () => {
    expect(projectTypeFits(tab([PRODUCT]), PRODUCT)).toBe(true);
    expect(projectTypeFits(tab([PRODUCT]), COMPANY)).toBe(false);
    expect(projectTypeFits(tab([PRODUCT]), null)).toBe(false);
    expect(projectTypeFits(tab([PRODUCT]), undefined)).toBe(false);
  });

  it('leaves a tab that names no type to every project', () => {
    expect(projectTypeFits(tab(), COMPANY)).toBe(true);
    expect(projectTypeFits(tab([]), undefined)).toBe(true);
  });
});
