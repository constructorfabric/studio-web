/**
 * Sources' "Changes" (the prototype's `changeShareMode`): the config read
 * fresh, that entry's `share_mode` changed and nothing else, written back —
 * the same read-modify-write Connect source does (mfe-shared
 * `writeProjectSources`). While a write is out the row says Saving…; a failed
 * one leaves it saying Not saved, with the config as it was.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import type { FrontXApp } from '@gears-frontx/react';
import { withShareMode, writeProjectSources, type ProjectSource, type ShareMode } from '@constructor-studio/mfe-shared';

export interface ShareSave {
  mode: ShareMode;
  failed: boolean;
}

export interface ShareSaves {
  /** By source row id (`connection:full_path`); nothing for a row at rest. */
  saves: Readonly<Record<string, ShareSave>>;
  save: (rowId: string, source: Pick<ProjectSource, 'connection_id' | 'full_path'>, mode: ShareMode) => void;
}

const NO_SAVES: Readonly<Record<string, ShareSave>> = {};

/** `app`: this realm's, whose query cache the written config is read again from. */
export function useShareSaves(projectId: string, app: FrontXApp): ShareSaves {
  // Held with the project they are for: another project's rows are other rows.
  const [held, setHeld] = useState<{ projectId: string; saves: Record<string, ShareSave> }>({ projectId, saves: {} });
  const saves = held.projectId === projectId ? held.saves : NO_SAVES;
  const setSaves = useCallback(
    (change: (current: Record<string, ShareSave>) => Record<string, ShareSave>) =>
      setHeld((now) => ({ projectId, saves: change(now.projectId === projectId ? now.saves : {}) })),
    [projectId]
  );
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const save = useCallback(
    (rowId: string, source: Pick<ProjectSource, 'connection_id' | 'full_path'>, mode: ShareMode) => {
      setSaves((current) => ({ ...current, [rowId]: { mode, failed: false } }));
      const settle = (failed: boolean) => {
        if (!mounted.current) return;
        // A write for a project no longer open says nothing to this one's rows.
        setHeld((now) => {
          if (now.projectId !== projectId) return now;
          const current = now.saves;
          const next = { ...current };
          if (failed && next[rowId]) next[rowId] = { ...next[rowId], failed: true };
          else delete next[rowId];
          return { projectId, saves: next };
        });
      };
      writeProjectSources(app, projectId, (sources) => withShareMode(sources, source, mode)).then(
        () => settle(false),
        () => settle(true)
      );
    },
    [app, projectId, setSaves]
  );

  return { saves, save };
}
