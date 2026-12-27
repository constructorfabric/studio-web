/**
 * The delivery kit's section of Project › Settings › CI and build (the
 * shell's `project.settings.build` slot), below the organization's CI: where
 * this project's builds run (ADR-0089 `build_on`, `build_setup`), the
 * organization's default or the project's own choice, which it may change
 * (`build_setup_configure`), and how many parts its build plan has. An
 * environment is chosen on the Build tab, where the environments are; the
 * plan derived from the repositories is counted here and shown there.
 *
 * An archived project offers no change: the section reads the project's
 * settings for it, and again each time the screen says it was archived or
 * restored (`useKitContentChanges`). A slot contribution, not a screen: one
 * lifecycle singleton holds one root, so it is an entry of its own.
 */

import React, { useEffect, useState } from 'react';
import { apiRegistry, useApiQuery, useMfeBridge, useQueryCache, useSharedProperty } from '@gears-frontx/react';
import { Button, NativeSelect, NativeSelectOption } from '@gears-frontx/ui-kit';
import {
  anchorKitThemeOnShadowHost,
  openScreen,
  refusalText,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  StudioMfeLifecycle,
  useHostChrome,
  useKitContentChanges,
} from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { ReleasesApiService } from './api/ReleasesApiService';
import { useReleasesTranslations } from './i18n';
import { mfeApp } from './init';
import { buildOnChoice, buildOnInForce, withBuildOn, type BuildOnChoice } from './model/build-on';
import styles from './settingsBuild.module.css';

/** The Build tab, this package's own screen, where the build plan and an environment are chosen. */
const BUILD_ROUTE = '/releases';

const KNOWN_BUILD_ON = ['environment', 'ci'];

export function SettingsBuild({ projectId }: { projectId: string }) {
  const { containerRef, dataTheme } = useHostChrome();
  const { t, loading } = useReleasesTranslations();
  const bridge = useMfeBridge();
  const cache = useQueryCache();
  const api = apiRegistry.getService(ReleasesApiService);
  const setup = useApiQuery(api.buildSetup({ projectId }));
  const settings = useApiQuery(api.projectArchiveState({ projectId }));
  const changes = useKitContentChanges('project.settings.build');
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const refetchSettings = settings.refetch;

  useEffect(() => {
    if (changes > 0) void refetchSettings();
  }, [changes, refetchSettings]);

  const readOnly = settings.data?.archived === true;
  const buildOnName = (value: string | null) =>
    value === null
      ? t('settings_build_on_unknown')
      : KNOWN_BUILD_ON.includes(value)
        ? t(`settings_build_on_${value}`)
        : value;

  const body = () => {
    if (setup.isLoading) return null;
    if (setup.isError || !setup.data) return <p className={styles.note}>{t('settings_build_read_failed')}</p>;
    const read = setup.data;
    const choice = buildOnChoice(read.configuration);
    const fallback = read.build_on_default;
    const inForce = buildOnInForce(read.configuration, fallback);
    const choose = async (next: BuildOnChoice) => {
      if (next === 'environment' || next === choice) return;
      setSaving(true);
      setError(null);
      try {
        await api.saveBuildConfiguration(projectId).fetch(withBuildOn(read.configuration, next));
        void cache.invalidate(api.buildSetup({ projectId }));
      } catch (failure) {
        setError(refusalText(failure) ?? String(failure));
      } finally {
        setSaving(false);
      }
    };
    return (
      <>
        <dl className={styles.facts}>
          <dt>{t('settings_build_on_in_force')}</dt>
          <dd data-settings-build-on={inForce ?? ''}>{buildOnName(inForce)}</dd>
          <dt>{t('settings_build_parts')}</dt>
          <dd data-settings-build-parts>{t.count('settings_build_parts_count', read.parts.length)}</dd>
        </dl>
        <label className={styles.field}>
          {t('settings_build_on_choice')}
          <NativeSelect
            value={choice}
            disabled={readOnly || saving}
            onChange={(event) => void choose(event.target.value as BuildOnChoice)}
            data-settings-build-on-choice
          >
            <NativeSelectOption value="default">
              {t('settings_build_on_choice_default', { place: buildOnName(fallback ?? null) })}
            </NativeSelectOption>
            <NativeSelectOption value="ci">{t('settings_build_on_ci')}</NativeSelectOption>
            {choice === 'environment' && (
              <NativeSelectOption value="environment">{t('settings_build_on_environment')}</NativeSelectOption>
            )}
          </NativeSelect>
          <span className={styles.note}>{t('settings_build_on_choice_hint')}</span>
        </label>
        {error && (
          <p role="alert" className={styles.failure}>
            {t('settings_build_save_failed', { reason: error })}
          </p>
        )}
      </>
    );
  };

  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme} data-settings-build>
      {!loading && (
        <>
          {body()}
          <div className={styles.row}>
            <Button size="sm" variant="ghost" onClick={() => openScreen(bridge, BUILD_ROUTE)} data-settings-open-build>
              {t('settings_build_open')}
            </Button>
          </div>
        </>
      )}
    </div>
  );
}

function ProjectSettingsBuild() {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  if (typeof project !== 'string' || !project) return null;
  return <SettingsBuild key={project} projectId={project} />;
}

class SettingsBuildLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, anchorKitThemeOnShadowHost(kitTheme));
  }

  protected renderContent(): React.ReactNode {
    return <ProjectSettingsBuild />;
  }
}

export default new SettingsBuildLifecycle();
