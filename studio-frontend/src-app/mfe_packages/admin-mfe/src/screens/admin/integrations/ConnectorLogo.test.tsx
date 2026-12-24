import { cleanup, render } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { ConnectorLogo } from './ConnectorLogo';

afterEach(cleanup);

describe('ConnectorLogo', () => {
  it("draws the mark a kit's provider brings, as a mask, not as markup", () => {
    const { container } = render(
      <ConnectorLogo provider="gitea" label="Gitea" icon='<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0"/></svg>' />
    );
    const logo = container.querySelector('[data-provider-icon="gitea"]') as HTMLElement;
    expect(logo.style.getPropertyValue('--provider-icon')).toMatch(/^url\("data:image\/svg\+xml,/);
    expect(container.querySelector('path')).toBeNull();
  });

  it("keeps the core's own marks and names no kit's provider", () => {
    expect(render(<ConnectorLogo provider="github" />).container.querySelector('svg path')).not.toBeNull();
    cleanup();
    const { container } = render(<ConnectorLogo provider="anthropic" label="Anthropic" />);
    expect(container.querySelector('svg')).toBeNull();
    expect(container.textContent).toBe('A');
  });
});
