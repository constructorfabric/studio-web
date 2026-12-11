import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { OverviewSideNote, OverviewSideSection } from './OverviewSideSection';

describe('OverviewSideSection', () => {
  it('is a section named by its heading, with a link to the tab it sums up', () => {
    const onOpen = vi.fn();
    render(
      <OverviewSideSection title="Deployments" link={{ label: 'Releases', onOpen }} data-overview-deployments>
        <OverviewSideNote data-empty>Nowhere yet.</OverviewSideNote>
      </OverviewSideSection>
    );
    const section = screen.getByRole('region', { name: 'Deployments' });
    expect(section.hasAttribute('data-overview-deployments')).toBe(true);
    expect(screen.getByRole('heading', { level: 2, name: 'Deployments' })).toBeTruthy();
    expect(section.querySelector('[data-empty]')?.textContent).toBe('Nowhere yet.');
    fireEvent.click(screen.getByRole('button', { name: 'Releases' }));
    expect(onOpen).toHaveBeenCalledTimes(1);
  });

  it('offers no link when there is no tab to open', () => {
    render(<OverviewSideSection title="About">x</OverviewSideSection>);
    expect(screen.queryByRole('button')).toBeNull();
  });
});
