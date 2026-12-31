/** The folders of documents a graph reads: those found in the repository, and any other by its path. */
import React, { useState } from 'react';
import { Button } from '@gears-frontx/ui-kit';
import type { DocumentFolder } from '../../api/types';
import { folderOf } from '../../model/scope';
import styles from './SpecGraphScreen.module.css';

export const FolderChoice: React.FC<{
  found: DocumentFolder[];
  chosen: string[];
  onChange: (folders: string[]) => void;
  t: (key: string, params?: Record<string, string | number | boolean>) => string;
}> = ({ found, chosen, onChange, t }) => {
  // one added by hand stays in the list when it is unticked
  const [added, setAdded] = useState(() => chosen.filter((c) => !found.some((f) => f.path === c)));
  const [typed, setTyped] = useState('');
  const all = [...found.map((f) => f.path), ...added.filter((a) => !found.some((f) => f.path === a))];
  // in the list's order, whatever the order of the clicks
  const choose = (paths: Set<string>, of = all) => onChange(of.filter((p) => paths.has(p)));
  const folder = folderOf(typed);
  const usable = !!folder && !/\s/.test(folder);
  const add = () => {
    if (!usable) return;
    const next = all.includes(folder) ? all : [...all, folder];
    if (next !== all) setAdded((a) => [...a, folder]);
    choose(new Set([...chosen, folder]), next);
    setTyped('');
  };
  return (
    <fieldset className={styles.traceModes}>
      <legend className={styles.label}>{t('setup_folders')}</legend>
      <span className={styles.muted}>{t(found.length ? 'setup_folders_hint' : 'setup_folders_none')}</span>
      {all.length > 5 && (
        <div className={styles.rowActions}>
          <span className={styles.muted}>{t('setup_folders_chosen', { chosen: chosen.length, count: all.length })}</span>
          <Button type="button" size="sm" variant="ghost" onClick={() => onChange(all)}>
            {t('setup_folders_all')}
          </Button>
          <Button type="button" size="sm" variant="ghost" onClick={() => onChange([])}>
            {t('setup_folders_clear')}
          </Button>
        </div>
      )}
      <div className={styles.folders}>
        {all.map((path) => {
          const counts = found.find((f) => f.path === path);
          return (
            <label key={path} className={styles.radio}>
              <input
                type="checkbox"
                checked={chosen.includes(path)}
                onChange={(e) => {
                  const next = new Set(chosen);
                  if (e.target.checked) next.add(path);
                  else next.delete(path);
                  choose(next);
                }}
              />
              <span>
                <code>{path}</code>{' '}
                {counts && (
                  <span className={styles.muted}>
                    {t('setup_folder_counts', { documents: counts.documents, specs: counts.specs })}
                  </span>
                )}
              </span>
            </label>
          );
        })}
      </div>
      <div className={styles.rowActions}>
        <input
          className={`${styles.input} ${styles.folderPath}`}
          value={typed}
          aria-label={t('setup_folder_other')}
          placeholder={t('setup_folder_other')}
          onChange={(e) => setTyped(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter') return;
            // it adds the folder, and does not send the form
            e.preventDefault();
            add();
          }}
        />
        <Button type="button" size="sm" variant="outline" disabled={!usable} onClick={add}>
          {t('setup_folder_add')}
        </Button>
      </div>
    </fieldset>
  );
};
