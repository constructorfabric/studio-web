import { describe, expect, it } from 'vitest';
import type { AssemblyStrategy } from '@constructor-studio/project-product-shared/assembly/types';
import { offeredStrategies, strategyName } from './assembly';
import { catalogueNames, indexCatalogue, pickNames } from './catalogue';
import { gearSlug, scaffoldTargetLine } from './scaffold';

// The helpers copied from the Project product kit's MFE: what Gear match and
// Organization › Gears matcher rely on them for.

describe('the catalogue lookups', () => {
  const index = indexCatalogue({
    gears: {
      'mini-chat': { id: 'mini-chat', package: { crate_name: 'cf-gears-mini-chat' } },
      'mini-chat-plugin': { id: 'mini-chat-plugin', package: { crate_name: 'cf-gears-mini-chat' }, implements: {} },
      'event-broker': { id: 'event-broker', package: { crate_name: 'cf-gears-event-broker' } },
    },
  });

  it('spells a crate by the gear that is not a plugin, and a plugin by its id', () => {
    expect(index.find('cf-gears-mini-chat')?.id).toBe('mini-chat');
    expect(index.name(index.find('mini-chat')!)).toBe('cf-gears-mini-chat');
    expect(index.name(index.find('mini-chat-plugin')!)).toBe('mini-chat-plugin');
  });

  it('knows every gear by its id, its crate and its pick name', () => {
    expect([...catalogueNames(index)].sort()).toEqual([
      'cf-gears-event-broker',
      'cf-gears-mini-chat',
      'event-broker',
      'mini-chat',
      'mini-chat-plugin',
    ]);
  });

  it('reads a pick under every spelling, and keeps a name it does not know', () => {
    expect(pickNames(['cf-gears-event-broker', 'unknown'], index).sort()).toEqual([
      'cf-gears-event-broker',
      'event-broker',
      'unknown',
    ]);
    expect(pickNames(['a'], null)).toEqual(['a']);
  });
});

describe('the strategies', () => {
  const answer = {
    strategies: ['spec_mapping', 'gears_matcher'],
    gears_matcher: { kit_installed: true, configured: false, offered: false },
  } as unknown as AssemblyStrategy;

  it('offers what an older server lists, with the matcher only where it is offered', () => {
    expect(offeredStrategies(answer).map((k) => [k.id, k.offered, k.service])).toEqual([
      ['spec_mapping', true, null],
      ['gears_matcher', false, 'gears-matcher/v1'],
    ]);
  });

  it('names Studio\'s strategies in the screen\'s words and an organization\'s as its kit does', () => {
    const t = (key: string) => `t:${key}`;
    expect(strategyName('gears_matcher', t)).toBe('t:strategy_gears_matcher');
    expect(strategyName('acme', t, [{ id: 'acme', name: 'Acme matcher' }])).toBe('Acme matcher');
    expect(strategyName('other', t)).toBe('other');
  });
});

describe('a starter gear', () => {
  it('slugs a name, never to nothing', () => {
    expect(gearSlug('Account Management!')).toBe('account-management');
    expect(gearSlug('***')).toBe('capability');
  });

  it('says where it would be written', () => {
    expect(scaffoldTargetLine('project', 'acme/gears')).toBe("Into this project's gear repository acme/gears.");
    expect(scaffoldTargetLine('organization', null)).toMatch(/^Nowhere to write yet/);
  });
});
