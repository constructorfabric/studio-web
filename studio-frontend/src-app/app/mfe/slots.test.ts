/**
 * The slot contract (issue #1006, `slots.ts`, `slotMounts.ts`): which
 * contributions show where and in what order, and that one contribution
 * failing touches no other.
 */

import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { FRONTX_ACTION_MOUNT_EXT, FRONTX_ACTION_UNMOUNT_EXT, type Action, type MfeRegistry } from '@gears-frontx/react';

const { execute, mountFailed } = vi.hoisted(() => ({ execute: vi.fn(), mountFailed: vi.fn() }));
vi.mock('./shellOutcomes', () => ({ executeAndSettle: (_registry: unknown, action: Action) => execute(action) }));
vi.mock('./runtimeKits', () => ({ runtimeKitsOf: () => ({ mountFailed }) }));

import { occupancyOf } from './domainOccupancy';
import { createSlotMounts } from './slotMounts';
import { SHELL_SLOTS, slotContributions, type SlotContribution } from './slots';
import { listMfePackages } from '../../../scripts/lib/kits-layout.mjs';

const DOMAIN = SHELL_SLOTS.screenPanels.domainId;

const contribution = (name: string, presentation: Partial<SlotContribution['presentation']> = {}): SlotContribution => ({
  id: `gts.frontx.mfes.ext.extension.v1~constructor_studio.shell.slots.contribution.v1~example.kit.slots.${name}.v1`,
  domain: DOMAIN,
  entry: 'entry',
  presentation: { label: name, ...presentation },
});

describe('slotContributions', () => {
  const place = { level: 'project' as const, screenRoute: '/projects/overview', installed: new Set(['alpha']) };

  it('orders by order, then id, undeclared last', () => {
    const shown = slotContributions(
      [contribution('c'), contribution('b', { order: 20 }), contribution('a', { order: 20 }), contribution('z', { order: 5 })],
      { ...place, installed: null }
    );
    expect(shown.map((ext) => ext.presentation?.label)).toEqual(['z', 'a', 'b', 'c']);
  });

  it('shows a kit’s contribution only where the kit is installed, and everything while that is unknown', () => {
    const items = [contribution('mine', { kit: 'alpha' }), contribution('theirs', { kit: 'beta' }), contribution('shell')];
    expect(slotContributions(items, place).map((ext) => ext.presentation?.label)).toEqual(['mine', 'shell']);
    expect(slotContributions(items, { ...place, installed: null })).toHaveLength(3);
  });

  it('shows a contribution that reaches every organization wherever the deployment runs its kit, installed here or not', () => {
    const items = [
      contribution('answer', { kit: 'beta', everyOrganization: true }),
      contribution('theirs', { kit: 'beta' }),
      contribution('mine', { kit: 'alpha' }),
    ];
    const labels = (at: Parameters<typeof slotContributions>[1]) => slotContributions(items, at).map((ext) => ext.presentation?.label);
    expect(labels({ ...place, running: new Set(['alpha', 'beta']) })).toEqual(['answer', 'mine']);
    // Not where the deployment does not run it, nor while that is unknown.
    expect(labels({ ...place, running: new Set(['alpha']) })).toEqual(['mine']);
    expect(labels({ ...place, running: null })).toEqual(['mine']);
    expect(labels(place)).toEqual(['mine']);
    // Where the kit is installed it shows as any contribution does.
    expect(labels({ ...place, installed: new Set(['beta']) })).toEqual(['answer', 'theirs']);
  });

  it('keeps a contribution to its level and its screen when it names them', () => {
    const items = [
      contribution('overview', { screen: '/projects/overview' }),
      contribution('artifacts', { screen: '/projects/artifacts' }),
      contribution('workspace', { level: 'workspace' }),
      contribution('anywhere'),
    ];
    expect(slotContributions(items, place).map((ext) => ext.presentation?.label)).toEqual(['anywhere', 'overview']);
  });
});

