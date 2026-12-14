import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';

const { mockAuth } = vi.hoisted(() => ({
  mockAuth: { login: vi.fn() },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useFrontX: () => ({ auth: mockAuth }),
}));
vi.mock('@/app/i18n/shellTranslations', () => import('@frontx-test-utils/shellText'));

import { LoginScreen } from './LoginScreen';

const fetchMock = vi.fn();

describe('LoginScreen', () => {
  beforeEach(() => {
    vi.stubGlobal('fetch', fetchMock);
    mockAuth.login.mockResolvedValue({ type: 'none' });
  });

  afterEach(() => {
    cleanup();
    fetchMock.mockReset();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
    delete window.__STUDIO_ENV__;
  });

  it('signs in with the e-mail and password through the auth runtime', async () => {
    render(<LoginScreen />);
    fireEvent.change(screen.getByPlaceholderText('name@company.com'), { target: { value: ' ann@example.com ' } });
    fireEvent.change(screen.getByPlaceholderText('Enter your password'), { target: { value: 'secret' } });
    fireEvent.submit(screen.getByPlaceholderText('name@company.com').closest('form')!);
    await waitFor(() =>
      expect(mockAuth.login).toHaveBeenCalledWith({
        type: 'password',
        payload: { username: 'ann@example.com', password: 'secret' },
      })
    );
  });

  it('says a refused password on the page', async () => {
    const { PasswordRejectedError } = await import('./keycloakOidcProvider');
    mockAuth.login.mockRejectedValue(new PasswordRejectedError('Wrong email or password.'));
    render(<LoginScreen />);
    fireEvent.change(screen.getByPlaceholderText('name@company.com'), { target: { value: 'ann' } });
    fireEvent.change(screen.getByPlaceholderText('Enter your password'), { target: { value: 'x' } });
    fireEvent.submit(screen.getByPlaceholderText('name@company.com').closest('form')!);
    expect(await screen.findByText('Wrong email or password.')).toBeTruthy();
  });

  it('goes to GitHub through the IdP hint', async () => {
    render(<LoginScreen />);
    fireEvent.click(screen.getAllByRole('button', { name: /GitHub/ })[0]);
    await waitFor(() =>
      expect(mockAuth.login).toHaveBeenCalledWith({ type: 'oauth', payload: { idpHint: 'github' } })
    );
  });

  it('offers no Constructor button where the deployment does not broker it', () => {
    render(<LoginScreen />);
    expect(screen.queryByRole('button', { name: /Constructor$/ })).toBeNull();
  });

  it('goes to Constructor through the IdP hint where the deployment brokers it', async () => {
    window.__STUDIO_ENV__ = { CONSTRUCTOR_SIGN_IN: 'true' };
    render(<LoginScreen />);
    const buttons = screen.getAllByRole('button', { name: /Constructor$/ });
    // Beside GitHub on the panel; the "Create account" tab is not open.
    expect(buttons).toHaveLength(1);
    expect(buttons[0].getAttribute('title')).toBe('Constructor account (via Keycloak identity federation)');
    fireEvent.click(buttons[0]);
    await waitFor(() =>
      expect(mockAuth.login).toHaveBeenCalledWith({ type: 'oauth', payload: { idpHint: 'constructor' } })
    );
  });

  it('offers no GitLab button where the deployment does not broker it', () => {
    window.__STUDIO_ENV__ = { CONSTRUCTOR_SIGN_IN: 'true' };
    render(<LoginScreen />);
    expect(screen.queryByRole('button', { name: /GitLab$/ })).toBeNull();
  });

  it('goes to GitLab through the IdP hint where the deployment brokers it', async () => {
    window.__STUDIO_ENV__ = { GITLAB_SIGN_IN: 'true' };
    render(<LoginScreen />);
    const buttons = screen.getAllByRole('button', { name: /GitLab$/ });
    // Beside GitHub on the panel; the "Create account" tab is not open.
    expect(buttons).toHaveLength(1);
    expect(buttons[0].getAttribute('title')).toBe('GitLab account (via Keycloak identity federation)');
    // GitLab's flag does not bring Constructor's button with it.
    expect(screen.queryByRole('button', { name: /Constructor$/ })).toBeNull();
    fireEvent.click(buttons[0]);
    await waitFor(() =>
      expect(mockAuth.login).toHaveBeenCalledWith({ type: 'oauth', payload: { idpHint: 'gitlab' } })
    );
  });

  it('lists GitLab on the "Create account" tab too where the deployment brokers it', () => {
    window.__STUDIO_ENV__ = { GITLAB_SIGN_IN: 'true' };
    render(<LoginScreen />);
    fireEvent.click(screen.getByRole('tab', { name: 'Create account' }));
    expect(screen.getAllByRole('button', { name: /GitLab$/ })).toHaveLength(2);
  });

  it('offers GitHub alone by default', () => {
    render(<LoginScreen />);
    const federated = document.querySelector('.auth-federated')!;
    expect([...federated.querySelectorAll('button')].map((b) => b.textContent)).toEqual(['GitHub']);
    fireEvent.click(screen.getByRole('tab', { name: 'Create account' }));
    expect(screen.getByText(/the first time you sign in with GitHub\./)).toBeTruthy();
  });

  it('offers Microsoft under the realm alias the deployment names, and no GitHub', async () => {
    window.__STUDIO_ENV__ = { GITHUB_SIGN_IN: 'false', SIGN_IN_PROVIDERS: 'microsoft=entra' };
    render(<LoginScreen />);
    expect(screen.queryByRole('button', { name: /GitHub/ })).toBeNull();
    const federated = document.querySelector('.auth-federated')!;
    expect([...federated.querySelectorAll('button')].map((b) => b.textContent)).toEqual(['Microsoft']);
    const [button] = screen.getAllByRole('button', { name: 'Microsoft' });
    expect(button.getAttribute('title')).toBe('Microsoft account (via Keycloak identity federation)');
    fireEvent.click(button);
    await waitFor(() =>
      expect(mockAuth.login).toHaveBeenCalledWith({ type: 'oauth', payload: { idpHint: 'entra' } })
    );

    fireEvent.click(screen.getByRole('tab', { name: 'Create account' }));
    expect(screen.getAllByRole('button', { name: 'Microsoft' })).toHaveLength(2);
    expect(screen.queryByRole('button', { name: /GitHub/ })).toBeNull();
    expect(screen.getByText(/the first time you sign in with Microsoft\./)).toBeTruthy();
  });

  it('shows a provider marked soon switched off', () => {
    window.__STUDIO_ENV__ = { SIGN_IN_PROVIDERS: 'microsoft=entra:soon,google' };
    render(<LoginScreen />);
    const microsoft = screen.getByRole('button', { name: /Microsoft/ }) as HTMLButtonElement;
    expect(microsoft.disabled).toBe(true);
    expect(microsoft.textContent).toContain('Coming soon');
    expect((screen.getByRole('button', { name: 'Google' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('ignores a provider the screen does not know', () => {
    window.__STUDIO_ENV__ = { SIGN_IN_PROVIDERS: 'myspace,entra,google' };
    render(<LoginScreen />);
    const federated = document.querySelector('.auth-federated')!;
    expect([...federated.querySelectorAll('button')].map((b) => b.textContent)).toEqual(['GitHub', 'Google']);
  });

  it('names GitLab on the "Create account" tab where it is the first provider offered', () => {
    window.__STUDIO_ENV__ = { GITHUB_SIGN_IN: '0', SIGN_IN_PROVIDERS: 'apple:soon', GITLAB_SIGN_IN: 'true' };
    render(<LoginScreen />);
    fireEvent.click(screen.getByRole('tab', { name: 'Create account' }));
    expect(screen.getByText(/the first time you sign in with GitLab\./)).toBeTruthy();
  });

  it('says nothing of a provider where none is offered', () => {
    window.__STUDIO_ENV__ = { GITHUB_SIGN_IN: 'false' };
    render(<LoginScreen />);
    expect(document.querySelector('.auth-federated')).toBeNull();
    fireEvent.click(screen.getByRole('tab', { name: 'Create account' }));
    expect(screen.getByText(/created the first time you sign in\. An organization/)).toBeTruthy();
  });

  it('offers the providers alone where the realm has password login off', async () => {
    window.__STUDIO_ENV__ = {
      PASSWORD_SIGN_IN: 'false',
      GITHUB_SIGN_IN: 'false',
      SIGN_IN_PROVIDERS: 'microsoft=entra',
    };
    render(<LoginScreen />);
    expect(screen.queryByRole('tablist')).toBeNull();
    expect(screen.queryByRole('tab', { name: 'Create account' })).toBeNull();
    expect(screen.queryByPlaceholderText('name@company.com')).toBeNull();
    expect(screen.queryByPlaceholderText('Enter your password')).toBeNull();
    expect(screen.queryByText('Forgot password?')).toBeNull();
    expect(document.querySelector('.auth-submit')).toBeNull();
    expect(screen.queryByText('Or continue with')).toBeNull();
    expect(document.querySelector('.auth-local')).toBeNull();
    // One column of providers, with the account rule the "Create account" tab told.
    expect(document.querySelector('.auth-panel-federated')).toBeTruthy();
    const federated = document.querySelector('.auth-federated')!;
    // Its own buttons; the dev build's static-token panel sits below them.
    expect([...federated.querySelectorAll(':scope > button')].map((b) => b.textContent)).toEqual(['Microsoft']);
    expect(screen.getByText(/the first time you sign in with Microsoft\./)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Microsoft' }));
    await waitFor(() =>
      expect(mockAuth.login).toHaveBeenCalledWith({ type: 'oauth', payload: { idpHint: 'entra' } })
    );
  });

  it('says a failed provider sign-in on the providers-only screen', async () => {
    mockAuth.login.mockRejectedValue(new Error('The IdP is unreachable.'));
    window.__STUDIO_ENV__ = { PASSWORD_SIGN_IN: '0' };
    render(<LoginScreen sessionExpired />);
    // GitHub is still offered, so it carries the screen.
    expect(screen.queryByPlaceholderText('name@company.com')).toBeNull();
    expect(screen.getByRole('alert').textContent).toMatch(/Session expired/);
    fireEvent.click(screen.getByRole('button', { name: /GitHub/ }));
    expect(await screen.findByText('The IdP is unreachable.')).toBeTruthy();
  });

  it('keeps the form where password login is off but no provider works', () => {
    window.__STUDIO_ENV__ = { PASSWORD_SIGN_IN: 'false', GITHUB_SIGN_IN: 'false', SIGN_IN_PROVIDERS: 'apple:soon' };
    render(<LoginScreen />);
    expect(screen.getByPlaceholderText('name@company.com')).toBeTruthy();
    expect(screen.getByRole('tab', { name: 'Create account' })).toBeTruthy();
    expect(document.querySelector('.auth-panel-federated')).toBeNull();
  });

  it('keeps the form where the deployment says password login is on', () => {
    window.__STUDIO_ENV__ = { PASSWORD_SIGN_IN: 'true' };
    render(<LoginScreen />);
    expect(screen.getByPlaceholderText('name@company.com')).toBeTruthy();
    expect(screen.getByText('Forgot password?')).toBeTruthy();
  });

  it('shows the session-expired notice', () => {
    render(<LoginScreen sessionExpired />);
    expect(screen.getByText(/Session expired/)).toBeTruthy();
  });

  it('hides the static-token panel outside dev builds', () => {
    vi.stubEnv('DEV', false);
    render(<LoginScreen />);
    expect(screen.queryByText(/Developer sign-in/)).toBeNull();
  });

  it('validates the static token against /me before establishing a session', async () => {
    fetchMock.mockResolvedValue({ ok: false, status: 401 });
    render(<LoginScreen />);

    fireEvent.submit(screen.getByText(/Developer sign-in/).closest('details')!.querySelector('form')!);

    expect(await screen.findByText('Invalid token')).toBeTruthy();
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe('/cf/account-management/v1/me');
    expect((init.headers as Record<string, string>).Authorization).toContain('Bearer');
    // A rejected probe must never reach login().
    expect(mockAuth.login).not.toHaveBeenCalled();
  });

  it('establishes the static session after a successful /me probe', async () => {
    fetchMock.mockResolvedValue({ ok: true, status: 200 });
    render(<LoginScreen />);

    fireEvent.submit(screen.getByText(/Developer sign-in/).closest('details')!.querySelector('form')!);

    await waitFor(() =>
      expect(mockAuth.login).toHaveBeenCalledWith({
        type: 'static-token',
        payload: { token: 'studio-admin-token' },
      })
    );
  });
});
