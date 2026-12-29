import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { PlatformAdministrator, PlatformIdentity } from '../../api/types';

const { service, calls } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  calls: [] as { what: string; arg?: unknown; body?: unknown }[],
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import { PlatformAdminsSection, candidatesOf } from './PlatformAdminsSection';

const admin = (patch: Partial<PlatformAdministrator>): PlatformAdministrator => ({
  person_id: 'p-me',
  subjects: ['kc-me'],
  display_name: 'Ann Admin',
  source: 'installation',
  revocable: false,
  since_epoch_ms: 1_700_000_000_000,
  ...patch,
});

const identity = (id: string, name: string): PlatformIdentity => ({
  id,
  username: id,
  display_name: name,
  email: `${id}@example.com`,
  status: 'assigned',
});

const read = (what: string, value: unknown) => ({
  fetch: () => {
    calls.push({ what });
    return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
  },
});

function serve(admins: PlatformAdministrator[], over: Record<string, unknown> = {}) {
  for (const key of Object.keys(service)) delete service[key];
  Object.assign(service, {
    platformAdministrators: read('list', { items: admins, total: admins.length }),
    platformIdentities: read('identities', {
      items: [identity('kc-me', 'Ann Admin'), identity('kc-bob', 'Bob Builder')],
    }),
    grantPlatformAdministrator: {
      fetch: (body: unknown) => {
        calls.push({ what: 'grant', body });
        return Promise.resolve(admin({ person_id: 'p-bob', source: 'granted', revocable: true }));
      },
    },
    revokePlatformAdministrator: (arg: string) => ({
      fetch: () => {
        calls.push({ what: 'revoke', arg });
        return Promise.resolve();
      },
    }),
    ...over,
  });
}

beforeEach(() => {
  calls.length = 0;
});

describe('PlatformAdminsSection', () => {
  it('shows where each administrator comes from and offers a revoke only for a granted one', async () => {
    serve([
      admin({}),
      admin({
        person_id: 'p-bob',
        subjects: ['kc-bob'],
        display_name: 'Bob Builder',
        source: 'granted',
        revocable: true,
        granted_by: 'p-me',
        granted_by_name: 'Ann Admin',
        granted_at_epoch_ms: 1_700_000_000_000,
      }),
    ]);
    render(<PlatformAdminsSection />);
    const ann = await waitFor(() => {
      const row = document.querySelector('[data-platform-admin="p-me"]');
      expect(row).not.toBeNull();
      return row as HTMLElement;
    });
    expect(within(ann).getByText('padm_source_installation')).toBeTruthy();
    expect(ann.querySelector('[data-platform-admin-revoke]')).toBeNull();
    const bob = document.querySelector('[data-platform-admin="p-bob"]') as HTMLElement;
    expect(within(bob).getByText('padm_source_granted')).toBeTruthy();
    expect(bob.querySelector('[data-platform-admin-revoke]')).not.toBeNull();
  });

  it('grants by a verified address', async () => {
    serve([admin({})]);
    render(<PlatformAdminsSection />);
    const input = (await screen.findByLabelText('padm_email')) as HTMLInputElement;
    fireEvent.change(input, { target: { value: ' bob@example.com ' } });
    fireEvent.click(document.querySelector('[data-platform-admin-grant-email]') as HTMLElement);
    await waitFor(() => expect(calls).toContainEqual({ what: 'grant', body: { email: 'bob@example.com' } }));
  });

  it('shows the refusal when the caller may not read the list', async () => {
    const refused = Object.assign(new Error('Request failed with status code 403'), {
      response: { status: 403, data: { detail: 'only a platform administrator' } },
    });
    serve([], { platformAdministrators: read('list', refused) });
    render(<PlatformAdminsSection />);
    await waitFor(() => expect(document.querySelector('[data-platform-admins-refused]')).not.toBeNull());
  });

  it('says the directory failed instead of offering nobody, and keeps the address form', async () => {
    serve([admin({})], { platformIdentities: read('identities', new Error('directory down')) });
    render(<PlatformAdminsSection />);
    await waitFor(() => expect(document.querySelector('[data-platform-admin-directory-failed]')).not.toBeNull());
    expect(screen.getByText('padm_pick_unavailable')).toBeTruthy();
    expect(screen.queryByText('padm_pick_none')).toBeNull();
    expect(document.querySelector('[data-platform-admin-email]')).not.toBeNull();
    fireEvent.click(within(document.querySelector('[data-platform-admin-directory-failed]') as HTMLElement).getByText('retry'));
    await waitFor(() => expect(calls.filter((c) => c.what === 'identities')).toHaveLength(2));
  });

  it('warns when the directory lists only part of the users', async () => {
    serve([admin({})], {
      platformIdentities: read('identities', { items: [identity('kc-bob', 'Bob Builder')], truncated: true }),
    });
    render(<PlatformAdminsSection />);
    await waitFor(() => expect(document.querySelector('[data-platform-admin-directory-partial]')).not.toBeNull());
  });

  it('says nothing of a partial directory when the whole one is listed', async () => {
    serve([admin({})]);
    render(<PlatformAdminsSection />);
    await waitFor(() => expect(screen.getByText('padm_pick')).toBeTruthy());
    expect(document.querySelector('[data-platform-admin-directory-partial]')).toBeNull();
  });

  it('says it is reading, not that nobody is left, until the directory answers', async () => {
    serve([admin({})], { platformIdentities: { fetch: () => new Promise(() => {}) } });
    render(<PlatformAdminsSection />);
    await waitFor(() => expect(document.querySelector('[data-platform-admin="p-me"]')).not.toBeNull());
    expect(screen.queryByText('padm_pick_none')).toBeNull();
    expect(screen.getAllByText('reading').length).toBeGreaterThan(0);
  });
});

describe('candidatesOf', () => {
  it('offers only identities that are not administrators yet, by name', () => {
    const out = candidatesOf(
      [identity('kc-zed', 'Zed'), identity('kc-me', 'Ann Admin'), identity('kc-bob', 'Bob')],
      [admin({})]
    );
    expect(out.map((i) => i.id)).toEqual(['kc-bob', 'kc-zed']);
  });
});
