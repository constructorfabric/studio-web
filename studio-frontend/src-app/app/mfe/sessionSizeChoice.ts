import type { SessionSize } from '@/app/api/StudioSessionApiService';

interface Choice {
  sizes: SessionSize[];
  select(id?: string): void;
}

let current: Choice | null = null;
const listeners = new Set<() => void>();

export const sizeChoice = {
  current: () => current,
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
};

export function cancelSizeChoice() {
  current?.select();
}

export function chooseSize(sizes: SessionSize[]): Promise<string | undefined> {
  cancelSizeChoice();
  return new Promise((resolve) => {
    const choice: Choice = {
      sizes,
      select(id) {
        if (current !== choice) return;
        current = null;
        resolve(id);
        listeners.forEach((listener) => listener());
      },
    };
    current = choice;
    listeners.forEach((listener) => listener());
  });
}
