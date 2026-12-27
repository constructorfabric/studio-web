import { useCallback, useEffect, useState, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import { KIT_CONTENT_SHOWN_EVENT, KIT_CONTENT_SLOT_EVENT, type KitContentSlotName } from '@constructor-studio/mfe-shared';
import { KitSlot } from '@/app/layout/KitSlot';
import { SHELL_SLOTS } from './slots';

const slots = {
  'project.overview.lead': SHELL_SLOTS.projectOverviewLead,
  'project.overview.content': SHELL_SLOTS.projectOverviewContent,
  'project.overview.side': SHELL_SLOTS.projectOverviewSide,
  'project.overview.repositories': SHELL_SLOTS.projectOverviewRepositories,
  'project.sources.content': SHELL_SLOTS.projectSourcesContent,
  'project.sources.list': SHELL_SLOTS.projectSourcesList,
  'project.settings.repositories': SHELL_SLOTS.projectSettingsRepositories,
  'project.frame': SHELL_SLOTS.projectFrame,
  'project.files.content': SHELL_SLOTS.projectFilesContent,
  'organization.overview.content': SHELL_SLOTS.organizationOverviewContent,
  'organization.inbox.content': SHELL_SLOTS.organizationInboxContent,
  'organization.workspaces.content': SHELL_SLOTS.organizationWorkspacesContent,
  'workspace.projects.content': SHELL_SLOTS.workspaceProjectsContent,
  'admin.profile.connections': SHELL_SLOTS.adminProfileConnections,
  'admin.objects.content': SHELL_SLOTS.adminObjectsContent,
  'admin.connections.content': SHELL_SLOTS.adminConnectionsContent,
  'admin.git-spaces.content': SHELL_SLOTS.adminGitSpacesContent,
  'project.settings.build': SHELL_SLOTS.projectSettingsBuild,
} satisfies Record<KitContentSlotName, (typeof SHELL_SLOTS)[keyof typeof SHELL_SLOTS]>;

export function MfeContentSlots({ screens }: { screens: RefObject<HTMLDivElement | null> }) {
  const [anchors, setAnchors] = useState<Partial<Record<KitContentSlotName, HTMLElement>>>({});
  useEffect(() => {
    const root = screens.current;
    if (!root) return;
    const receive = (event: Event) => {
      const path = event.composedPath();
      const anchor = path[0];
      const detail = (event as CustomEvent<{ name: KitContentSlotName; attached: boolean }>).detail;
      if (!(anchor instanceof HTMLElement) || !detail || !Object.prototype.hasOwnProperty.call(slots, detail.name) ||
          anchor.dataset.kitContentAnchor !== detail.name ||
          path.some((node) => node instanceof HTMLElement && node.hasAttribute('data-kit-slot'))) return;
      const name = detail.name;
      setAnchors((current) => {
        if (detail.attached === true) return current[name] === anchor ? current : { ...current, [name]: anchor };
        if (current[name] !== anchor) return current;
        const next = { ...current };
        delete next[name];
        return next;
      });
    };
    root.addEventListener(KIT_CONTENT_SLOT_EVENT, receive);
    return () => root.removeEventListener(KIT_CONTENT_SLOT_EVENT, receive);
  }, [screens]);

  return Object.entries(anchors).map(([name, anchor]) => createPortal(
    <AnchoredSlot name={name as KitContentSlotName} anchor={anchor} />,
    anchor,
    name
  ));
}

/** One anchor's slot, which tells the anchor how many contributions show there, so the screen can say when none does. */
function AnchoredSlot({ name, anchor }: { name: KitContentSlotName; anchor: HTMLElement }) {
  const tell = useCallback(
    (count: number) => {
      anchor.dispatchEvent(new CustomEvent(KIT_CONTENT_SHOWN_EVENT, { detail: { name, count } }));
    },
    [anchor, name]
  );
  return <KitSlot slot={slots[name]} direction="column" insideScreen onShown={tell} />;
}
