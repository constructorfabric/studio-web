import { withOwnQueryCache } from '@frontx-test-utils/withOwnQueryCache';
import { createTestApp } from '@frontx-test-utils/createTestApp';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { FrontXProvider, i18nRegistry } from '@gears-frontx/react';
import type { GitSpaceRequestDto, GitSpaceStatusDto } from '@constructor-studio/mfe-shared';
import { CONNECTION_LIST_NAMESPACE } from '../../../i18n';
import en from '../i18n/en.json';
import { GitSpacePanel } from './GitSpacePanel';


vi.mock('@gears-frontx/react', (importOriginal) => withOwnQueryCache(importOriginal));

afterEach(cleanup);

const request = (over: Partial<GitSpaceRequestDto>): GitSpaceRequestDto => ({
  organization_id: 'o1',
  organization_name: 'Acme',
  status: 'pending',
  requested_by: 'u',
  requested_at: '2026-12-15T10:00:00Z',
  progress: { member_added: false },
  updated_at: '2026-12-15T10:00:00Z',
  ...over,
});

const status = (over: Partial<GitSpaceStatusDto> = {}): GitSpaceStatusDto => ({
  organization_id: 'o1',
  available: true,
  connected: false,
  request: null,
  ...over,
});

/** A light app for the provider: the component calls no API service here, so `./init`'s are not needed. */
const app = createTestApp();

async function mount(s: GitSpaceStatusDto | null, extra: { asking?: boolean; askError?: unknown } = {}) {
  i18nRegistry.register(CONNECTION_LIST_NAMESPACE, 'en' as never, en);
  const onAsk = vi.fn();
  const view = render(
    <FrontXProvider app={app}>
      <GitSpacePanel status={s} asking={extra.asking ?? false} askError={extra.askError ?? null} onAsk={onAsk} />
    </FrontXProvider>
  );
  return { onAsk, view };
}

const askButton = () => screen.queryByRole('button', { name: en.git_space_ask });

describe('GitSpacePanel', () => {
  it('offers the request where the platform has an installation Git and the organization none', async () => {
    const { onAsk } = await mount(status());
    expect(screen.getByText(en.git_space_ask_line)).toBeTruthy();
    fireEvent.click(askButton()!);
    expect(onAsk).toHaveBeenCalledOnce();
  });

  it('shows nothing without an installation Git, or with a connection to it already', async () => {
    const { view } = await mount(status({ available: false }));
    expect(view.container.querySelector('[data-git-space]')).toBeNull();
    cleanup();
    const again = await mount(status({ connected: true }));
    expect(again.view.container.querySelector('[data-git-space]')).toBeNull();
  });

  it('shows a pending request without a button, and a ready one with its organization', async () => {
    await mount(status({ request: request({ status: 'pending' }) }));
    expect(screen.getByText(en.git_space_pending)).toBeTruthy();
    expect(askButton()).toBeNull();
    cleanup();
    await mount(
      status({
        connected: true,
        request: request({ status: 'ready', progress: { member_added: true, gitea_org: 'acme' } }),
      })
    );
    expect(screen.getByText(en.git_space_ready)).toBeTruthy();
    expect(screen.getByText('Organization in the installation Git: acme')).toBeTruthy();
  });

  it("says a rejection's reason and lets the owner ask again", async () => {
    const { onAsk } = await mount(status({ request: request({ status: 'rejected', reason: 'not now' }) }));
    expect(screen.getByText('Reason: not now')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: en.git_space_ask_again }));
    expect(onAsk).toHaveBeenCalledOnce();
  });

  it('shows why provisioning stopped', async () => {
    await mount(status({ request: request({ status: 'failed', last_error: 'Gitea 500: boom' }) }));
    expect(screen.getByText(en.git_space_failed)).toBeTruthy();
    expect(screen.getByText('Gitea 500: boom')).toBeTruthy();
  });

  it('disables the button while asking, and says when only the owner may ask', async () => {
    const refused = { response: { data: { context: { reason: 'ORGANIZATION_OWNER_REQUIRED' } } } };
    await mount(status(), { asking: true, askError: refused });
    expect((askButton() as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole('alert').textContent).toBe(en.git_space_owner_only);
  });
});
