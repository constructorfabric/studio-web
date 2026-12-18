/**
 * Settings › General: the project's name, what it is for and its icon, as
 * `project_settings` reads them and `project_settings_set` changes them. The
 * description and the icon show in the project list beside the name.
 */

import React, { useState } from 'react';
import { Button, Card, CardContent, Input, Textarea } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import type { ProjectSettings, ProjectSettingsChange } from '../../../../api/ProjectSettingsApiService';
import { useSettingsSectionTranslations } from '../../../../i18n';
import { ProjectIcon } from '../../../../components/ProjectIcon';
import { projectIcon, type ProjectIconChoice } from '../../../../model/projectIcon';
import { useProjectSettings } from '../../../../shared/useProjectSettings';
import { ReadFailed, SectionSkeleton } from '../../../../components/SectionStates';
import styles from './SettingsSection.module.css';

interface Draft {
  name: string;
  description: string;
  icon: ProjectIconChoice | null;
}

const draftOf = (s: ProjectSettings): Draft => ({
  name: s.name,
  description: s.description ?? '',
  icon: projectIcon(s.icon_glyph, s.icon_color),
});

/** What the draft changes against the settings read; empty when nothing does. */
export function settingsChange(read: ProjectSettings, draft: Draft): ProjectSettingsChange {
  const change: ProjectSettingsChange = {};
  const name = draft.name.trim();
  if (name && name !== read.name) change.name = name;
  const description = draft.description.trim();
  if (description !== (read.description ?? '')) change.description = description;
  const before = projectIcon(read.icon_glyph, read.icon_color);
  if (draft.icon?.glyph !== before?.glyph || draft.icon?.color !== before?.color) {
    change.icon_glyph = draft.icon?.glyph ?? '';
    change.icon_color = draft.icon?.color ?? '';
  }
  return change;
}

export const GeneralSettings: React.FC<{
  projectId: string;
  /** The name changed: the header reads the project again. */
  onRenamed: () => void;
  /** An archived project's settings are shown, never changed. */
  readOnly?: boolean;
}> = ({ projectId, onRenamed, readOnly = false }) => {
  const { t } = useSettingsSectionTranslations();
  const { settings, loading, failed, retry, save } = useProjectSettings(projectId);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (loading) return <SectionSkeleton />;
  if (failed || !settings) return <ReadFailed message={t('general_read_failed')} retryLabel={t('retry')} onRetry={retry} />;

  const shown = draft ?? draftOf(settings);
  const change = settingsChange(settings, shown);
  const dirty = Object.keys(change).length > 0;
  const edit = (next: Partial<Draft>) => {
    setDraft({ ...shown, ...next });
    setSaved(false);
  };
  const glyphs = settings.glyphs;
  const colors = settings.colors;
  const icon = shown.icon;

  return (
    <Card data-settings-general>
      <CardContent>
        <form
          className={styles.card}
          onSubmit={async (event) => {
            event.preventDefault();
            if (saving || !dirty || !shown.name.trim()) return;
            setSaving(true);
            setError(null);
            try {
              await save(change);
              setDraft(null);
              setSaved(true);
              if (change.name) onRenamed();
            } catch (failure) {
              setError(refusalText(failure) ?? String(failure));
            } finally {
              setSaving(false);
            }
          }}
        >
          <h3 className={styles.title}>{t('general_title')}</h3>
          <label className={styles.field}>
            {t('field_name')}
            <Input
              value={shown.name}
              required
              disabled={saving || readOnly}
              onChange={(event) => edit({ name: event.target.value })}
            />
          </label>
          <label className={styles.field}>
            {t('field_description')}
            <Textarea
              value={shown.description}
              rows={3}
              maxLength={2000}
              disabled={saving || readOnly}
              onChange={(event) => edit({ description: event.target.value })}
            />
            <span className={styles.note}>{t('description_hint')}</span>
          </label>
          <fieldset className={styles.choices} disabled={saving || readOnly} data-icon-glyphs>
            <legend>{t('field_icon')}</legend>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              aria-pressed={icon === null}
              className={icon === null ? styles.chosen : undefined}
              aria-label={t('icon_default')}
              title={t('icon_default')}
              onClick={() => edit({ icon: null })}
            >
              <ProjectIcon icon={null} size="small" />
            </Button>
            {glyphs.map((glyph) => {
              const choice = projectIcon(glyph, icon?.color ?? 'neutral');
              if (!choice) return null;
              const chosen = icon?.glyph === glyph;
              return (
                <Button
                  key={glyph}
                  type="button"
                  variant="ghost"
                  size="sm"
                  aria-pressed={chosen}
                  className={chosen ? styles.chosen : undefined}
                  aria-label={t(`glyph_${glyph}`)}
                  title={t(`glyph_${glyph}`)}
                  onClick={() => edit({ icon: choice })}
                  data-icon-glyph={glyph}
                >
                  <ProjectIcon icon={choice} size="small" />
                </Button>
              );
            })}
          </fieldset>
          {icon && (
            <fieldset className={styles.choices} disabled={saving || readOnly} data-icon-colors>
              <legend>{t('field_icon_color')}</legend>
              {colors.map((color) => {
                const choice = projectIcon(icon.glyph, color);
                if (!choice) return null;
                const chosen = icon.color === color;
                return (
                  <Button
                    key={color}
                    type="button"
                    variant="ghost"
                    size="sm"
                    aria-pressed={chosen}
                    className={chosen ? styles.chosen : undefined}
                    aria-label={t(`color_${color}`)}
                    title={t(`color_${color}`)}
                    onClick={() => edit({ icon: choice })}
                    data-icon-color={color}
                  >
                    <ProjectIcon icon={choice} size="small" />
                  </Button>
                );
              })}
            </fieldset>
          )}
          {!readOnly && (
            <div className={styles.actions}>
              <Button type="submit" disabled={saving || !dirty || !shown.name.trim()}>
                {t(saving ? 'saving' : 'save')}
              </Button>
              {saved && <span role="status">{t('saved')}</span>}
            </div>
          )}
          {error && (
            <p role="alert" className={styles.failure}>
              {t('save_failed', { reason: error })}
            </p>
          )}
        </form>
      </CardContent>
    </Card>
  );
};

GeneralSettings.displayName = 'GeneralSettings';
