import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubResizeObserver } from '@constructor-studio/shell-sdk/testing';
import type { CatalogType } from '../../api/types';

// The kit's DataGrid measures its table.
stubResizeObserver();

const { service, org, calls } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  org: { id: 'o1' as string | null },
  calls: [] as { what: string; arg?: unknown; body?: unknown }[],
}));

vi.mock('../../i18n', () => {
  const t = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
  t.count = (key: string, count: number) => `${key}_${count === 1 ? 'one' : 'many'} ${count}`;
  return { useObjectTypesTranslations: () => ({ t, loading: false }) };
});
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganizationId: () => org.id,
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import { ObjectTypes } from './ObjectTypes';

/** A read: `name(arg).fetch()`, or `name.fetch()` for one with no params. */
const read = (what: string, value: unknown) => {
  const answer = () => (value instanceof Error ? Promise.reject(value) : Promise.resolve(value));
  return Object.assign(
    (arg?: unknown) => ({
      fetch: () => {
        calls.push({ what, arg });
        return answer();
      },
    }),
    {
      fetch: () => {
        calls.push({ what });
        return answer();
      },
    }
  );
};

/** A write: a factory taking path params, its `fetch` taking the body. */
const write = (what: string) =>
  (...arg: unknown[]) => ({
    fetch: (body: unknown) => {
      calls.push({ what, arg, body });
      return Promise.resolve({});
    },
  });

const thing: CatalogType = {
  type_id: 'gts.cf.studio.x.thing.v1~',
  leaf_id: 'gts.cf.studio.x.thing.v1~',
  is_abstract: false,
  component: false,
  schema: 'none',
};

function serve(over: Record<string, unknown> = {}) {
  for (const key of Object.keys(service)) delete service[key];
  Object.assign(service, {
    catalogTypes: read('catalogTypes', { types: [thing] }),
    typeCounts: read('typeCounts', { counts: [{ leaf_id: thing.leaf_id, count: 3, capped: false }] }),
    gtsTypeTitles: read('gtsTypeTitles', { entities: [] }),
    setTypeComponent: write('setTypeComponent'),
    ...over,
  });
}

// Base UI's checkbox builds a PointerEvent, which jsdom does not have.
globalThis.PointerEvent ??= MouseEvent as unknown as typeof PointerEvent;

beforeEach(() => {
  calls.length = 0;
  org.id = 'o1';
  serve();
});

afterEach(() => cleanup());

describe('the Objects section the kit draws', () => {
  it('lists the types, with their counts, and the components among them', async () => {
    render(<ObjectTypes />);
    const row = (await screen.findByText('Thing')).closest('tr') as HTMLElement;
    expect(within(row).getByText('3')).toBeTruthy();
    expect(screen.getByText('types_one 1')).toBeTruthy();
    expect(screen.getByText('components_many 0')).toBeTruthy();
    expect(calls.find((c) => c.what === 'catalogTypes')?.arg).toEqual({ orgId: 'o1' });
    expect(calls.find((c) => c.what === 'typeCounts')?.arg).toEqual({ orgId: 'o1' });
  });

  it('marks a type as a component and reads the list back', async () => {
    render(<ObjectTypes />);
    const row = (await screen.findByText('Thing')).closest('tr') as HTMLElement;
    const listed = calls.filter((c) => c.what === 'catalogTypes').length;
    fireEvent.click(within(row).getByRole('checkbox'));
    await waitFor(() => expect(calls.find((c) => c.what === 'setTypeComponent')).toBeTruthy());
    const set = calls.find((c) => c.what === 'setTypeComponent');
    expect(set?.arg).toEqual(['o1', thing.leaf_id]);
    expect(set?.body).toEqual({ component: true });
    await waitFor(() => expect(calls.filter((c) => c.what === 'catalogTypes').length).toBeGreaterThan(listed));
  });

  it('names a type by its title in the types registry', async () => {
    serve({ gtsTypeTitles: read('gtsTypeTitles', { entities: [{ gts_id: thing.leaf_id, content: { title: ' Widget ' } }] }) });
    render(<ObjectTypes />);
    expect(await screen.findByText('Widget')).toBeTruthy();
  });

  it('says why the types could not be read, and reads again on retry', async () => {
    serve({ catalogTypes: read('catalogTypes', new Error('the catalogue is down')) });
    render(<ObjectTypes />);
    expect(await screen.findByText('the catalogue is down')).toBeTruthy();
    serve();
    fireEvent.click(screen.getByText('retry'));
    expect(await screen.findByText('Thing')).toBeTruthy();
  });

  it('draws nothing and reads nothing with no organization in scope', () => {
    org.id = null;
    render(<ObjectTypes />);
    expect(document.querySelector('[data-object-types-root]')).toBeTruthy();
    expect(document.querySelector('[data-objects]')).toBeNull();
    expect(calls).toEqual([]);
  });
});