describe('createSlotMounts', () => {
  let registry: { getExtension: (id: string) => SlotContribution | undefined };
  let extensions: Map<string, SlotContribution>;
  let mounts: ReturnType<typeof createSlotMounts>;
  const occupancy = () => occupancyOf(registry as unknown as MfeRegistry);
  const mounted = () => [...occupancy().mounted(DOMAIN)];

  /** The runtime: a mount of `broken` fails, the rest land in the domain. */
  beforeEach(() => {
    extensions = new Map();
    registry = { getExtension: (id) => extensions.get(id) };
    mounts = createSlotMounts(registry as unknown as MfeRegistry, DOMAIN);
    execute.mockReset();
    mountFailed.mockReset();
    execute.mockImplementation(async (action: Action) => {
      const subject = (action.payload as { subject: string }).subject;
      if (action.type === FRONTX_ACTION_MOUNT_EXT) {
        if (subject.includes('broken')) throw new Error('chunk 404');
        occupancy().mountFinished(DOMAIN, subject);
      } else if (action.type === FRONTX_ACTION_UNMOUNT_EXT) {
        occupancy().destroyed(DOMAIN, subject);
      }
    });
  });

  const known = (...items: SlotContribution[]) => {
    for (const item of items) extensions.set(item.id, item);
    return items;
  };

  it('mounts each contribution on its own chain, and a failing one touches no other', async () => {
    const [a, broken, b] = known(contribution('a'), contribution('broken'), contribution('b'));
    mounts.reconcile([a, broken, b]);
    await vi.waitFor(() => expect(mounts.failures()).toHaveLength(1));
    expect(mounted().sort()).toEqual([a.id, b.id].sort());
    expect(mounts.failures()[0]).toEqual({ id: broken.id, label: 'broken', reason: 'chunk 404' });
    // A kit's contribution says so on the kit's tile too.
    expect(mountFailed).toHaveBeenCalledWith(broken.id, 'chunk 404');
  });

  it("keeps a failed contribution's words in other languages, for the slot to name it by", async () => {
    const [broken] = known(contribution('broken', { labels: { ru: 'Сломанный', ar: 'معطل' } }));
    mounts.reconcile([broken]);
    await vi.waitFor(() => expect(mounts.failures()).toHaveLength(1));
    expect(mounts.failures()[0]).toEqual({
      id: broken.id,
      label: 'broken',
      labels: { ru: 'Сломанный', ar: 'معطل' },
      reason: 'chunk 404',
    });
  });

  it('does not try a failed contribution again while its registration is the same', async () => {
    const [broken] = known(contribution('broken'));
    mounts.reconcile([broken]);
    await vi.waitFor(() => expect(mounts.failures()).toHaveLength(1));
    mounts.reconcile([broken]);
    await Promise.resolve();
    expect(execute).toHaveBeenCalledTimes(1);
  });

  it('tries again once the contribution is registered anew (an upgrade)', async () => {
    const [broken] = known(contribution('broken'));
    mounts.reconcile([broken]);
    await vi.waitFor(() => expect(mounts.failures()).toHaveLength(1));
    const upgraded = { ...broken };
    extensions.set(upgraded.id, upgraded);
    mounts.reconcile([upgraded]);
    expect(mounts.failures()).toEqual([]);
    await vi.waitFor(() => expect(execute).toHaveBeenCalledTimes(2));
  });

  it('unmounts what is no longer wanted, and leaves the rest mounted', async () => {
    const [a, b] = known(contribution('a'), contribution('b'));
    mounts.reconcile([a, b]);
    await vi.waitFor(() => expect(mounted()).toHaveLength(2));
    mounts.reconcile([b]);
    await vi.waitFor(() => expect(mounted()).toEqual([b.id]));
    expect(execute).toHaveBeenCalledTimes(3);
  });

  it('asks nothing of a contribution its kit took away: the runtime released it', async () => {
    const [a] = known(contribution('a'));
    mounts.reconcile([a]);
    await vi.waitFor(() => expect(mounted()).toEqual([a.id]));
    extensions.delete(a.id);
    mounts.reconcile([]);
    expect(execute).toHaveBeenCalledTimes(1);
  });

  it('mounts again a contribution the runtime released when it was upgraded', async () => {
    const [a] = known(contribution('a'));
    mounts.reconcile([a]);
    await vi.waitFor(() => expect(mounted()).toEqual([a.id]));
    await new Promise((resolve) => setTimeout(resolve, 0));
    // Unregistration released it; the new revision is registered under the same id.
    occupancy().destroyed(DOMAIN, a.id);
    mounts.reconcile([a]);
    await vi.waitFor(() => expect(mounted()).toEqual([a.id]));
    expect(execute).toHaveBeenCalledTimes(2);
  });

  it('takes out a contribution that finished mounting after it stopped being wanted', async () => {
    const [a] = known(contribution('a'));
    let land!: () => void;
    execute.mockImplementationOnce(
      (action: Action) =>
        new Promise<void>((resolve) => {
          land = () => {
            occupancy().mountFinished(DOMAIN, (action.payload as { subject: string }).subject);
            resolve();
          };
        })
    );
    mounts.reconcile([a]);
    mounts.reconcile([]);
    land();
    await vi.waitFor(() => expect(mounted()).toEqual([]));
  });
});

