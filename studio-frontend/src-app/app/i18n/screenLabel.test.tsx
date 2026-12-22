import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { renderHook } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { listMfePackages } from '../../../scripts/lib/kits-layout.mjs';

const { shell } = vi.hoisted(() => ({
  shell: { language: 'en' as string | null, words: {} as Record<string, string> },
}));

// The shell's dictionary as FrontX answers it: a missing key comes back as `<namespace>:<key>`.
vi.mock('./shellTranslations', () => ({
  useShellText: () =>
    Object.assign((key: string) => shell.words[key] ?? `shell:${key}`, { count: () => '', language: shell.language }),
}));

import { declaredLabel, screenLabelKey, useScreenLabel } from './screenLabel';
import en from './en.json';
import ru from './ru.json';
import ar from './ar.json';

const label = (language: string | null, words: Record<string, string> = {}) => {
  shell.language = language;
  shell.words = words;
  return renderHook(() => useScreenLabel()).result.current;
};

describe('a screen label', () => {
  const kitScreen = { label: 'Releases', labels: { ru: 'Релизы', ar: 'الإصدارات' } };

  it("is a kit screen's own word for the language, from its manifest", () => {
    expect(label('ru')(kitScreen)).toBe('Релизы');
    expect(label('ar')(kitScreen)).toBe('الإصدارات');
    expect(label('en')(kitScreen)).toBe('Releases');
  });

  it("is the shell's word for its own screen, and the label as declared where neither has one", () => {
    const words = { screen_label_projects: 'Проекты' };
    expect(label('ru', words)({ label: 'Projects' })).toBe('Проекты');
    expect(label('ru', words)('Projects')).toBe('Проекты');
    expect(label('ru', words)({ label: 'Pull requests' })).toBe('Pull requests');
    // A language the screen brings no word for falls back the same way.
    expect(label('de', words)(kitScreen)).toBe('Releases');
  });

  it('takes nothing from a malformed manifest, and shows nothing for no screen', () => {
    expect(label('ru')({ label: 'Releases', labels: ['Релизы'] })).toBe('Releases');
    expect(label('ru')({ label: 'Releases', labels: { ru: 7 } })).toBe('Releases');
    expect(label('ru')({ label: 'Releases', labels: { ru: '  ' } })).toBe('Releases');
    expect(label(null)(kitScreen)).toBe('Releases');
    expect(label('ru')(undefined)).toBe('');
    expect(label('ru')({ labels: { ru: 'Релизы' } })).toBe('');
    expect(declaredLabel({ toString: 'x' }, 'toString')).toBe('x');
    expect(declaredLabel({}, 'toString')).toBeNull();
  });
});

/** Every screen an MFE's manifest declares, with the package it is in. */
function declaredScreens(): { pkg: string; kit: string | null; label: string; labels: unknown }[] {
  const frontendRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
  return listMfePackages(frontendRoot).flatMap((pkg) => {
    const file = path.join(pkg.dir, 'mfe.json');
    if (!fs.existsSync(file)) return [];
    const manifest = JSON.parse(fs.readFileSync(file, 'utf8')) as {
      extensions?: { presentation?: { label?: unknown; labels?: unknown; kit?: unknown } }[];
    };
    return (manifest.extensions ?? []).flatMap((extension) => {
      const p = extension.presentation ?? {};
      if (typeof p.label !== 'string') return [];
      const kit = typeof p.kit === 'string' ? p.kit : pkg.kit;
      return [{ pkg: pkg.name, kit, label: p.label, labels: p.labels }];
    });
  });
}

describe("the kits' screen labels", () => {
  const screens = declaredScreens();

  it("are not the shell's words: a kit screen's label is in the shell's dictionary only where a screen of the core's shares it", () => {
    const core = new Set(screens.filter((s) => s.kit === null).map((s) => screenLabelKey(s.label)));
    const named = screens
      .filter((s) => s.kit !== null && screenLabelKey(s.label) in en && !core.has(screenLabelKey(s.label)))
      .map((s) => `${s.pkg}: ${s.label}`);
    expect(named).toEqual([]);
  });

  it('bring their own words for every language the shell speaks', () => {
    const shellLanguages = ['ru', 'ar'];
    // The shell's own labels stay in its dictionaries, in each language.
    const own = Object.keys(en).filter((key) => key.startsWith('screen_label_'));
    expect(own.filter((key) => !(key in ru) || !(key in ar))).toEqual([]);
    // The shell's dictionary names no kit's screen: a kit's label is its own
    // to translate, unless a screen of the core's shares it and the shell's
    // word covers both. A screen of the core's that brings words brings all.
    const core = new Set(screens.filter((s) => s.kit === null).map((s) => screenLabelKey(s.label)));
    const coveredByShell = (s: (typeof screens)[number]) =>
      s.labels === undefined && core.has(screenLabelKey(s.label)) && screenLabelKey(s.label) in en;
    const short = screens
      .filter((s) => (s.kit !== null && !coveredByShell(s)) || s.labels !== undefined)
      .filter((s) => shellLanguages.some((language) => !declaredLabel(s.labels, language)))
      .map((s) => `${s.pkg}: ${s.label}`);
    expect(short).toEqual([]);
    expect(screens.some((s) => s.kit !== null && s.labels !== undefined)).toBe(true);
  });
});
