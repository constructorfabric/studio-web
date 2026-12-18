import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

vi.mock('../../../../i18n', () => ({
  useProjectText: () => (key: string, params?: Record<string, unknown>) =>
    params ? `${key} ${JSON.stringify(params)}` : key,
}));

import { DangerZone } from './DangerZone';

describe('DangerZone', () => {
  it('deletes the project only once its name is typed back', async () => {
    const remove = vi.fn().mockResolvedValue(undefined);
    const deleted = vi.fn();
    render(<DangerZone name="Sample" remove={remove} onDeleted={deleted} />);

    fireEvent.click(screen.getByRole('button', { name: 'delete_project' }));
    // What stays is said: the repositories and the cluster namespaces.
    expect(screen.getByText('delete_project_repositories')).toBeTruthy();
    expect(screen.getByText('delete_project_namespaces')).toBeTruthy();

    const go = () => document.querySelector('[data-delete-tenant-go]') as HTMLButtonElement;
    const typed = () => document.querySelector('[data-delete-tenant-name]') as HTMLInputElement;
    expect(go().disabled).toBe(true);
    fireEvent.change(typed(), { target: { value: 'Sampl' } });
    expect(go().disabled).toBe(true);
    fireEvent.change(typed(), { target: { value: ' Sample ' } });
    expect(go().disabled).toBe(false);
    fireEvent.click(go());

    await screen.findByText(/delete_project_done/);
    expect(remove).toHaveBeenCalledOnce();
    expect(deleted).toHaveBeenCalledOnce();
  });

  it("shows the gear's refusal and keeps the project", async () => {
    const deleted = vi.fn();
    render(<DangerZone name="Sample" remove={vi.fn().mockRejectedValue(new Error('only an administrator may'))} onDeleted={deleted} />);

    fireEvent.click(screen.getByRole('button', { name: 'delete_project' }));
    fireEvent.change(document.querySelector('[data-delete-tenant-name]')!, { target: { value: 'Sample' } });
    fireEvent.click(document.querySelector('[data-delete-tenant-go]')!);

    expect((await screen.findByRole('alert')).textContent).toContain('only an administrator may');
    expect(deleted).not.toHaveBeenCalled();
    expect(document.querySelector('[data-project-deleted]')).toBeNull();
  });
});
