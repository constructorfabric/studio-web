import { useEffect, useLayoutEffect, useRef, useState } from 'react';

/** Named, single-outlet placements owned by the host. */
export type KitContentSlotName =
  | 'project.overview.lead'
  | 'project.overview.content'
  | 'project.overview.side'
  | 'organization.overview.content'
  | 'organization.inbox.content'
  | 'workspace.projects.content'
  | 'admin.profile.connections'
  | 'admin.objects.content'
  | 'admin.connections.content';

export const KIT_CONTENT_SLOT_EVENT = 'studio:kit-content-slot';

/**
 * Said at an anchor when what its screen shows beside it changed (a row
 * added, edited or removed), so a contribution that reads the same things
 * reads them again. Composed and bubbling: it leaves the screen's shadow root
 * and reaches the window, where a contribution, in a root of its own, hears
 * it ({@link useKitContentChanges}). The detail is `{ name }`, the anchor's.
 */
export const KIT_CONTENT_CHANGED_EVENT = 'studio:kit-content-changed';

export interface KitContentSlotProps {
  name: KitContentSlotName;
  /**
   * The screen's word that what it shows beside the anchor changed: each new
   * value tells the contributions to read again ({@link KIT_CONTENT_CHANGED_EVENT}).
   * The first value says nothing: a contribution reads when it mounts.
   */
  revision?: number;
}

/** An anchor inside a screen's shadow root. The host owns the contributions. */
export function KitContentSlot({ name, revision }: KitContentSlotProps) {
  const anchor = useRef<HTMLDivElement>(null);
  const said = useRef(revision);
  useLayoutEffect(() => {
    const node = anchor.current;
    if (!node) return;
    const signal = (attached: boolean) => node.dispatchEvent(new CustomEvent(KIT_CONTENT_SLOT_EVENT, {
      bubbles: true,
      composed: true,
      detail: { name, attached },
    }));
    signal(true);
    return () => { signal(false); };
  }, [name]);
  useEffect(() => {
    if (said.current === revision) return;
    said.current = revision;
    anchor.current?.dispatchEvent(new CustomEvent(KIT_CONTENT_CHANGED_EVENT, {
      bubbles: true,
      composed: true,
      detail: { name },
    }));
  }, [name, revision]);
  return <div ref={anchor} data-kit-content-anchor={name} style={{ display: 'contents' }} />;
}

/**
 * In a contribution: how many times the screen it is drawn in said that what
 * it shows beside anchor `name` changed, since this mounted. Put it among a
 * read's dependencies, and the contribution reads again when the screen's
 * list does.
 */
export function useKitContentChanges(name: KitContentSlotName): number {
  const [changes, setChanges] = useState(0);
  useEffect(() => {
    const heard = (event: Event) => {
      if ((event as CustomEvent<{ name?: unknown } | null>).detail?.name === name) setChanges((n) => n + 1);
    };
    window.addEventListener(KIT_CONTENT_CHANGED_EVENT, heard);
    return () => window.removeEventListener(KIT_CONTENT_CHANGED_EVENT, heard);
  }, [name]);
  return changes;
}
