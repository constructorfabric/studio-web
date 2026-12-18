/**
 * The kits of one project, as Settings › Kits lists them: every kit that
 * applies (`kits_installed` `effective`) and every kit that may be installed
 * for this project alone (a catalogue kit whose `levels` include `project`),
 * with where each comes from, the tabs it adds to a project and whether this
 * screen may turn it on or off.
 *
 * Only a project's own installation is turned off here
 * (`kit_project_uninstall`); one the organization or the platform installed
 * is theirs to remove, and one the organization's edition requires is never
 * turned off.
 */

import type { CatalogPage, InstalledKits } from '../api/ProjectSettingsApiService';

export type KitSource = 'base' | 'organization' | 'project';

export interface ProjectKitRow {
  slug: string;
  name: string;
  on: boolean;
  /** Where it applies from; `null` while it does not. */
  from: KitSource | null;
  /** The tabs it adds to a project, by label. */
  tabs: string[];
  /** What the switch does: install it for this project, remove this project's installation, or nothing. */
  toggle: 'install' | 'remove' | null;
  /** Why the switch is held: the edition requires it, or the organization or the platform installed it. */
  locked: 'required' | 'organization' | 'base' | null;
}

const PROJECT_LEVEL = 'project';

export function projectKitRows(installed: InstalledKits, catalog: CatalogPage | null): ProjectKitRow[] {
  const items = catalog?.items ?? [];
  const named = new Map(items.map((kit) => [kit.slug, kit]));
  const tabsOf = new Map<string, string[]>();
  for (const detail of catalog?.details ?? []) {
    const screens = detail.contents.screens
      .filter((screen) => screen.level === PROJECT_LEVEL && screen.kind === 'tab')
      .map((screen) => screen.label);
    const modelTabs = (detail.contents.model?.tabs ?? [])
      .filter((tab) => tab.level === PROJECT_LEVEL)
      .map((tab) => tab.label);
    tabsOf.set(detail.kit.slug, [...new Set([...screens, ...modelTabs])]);
  }
  const inList = (list: { kit_slug: string }[] | undefined, slug: string) => (list ?? []).some((k) => k.kit_slug === slug);
  const required = (slug: string) =>
    [...installed.effective, ...installed.base, ...installed.organization, ...(installed.project ?? [])].some(
      (k) => k.kit_slug === slug && k.required === true
    );

  const rows: ProjectKitRow[] = installed.effective.map((kit) => {
    const slug = kit.kit_slug;
    const from: KitSource = inList(installed.organization, slug)
      ? 'organization'
      : inList(installed.base, slug)
        ? 'base'
        : 'project';
    const locked = required(slug) ? 'required' : from === 'project' ? null : from;
    return {
      slug,
      name: named.get(slug)?.name ?? slug,
      on: true,
      from,
      tabs: tabsOf.get(slug) ?? [],
      toggle: locked === null && inList(installed.project, slug) ? 'remove' : null,
      locked,
    };
  });
  const on = new Set(rows.map((row) => row.slug));
  for (const kit of items) {
    if (on.has(kit.slug) || kit.available_in_deployment === false) continue;
    if (!(kit.levels ?? []).includes(PROJECT_LEVEL)) continue;
    rows.push({ slug: kit.slug, name: kit.name, on: false, from: null, tabs: tabsOf.get(kit.slug) ?? [], toggle: 'install', locked: null });
  }
  return rows.sort((a, b) => Number(b.on) - Number(a.on) || a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }));
}