interface PackageManifest {
  /** The kit whose folder the package is in; null for the shell's own. */
  kit: string | null;
  entries?: Array<{ id: string }>;
  extensions?: Array<{
    id: string;
    domain: string;
    entry: string;
    presentation: { label: string; kit?: string; everyOrganization?: boolean };
  }>;
}

// Every MFE package's manifest, wherever listMfePackages finds it: the
// shell's own and a kit's.
const manifests: PackageManifest[] = listMfePackages(path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..'))
  .map(({ dir, kit }) => ({ file: path.join(dir, 'mfe.json'), kit }))
  .filter(({ file }) => existsSync(file))
  .map(({ file, kit }) => ({ ...(JSON.parse(readFileSync(file, 'utf8')) as Omit<PackageManifest, 'kit'>), kit }));

/**
 * Project › Overview's columns are slots of their own (a slot domain mounts
 * into one container): where a kit's block goes is the domain its manifest
 * names, so the screen names no kit.
 */
describe("the Overview's placements", () => {
  const overview = [SHELL_SLOTS.projectOverviewLead, SHELL_SLOTS.projectOverviewContent, SHELL_SLOTS.projectOverviewSide];
  const placed = (label: string) =>
    manifests
      .flatMap((m) => m.extensions ?? [])
      .filter((e) => e.presentation.label === label && overview.some((slot) => slot.domainId === e.domain))
      .map((e) => overview.find((slot) => slot.domainId === e.domain)?.name);

  it('are three slots, each its own domain', () => {
    expect(overview.map((slot) => slot.name)).toEqual(['project.overview.lead', 'project.overview.content', 'project.overview.side']);
    expect(new Set(overview.map((slot) => slot.domainId)).size).toBe(3);
  });

  it("put the kits' blocks where their manifests say: the path first, cards in the main column, compact sections aside", () => {
    expect(placed('Project path')).toEqual(['project.overview.lead']);
    expect(placed('Recent activity')).toEqual(['project.overview.content']);
    expect(placed('Languages')).toEqual(['project.overview.side']);
    expect(placed('Deployments')).toEqual(['project.overview.side']);
    expect(placed('Team')).toEqual(['project.overview.side']);
  });
});

/**
 * The admin screens and Project › Settings draw no kit's section themselves:
 * each section is the contribution a kit's manifest makes to the screen's
 * anchor. The domain id in that manifest is the only link, so a typo in it,
 * or a contribution dropped from it, would take the section away with the
 * screens' tests still green.
 */
describe("the screens' anchors", () => {
  /** Each anchor's contributions: the kit whose package makes it, the kit it shows for, and whether its entry is the package's. */
  const contributed = (domainId: string) =>
    manifests.flatMap((m) =>
      (m.extensions ?? [])
        .filter((e) => e.domain === domainId)
        .map((e) => ({
          package: m.kit,
          kit: e.presentation.kit,
          entry: (m.entries ?? []).some((entry) => entry.id === e.entry),
        }))
    );

  it.each([
    { slot: SHELL_SLOTS.adminProfileConnections, kit: 'assistant' },
    { slot: SHELL_SLOTS.adminObjectsContent, kit: 'components' },
    { slot: SHELL_SLOTS.adminConnectionsContent, kit: 'delivery' },
    { slot: SHELL_SLOTS.adminGitSpacesContent, kit: 'gitea' },
    { slot: SHELL_SLOTS.projectSettingsBuild, kit: 'delivery' },
  ])('$slot.name has the contribution of the $kit kit', ({ slot, kit }) => {
    expect(contributed(slot.domainId), slot.name).toEqual([{ package: kit, kit, entry: true }]);
  });
});

/**
 * Project › Sources draws no kit's part of the sources itself: the documents'
 * upload is the project-specs kit's contribution to the anchor above its list,
 * linked by the domain id in the kit's manifest alone.
 */
/**
 * The project frame's anchors that name no kit: what is known of a source and
 * syncing it is the Git kit's, documents are the specs kit's. The domain ids in
 * the kits' manifests are the only link, so a typo there would take the part
 * away with the screens' tests still green.
 */
describe("the project frame's anchors", () => {
  const contributedTo = (domainId: string) =>
    manifests.flatMap((m) =>
      (m.extensions ?? [])
        .filter((e) => e.domain === domainId)
        .map((e) => ({
          package: m.kit,
          kit: e.presentation.kit,
          entry: (m.entries ?? []).some((entry) => entry.id === e.entry),
        }))
    );

  it.each([
    [SHELL_SLOTS.projectSourcesContent, 'project-specs'],
    [SHELL_SLOTS.projectFilesContent, 'project-specs'],
    [SHELL_SLOTS.projectSourcesList, 'project-git'],
    [SHELL_SLOTS.projectSettingsRepositories, 'project-git'],
    [SHELL_SLOTS.projectOverviewRepositories, 'project-git'],
    [SHELL_SLOTS.projectFrame, 'project-git'],
  ])('$name has the part of one kit, %s', (slot, kit) => {
    expect(contributedTo(slot.domainId)).toEqual([{ package: kit, kit, entry: true }]);
  });

  it('are each a domain of their own', () => {
    const anchors = [
      SHELL_SLOTS.projectSourcesContent,
      SHELL_SLOTS.projectFilesContent,
      SHELL_SLOTS.projectSourcesList,
      SHELL_SLOTS.projectSettingsRepositories,
      SHELL_SLOTS.projectOverviewRepositories,
      SHELL_SLOTS.projectFrame,
    ];
    expect(new Set(anchors.map((slot) => slot.domainId)).size).toBe(anchors.length);
  });
});

/**
 * A vendor's invitation is answered where the company's owner can reach it
 * with no workspace yet (ADR-0086 Amendment 4): the Inbox, where the header's
 * button and the item lead, and Organization › Workspaces, where Projects
 * leads before the first workspace; and still above a workspace's project
 * list. The domain ids in the kit's manifest are the only link, so a typo
 * there would take the block away with the screens' tests still green.
 */
describe("the invitation block's anchors", () => {
  const block = (domainId: string) =>
    manifests.flatMap((m) =>
      (m.extensions ?? [])
        .filter((e) => e.domain === domainId && e.presentation.label === 'Invitations from vendors')
        .map((e) => ({
          package: m.kit,
          kit: e.presentation.kit,
          entry: e.entry,
          own: (m.entries ?? []).some((x) => x.id === e.entry),
          every: e.presentation.everyOrganization === true,
        }))
    );
  const anchors = [SHELL_SLOTS.organizationInboxContent, SHELL_SLOTS.organizationWorkspacesContent, SHELL_SLOTS.workspaceProjectsContent];

  it.each(anchors)('$name has the block of the vendor-code kit', (slot) => {
    expect(
      block(slot.domainId).map((b) => ({ package: b.package, kit: b.kit, own: b.own })),
      slot.name
    ).toEqual([{ package: 'vendor-code', kit: 'vendor-code', own: true }]);
  });

  // A company that never installed the kit answers too: the block reaches
  // every organization while the deployment runs the kit.
  it.each(anchors)('$name has it for organizations without the kit', (slot) => {
    expect(block(slot.domainId).map((b) => b.every), slot.name).toEqual([true]);
  });

  it('marks no other contribution of any package as reaching every organization', () => {
    const marked = manifests.flatMap((m) =>
      (m.extensions ?? []).filter((e) => e.presentation.everyOrganization === true).map((e) => e.presentation.label)
    );
    expect(marked).toEqual(anchors.map(() => 'Invitations from vendors'));
  });

  it('mounts it from an entry of its own in each place: one lifecycle holds one root', () => {
    const entries = anchors.flatMap((slot) => block(slot.domainId).map((b) => b.entry));
    expect(entries).toHaveLength(anchors.length);
    expect(new Set(entries).size).toBe(anchors.length);
  });
});
