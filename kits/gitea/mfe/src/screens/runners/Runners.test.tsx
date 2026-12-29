import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { KitContentSlot } from '@constructor-studio/mfe-shared';

const { service, calls } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  calls: [] as { what: string; arg?: unknown }[],
}));

vi.mock('../../i18n', () => ({
  useRunnersTranslations: () => ({
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
    loading: false,
  }),
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import { Runners } from './Runners';

const DIGEST = 'b'.repeat(64);
const CA = '-----BEGIN CERTIFICATE-----\nMIIBszCCAVmgAwIBAgIUexample\n-----END CERTIFICATE-----';
const TOKEN = 'eyJhbGciOiJSUzI1NiJ9.synthetic';

const settings = (over: Record<string, unknown> = {}) => ({
  source: 'stored',
  cluster_url: 'https://cluster.example.com:6443',
  cluster_ca: CA,
  runner_image: `registry.example.com/runner@sha256:${DIGEST}`,
  job_image: `registry.example.com/job@sha256:${DIGEST}`,
  token_set: true,
  environment: false,
  updated_at: '2026-12-22T10:00:00Z',
  updated_by: 'u1',
  ...over,
});

const NOTHING = settings({
  source: 'none',
  cluster_url: null,
  cluster_ca: null,
  runner_image: null,
  job_image: null,
  token_set: false,
  updated_at: null,
  updated_by: null,
});

const space = (id: string, name: string, status = 'ready') => ({
  organization_id: id,
  organization_name: name,
  status,
  requested_by: 'u1',
  requested_at: '2026-12-15T10:00:00Z',
  progress: { member_added: true, gitea_org: name.toLowerCase() },
  updated_at: '2026-12-15T10:00:00Z',
});

const refusal = (status: number, detail: string) =>
  Object.assign(new Error(String(status)), { response: { status, data: { detail } } });

/** A read: `name.fetch()`, answered from `values` in turn (the last one again once they run out). */
const read = (what: string, ...values: unknown[]) => {
  let n = 0;
  return {
    fetch: (arg?: unknown) => {
      calls.push({ what, arg });
      const value = values[Math.min(n++, values.length - 1)];
      return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
    },
  };
};

const mutation = (what: string, answer: unknown = {}) => ({
  fetch: (body: unknown) => {
    calls.push({ what, arg: body });
    return answer instanceof Error ? Promise.reject(answer) : Promise.resolve(answer);
  },
});

/** An organization's runner, by organization. */
const runners = (by: Record<string, unknown>) => ({ organizationId }: { organizationId: string }) => ({
  fetch: () => {
    calls.push({ what: 'runner', arg: organizationId });
    const value = by[organizationId];
    return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
  },
});

function serve(over: Record<string, unknown> = {}) {
  for (const key of Object.keys(service)) delete service[key];
  Object.assign(service, {
    runnerSettings: read('runnerSettings', settings()),
    updateRunnerSettings: mutation('updateRunnerSettings', settings()),
    clearRunnerSettings: mutation('clearRunnerSettings', undefined),
    readyGitSpaces: read('readyGitSpaces', {
      items: [space('o2', 'Globex'), space('o1', 'Acme'), space('o3', 'Initech'), space('o4', 'Hooli', 'pending')],
      total: 4,
    }),
    runner: runners({
      o1: { namespace: 'studio-ci-o1', ready: true, registered: 1 },
      o2: { namespace: 'studio-ci-o2', ready: false, registered: 0 },
      o3: refusal(500, 'the runner cluster did not answer'),
    }),
    ...over,
  });
}

/** The element once it is there: `waitFor` retries only a callback that throws. */
async function shown(selector: string): Promise<HTMLElement> {
  return waitFor(() => {
    const found = document.querySelector(selector);
    if (!found) throw new Error(`no ${selector}`);
    return found as HTMLElement;
  });
}

const field = (name: string) => document.querySelector(`[data-runner-field="${name}"]`) as HTMLInputElement;
const count = (what: string) => calls.filter((c) => c.what === what).length;

beforeEach(() => {
  calls.length = 0;
  serve();
});

afterEach(() => cleanup());

describe('the runner settings', () => {
  it('show what is stored and where provisioning reads it, the token only as set', async () => {
    render(<Runners />);
    await shown('[data-runner-settings]');
    expect(field('cluster_url').value).toBe('https://cluster.example.com:6443');
    expect(field('cluster_ca').value).toBe(CA);
    expect(field('runner_image').value).toBe(`registry.example.com/runner@sha256:${DIGEST}`);
    expect(field('job_image').value).toBe(`registry.example.com/job@sha256:${DIGEST}`);
    expect(field('cluster_token').value).toBe('');
    expect(field('cluster_token').type).toBe('password');
    expect(document.querySelector('[data-runner-token]')?.getAttribute('data-runner-token')).toBe('set');
    expect(document.querySelector('[data-runner-source]')?.getAttribute('data-runner-source')).toBe('stored');
    expect(screen.getByText('source_stored')).toBeTruthy();
    // Who it is for, who gives the cluster's side, and what wins.
    expect(screen.getByText('about')).toBeTruthy();
    expect(screen.getByText('about_cluster')).toBeTruthy();
    expect(screen.getByText('about_precedence')).toBeTruthy();
    // Nothing changed yet: nothing to save; something stored: it can be cleared.
    expect((document.querySelector('[data-runner-save]') as HTMLButtonElement).disabled).toBe(true);
    expect(document.querySelector('[data-runner-clear]')).toBeTruthy();
  });

  it('says the environment applies, and the token is not set, where nothing is stored', async () => {
    serve({ runnerSettings: read('runnerSettings', { ...NOTHING, source: 'environment', environment: true }) });
    render(<Runners />);
    await shown('[data-runner-source="environment"]');
    expect(screen.getByText('source_environment')).toBeTruthy();
    expect(document.querySelector('[data-runner-token]')?.getAttribute('data-runner-token')).toBe('not-set');
    expect(field('cluster_token').placeholder).toBe('token_new');
    expect(document.querySelector('[data-runner-clear]')).toBeNull();
  });

  it('says the stored settings win where the environment is set too', async () => {
    serve({ runnerSettings: read('runnerSettings', settings({ environment: true })) });
    render(<Runners />);
    await shown('[data-runner-environment-too]');
  });

  it('saves the settings without the token unless one is typed, and reads them again', async () => {
    render(<Runners />);
    await shown('[data-runner-settings]');
    const image = `registry.example.com/job@sha256:${'c'.repeat(64)}`;
    fireEvent.change(field('job_image'), { target: { value: ` ${image} ` } });
    fireEvent.click(await shown('[data-runner-save]:not([disabled])'));
    await waitFor(() =>
      expect(calls.find((c) => c.what === 'updateRunnerSettings')?.arg).toEqual({
        cluster_url: 'https://cluster.example.com:6443',
        cluster_ca: CA,
        runner_image: `registry.example.com/runner@sha256:${DIGEST}`,
        job_image: image,
      })
    );
    await waitFor(() => expect(count('runnerSettings')).toBe(2));
    expect(calls.filter((c) => c.what === 'runnerSettings').every((c) => (c.arg as { staleTime: number }).staleTime === 0)).toBe(true);
  });

  it('replaces the token, and forgets what was typed once saved', async () => {
    render(<Runners />);
    await shown('[data-runner-settings]');
    fireEvent.change(field('cluster_token'), { target: { value: TOKEN } });
    fireEvent.click(await shown('[data-runner-save]:not([disabled])'));
    await waitFor(() =>
      expect((calls.find((c) => c.what === 'updateRunnerSettings')?.arg as { cluster_token?: string }).cluster_token).toBe(TOKEN)
    );
    await waitFor(() => expect(field('cluster_token').value).toBe(''));
    // The token is shown nowhere.
    expect(document.body.textContent).not.toContain(TOKEN);
  });

  it('asks for a token before saving where none is kept, and sends nothing', async () => {
    serve({ runnerSettings: read('runnerSettings', NOTHING) });
    render(<Runners />);
    await shown('[data-runner-source="none"]');
    expect(screen.getByText('source_none')).toBeTruthy();
    fireEvent.change(field('cluster_url'), { target: { value: 'https://cluster.example.com:6443' } });
    fireEvent.change(field('cluster_ca'), { target: { value: CA } });
    fireEvent.change(field('runner_image'), { target: { value: `registry.example.com/runner@sha256:${DIGEST}` } });
    fireEvent.change(field('job_image'), { target: { value: 'registry.example.com/job:latest' } });
    fireEvent.click(await shown('[data-runner-save]:not([disabled])'));
    const problems = await shown('[data-runner-problems]');
    expect([...problems.querySelectorAll('[data-runner-problem]')].map((li) => li.getAttribute('data-runner-problem'))).toEqual([
      'problem_token',
      'problem_job_image',
    ]);
    expect(count('updateRunnerSettings')).toBe(0);
  });

  it("shows the gear's refusal of a save", async () => {
    serve({ updateRunnerSettings: mutation('updateRunnerSettings', refusal(400, 'the CA is no PEM certificate')) });
    render(<Runners />);
    await shown('[data-runner-settings]');
    fireEvent.change(field('cluster_url'), { target: { value: 'https://other.example.com' } });
    fireEvent.click(await shown('[data-runner-save]:not([disabled])'));
    expect((await shown('[data-runner-error]')).textContent).toBe('the CA is no PEM certificate');
    expect(count('runnerSettings')).toBe(1);
  });

  it('clears the stored settings only once confirmed, and reads them again', async () => {
    serve({ runnerSettings: read('runnerSettings', settings(), { ...NOTHING, source: 'environment', environment: true }) });
    render(<Runners />);
    fireEvent.click(await shown('[data-runner-clear]'));
    const confirm = await shown('[data-runner-clear-confirm]');
    expect(within(confirm).getByText('clear_confirm')).toBeTruthy();
    expect(count('clearRunnerSettings')).toBe(0);
    fireEvent.click(within(confirm).getByText('cancel'));
    await waitFor(() => expect(document.querySelector('[data-runner-clear-confirm]')).toBeNull());

    fireEvent.click(await shown('[data-runner-clear]'));
    fireEvent.click(await shown('[data-runner-clear-yes]'));
    await waitFor(() => expect(count('clearRunnerSettings')).toBe(1));
    await shown('[data-runner-source="environment"]');
    expect(field('cluster_url').value).toBe('');
    expect(document.querySelector('[data-runner-clear]')).toBeNull();
  });

  it('shows the refusal of the read to anybody else, and nothing else', async () => {
    serve({ runnerSettings: read('runnerSettings', refusal(403, 'Only a platform administrator may')) });
    render(<Runners />);
    const refused = await shown('[data-runners-refused="refused"]');
    expect(within(refused).getByText('Only a platform administrator may')).toBeTruthy();
    expect(within(refused).queryByText('retry')).toBeNull();
    expect(document.querySelector('[data-runner-settings]')).toBeNull();
    expect(document.querySelector('[data-runner-states]')).toBeNull();
    expect(count('readyGitSpaces')).toBe(0);
    expect(count('runner')).toBe(0);
  });

  it('offers to read again after a read that failed otherwise', async () => {
    serve({ runnerSettings: read('runnerSettings', refusal(500, 'boom'), settings()) });
    render(<Runners />);
    const failed = await shown('[data-runners-refused="failed"]');
    fireEvent.click(within(failed).getByText('retry'));
    await shown('[data-runner-settings]');
  });
});

describe("each organization's runner", () => {
  it('is read for each ready Git space, a failure kept to its row', async () => {
    render(<Runners />);
    await shown('[data-runner-row="o1"] [data-runner-state]');
    const rows = [...document.querySelectorAll('[data-runner-row]')].map((r) => r.getAttribute('data-runner-row'));
    expect(rows).toEqual(['o1', 'o2', 'o3']);
    expect(document.querySelector('[data-runner-row="o1"] [data-runner-state]')?.getAttribute('data-runner-state')).toBe('ready');
    await shown('[data-runner-row="o2"] [data-runner-state="absent"]');
    const failed = await shown('[data-runner-row="o3"] [data-runner-row-error]');
    expect(failed.textContent).toBe('the runner cluster did not answer');
    expect(screen.getByText('state_namespace {"namespace":"studio-ci-o1"}')).toBeTruthy();
    expect(calls.filter((c) => c.what === 'runner').map((c) => c.arg).sort()).toEqual(['o1', 'o2', 'o3']);
  });

  it('says so where no Git space is ready', async () => {
    serve({ readyGitSpaces: read('readyGitSpaces', { items: [], total: 0 }) });
    render(<Runners />);
    await shown('[data-runner-states-none]');
  });

  it('keeps the settings where the list of Git spaces cannot be read', async () => {
    serve({ readyGitSpaces: read('readyGitSpaces', refusal(503, 'Git spaces are not available')) });
    render(<Runners />);
    expect((await shown('[data-runner-states-error]')).textContent).toBe('Git spaces are not available');
    expect(document.querySelector('[data-runner-settings]')).toBeTruthy();
  });

  it('is read again once the screen says its list changed', async () => {
    const screenWith = (revision: number) => (
      <>
        <KitContentSlot name="admin.git-spaces.content" revision={revision} />
        <Runners />
      </>
    );
    const view = render(screenWith(0));
    await shown('[data-runner-row="o1"] [data-runner-state]');
    const before = count('readyGitSpaces');
    view.rerender(screenWith(1));
    await waitFor(() => expect(count('readyGitSpaces')).toBeGreaterThan(before));
  });
});

describe('runner actions', () => {
  const row = async (id: string) => {
    await shown(`[data-runner-row="${id}"] [data-runner-state]`);
    return within(await shown(`[data-runner-row="${id}"]`));
  };

  it('provisions one space, shows progress and renders the returned registration', async () => {
    let finish!: (value: unknown) => void;
    const pending = new Promise((resolve) => { finish = resolve; });
    const provisionRunner = vi.fn(() => mutation('provision', pending));
    serve({ provisionRunner });
    render(<Runners />);
    const target = await row('o2');
    fireEvent.click(target.getByText('provision'));
    expect(provisionRunner).toHaveBeenCalledWith('o2');
    expect(target.getByRole('status').textContent).toBe('provisioning');
    expect((await row('o1')).getByText('reprovision')).toBeTruthy();
    finish({ namespace: 'new', ready: false, registered: 1 });
    await target.findByText('state_starting');
    expect(target.getByText('reprovision')).toBeTruthy();
    expect(count('provision')).toBe(1);
  });

  it('removes only after confirmation and refreshes the affected row', async () => {
    const removeRunner = vi.fn(() => mutation('remove', { namespace: 'old', ready: false, registered: 0 }));
    serve({ removeRunner });
    render(<Runners />);
    const target = await row('o1');
    fireEvent.click(target.getByText('remove'));
    expect(target.getByRole('alertdialog').textContent).toContain('Acme');
    fireEvent.click(target.getByText('cancel'));
    expect(removeRunner).not.toHaveBeenCalled();
    fireEvent.click(target.getByText('remove'));
    fireEvent.click(target.getByText('remove_yes'));
    await target.findByText('state_absent');
    expect(removeRunner).toHaveBeenCalledWith('o1');
    expect(target.queryByText('remove')).toBeNull();
    expect(target.getByText('provision')).toBeTruthy();
  });

  it('keeps a re-provision refusal in its row and preserves the previous status', async () => {
    serve({ provisionRunner: () => mutation('provision', refusal(400, 'CI provider is not Gitea Actions')) });
    render(<Runners />);
    const target = await row('o1');
    fireEvent.click(target.getByText('reprovision'));
    expect((await target.findByRole('alert')).textContent).toBe('CI provider is not Gitea Actions');
    expect(target.getByText('state_ready')).toBeTruthy();
    expect((await row('o2')).queryByRole('alert')).toBeNull();
  });

  it('disables provisioning without settings and allows environment settings', async () => {
    serve({ runnerSettings: read('runnerSettings', NOTHING) });
    const first = render(<Runners />);
    // Unconfigured: the row is drawn without a state, and no runner is asked.
    const unconfigured = within(await shown('[data-runner-row="o2"]'));
    expect(unconfigured.getByText('provision').closest('button')?.disabled).toBe(true);
    expect(screen.getByText('settings_needed')).toBeTruthy();
    expect(document.querySelector('[data-runner-row="o2"] [data-runner-state]')).toBeNull();
    expect(document.querySelector('[data-runner-row-error]')).toBeNull();
    expect(count('runner')).toBe(0);
    first.unmount();
    serve({ runnerSettings: read('runnerSettings', { ...NOTHING, source: 'environment', environment: true }) });
    render(<Runners />);
    expect((await row('o2')).getByText('provision').closest('button')?.disabled).toBe(false);
  });
});
