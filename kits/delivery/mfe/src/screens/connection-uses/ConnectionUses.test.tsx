import { cleanup, render, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { KitContentSlot } from '@constructor-studio/mfe-shared';

const { service, org, calls } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  org: { id: 'o1' as string | null },
  calls: [] as { what: string; arg?: unknown }[],
}));

vi.mock('../../i18n', () => ({
  useConnectionUsesTranslations: () => ({
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
    loading: false,
  }),
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganizationId: () => org.id,
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import { ConnectionUses } from './ConnectionUses';

/** A read: `name(arg).fetch()`. */
const read = (what: string, value: unknown) => (arg?: unknown) => ({
  fetch: () => {
    calls.push({ what, arg });
    return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
  },
});

const connection = (id: string, provider: string, label = id) => ({
  id,
  owner_tenant_id: 'o1',
  provider,
  label,
  account: '',
  base_url: '',
  scope: 'organization',
  secret_ref: '',
  created_at_epoch_secs: 0,
});

function serve(over: Record<string, unknown> = {}) {
  for (const key of Object.keys(service)) delete service[key];
  Object.assign(service, {
    connections: read('connections', {
      items: [connection('k1', 'kubernetes', 'Prod cluster'), connection('r1', 'registry', 'GHCR'), connection('gh', 'github')],
    }),
    environments: read('environments', {
      items: [
        { id: 'e1', name: 'dev', connection_id: 'k1', registry_connection_id: null },
        { id: 'e2', name: 'prod', connection_id: 'k1', registry_connection_id: null },
      ],
      total: 2,
      may_manage: true,
    }),
    ...over,
  });
}

beforeEach(() => {
  calls.length = 0;
  org.id = 'o1';
  serve();
});

afterEach(() => cleanup());

describe('what the delivery kit says of the connections', () => {
  it('says which environments deploy with each cluster and registry, and nothing of the others', async () => {
    render(<ConnectionUses />);
    const cluster = await waitFor(() => {
      const el = document.querySelector('[data-connection-use="k1"]');
      if (!el) throw new Error('none');
      return el as HTMLElement;
    });
    expect(within(cluster).getByText('Prod cluster')).toBeTruthy();
    expect(within(cluster).getByText('used_envs {"names":"dev, prod"}')).toBeTruthy();
    const registry = document.querySelector('[data-connection-use="r1"]') as HTMLElement;
    expect(within(registry).getByText('used_none')).toBeTruthy();
    expect(document.querySelector('[data-connection-use="gh"]')).toBeNull();
    expect(calls.find((c) => c.what === 'connections')?.arg).toEqual({ tenantId: 'o1' });
    expect(calls.find((c) => c.what === 'environments')?.arg).toEqual({ organizationId: 'o1' });
  });

  it('stays out where a read fails, or there is no cluster and no registry', async () => {
    serve({ environments: read('environments', new Error('403')) });
    const { unmount } = render(<ConnectionUses />);
    await waitFor(() => expect(calls.some((c) => c.what === 'environments')).toBe(true));
    await Promise.resolve();
    expect(document.querySelector('[data-connection-uses]')).toBeNull();
    unmount();

    calls.length = 0;
    serve({ connections: read('connections', { items: [connection('gh', 'github')] }) });
    render(<ConnectionUses />);
    await waitFor(() => expect(calls.some((c) => c.what === 'connections')).toBe(true));
    await Promise.resolve();
    expect(document.querySelector('[data-connection-uses]')).toBeNull();
  });

  it('lets a cluster removed on the screen go once the screen says its list changed', async () => {
    // The screen's anchor, as Admin › Integrations draws it below its list.
    const screenWith = (revision: number) => (
      <>
        <KitContentSlot name="admin.connections.content" revision={revision} />
        <ConnectionUses />
      </>
    );
    const view = render(screenWith(0));
    await waitFor(() => expect(document.querySelector('[data-connection-use="k1"]')).toBeTruthy());

    serve({ connections: read('connections', { items: [connection('r1', 'registry', 'GHCR')] }) });
    view.rerender(screenWith(1));
    await waitFor(() => expect(document.querySelector('[data-connection-use="k1"]')).toBeNull());
    expect(document.querySelector('[data-connection-use="r1"]')).toBeTruthy();
  });

  it('draws nothing and reads nothing with no organization in scope', () => {
    org.id = null;
    render(<ConnectionUses />);
    expect(document.querySelector('[data-connection-uses-root]')).toBeTruthy();
    expect(calls).toEqual([]);
  });
});
