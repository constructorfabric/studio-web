import { useEffect, useState } from 'react';

export function useRead<T>(load: () => Promise<T>, version = 0): { data?: T; error?: string } {
  const [state, set] = useState<{ version: number; load: () => Promise<T>; data?: T; error?: string }>();
  useEffect(() => {
    let active = true;
    load().then(
      (data) => {
        if (active) set({ version, load, data });
      },
      (error: unknown) => {
        if (active) set({ version, load, error: String(error) });
      },
    );
    return () => {
      active = false;
    };
  }, [load, version]);
  return state?.load === load && state.version === version ? state : {};
}
