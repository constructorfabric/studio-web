import { describe, expect, it } from 'vitest';
import { providerIconUrl } from './providerIcon';

describe('providerIconUrl', () => {
  it("makes a mask's URL of the driver's SVG, quotes and all encoded", () => {
    const url = providerIconUrl('<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0"/></svg>');
    expect(url).toMatch(/^url\("data:image\/svg\+xml,%3Csvg/);
    expect(url?.slice(5, -2)).not.toContain('"');
  });

  it('draws nothing of its own when the driver brought no mark, or not an SVG', () => {
    expect(providerIconUrl(undefined)).toBeNull();
    expect(providerIconUrl(null)).toBeNull();
    expect(providerIconUrl('')).toBeNull();
    expect(providerIconUrl('<img src=x onerror=alert(1)>')).toBeNull();
  });
});
