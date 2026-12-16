/**
 * The Build tab's plan (ADR-0089), on Releases' Build stage: WHAT the
 * project builds and WHERE it goes, read by the server from the project's
 * repositories (`GET …/build-setup`) -- per repository and part the recipe,
 * where it is built from, the evidence, the toolchain, the steps, the image
 * it makes and what deploys it, and a generated Dockerfile to read and edit.
 * Below it the build configuration, kept apart from the plan: where builds
 * run and where images go (each "not chosen yet" until a member chooses),
 * and the member's changes to each part. Shown with no environment,
 * registry or builder. The rules are in `model/build-plan.ts`; the server
 * checks the configuration again and its refusal is shown as it says it.
 */

import { useEffect, useMemo, useState } from 'react';
import { Badge, Button, Checkbox, Input, NativeSelect, NativeSelectOption, Textarea } from '@gears-frontx/ui-kit';
import type { BuildConfiguration, BuildPart, BuildSetupView } from '../../api/types';
import {
  byRepository,
  counts,
  imageReference,
  openFor,
  overrideOf,
  placeOf,
  placeValue,
  recipeKey,
  sourceLine,
  withArg,
  withDockerfile,
  withHealthPath,
  withIncluded,
  withPlace,
} from '../../model/build-plan';
import { ErrorLine, errText, useApi, useReleases } from './parts';
import styles from './ReleasesScreen.module.css';

export function BuildPlan({
  round,
  environments,
  onChanged,
}: {
  /** Bumped when the screen reads again. */
  round: number;
  /** The environments the project sees: what builds may run on and publish to. */
  environments: { id: string; name: string }[];
  onChanged: (message: string) => void;
}) {
  const { t, projectId } = useReleases();
  const api = useApi();
  const [view, setView] = useState<BuildSetupView | null>(null);
  const [draft, setDraft] = useState<BuildConfiguration>({});
  const [readError, setReadError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    api
      .buildSetup({ projectId })
      .fetch({ staleTime: 0 })
      .then((v) => {
        if (!live) return;
        setView(v);
        setDraft(v.configuration ?? {});
        setReadError(null);
      })
      .catch((e: unknown) => live && setReadError(errText(e)));
    return () => {
      live = false;
    };
  }, [api, projectId, round]);

  const dirty = useMemo(() => !!view && JSON.stringify(draft) !== JSON.stringify(view.configuration ?? {}), [draft, view]);

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const next = await api.saveBuildConfiguration(projectId).fetch(draft);
      setView(next);
      setDraft(next.configuration ?? {});
      onChanged(t('build_plan_saved'));
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  if (readError) {
    return (
      <section className={`${styles.card} ${styles.buildSetupCard}`} data-build-plan>
        <h3 className={styles.subTitle}>{t('build_plan')}</h3>
        <ErrorLine>{t('build_plan_unavailable', { error: readError })}</ErrorLine>
      </section>
    );
  }
  if (!view) {
    return (
      <section className={`${styles.card} ${styles.buildSetupCard}`} data-build-plan>
        <h3 className={styles.subTitle}>{t('build_plan')}</h3>
        <p className={styles.muted}>{t('build_plan_reading')}</p>
      </section>
    );
  }
  const n = counts(view.parts);
  return (
    <section className={`${styles.card} ${styles.buildSetupCard}`} data-build-plan>
      <div className={styles.sectionHead}>
        <span className={styles.groupText}>
          <h3 className={styles.subTitle}>{t('build_plan')}</h3>
          <Badge variant="secondary">{t('build_plan_counts', { included: n.included, found: n.found })}</Badge>
        </span>
      </div>
      <p className={styles.muted}>{t('build_plan_about')}</p>
      {view.notes.length > 0 && (
        <ul className={styles.list} data-build-plan-notes>
          {view.notes.map((x) => (
            <li key={x} className={styles.muted}>
              {x}
            </li>
          ))}
        </ul>
      )}
      {byRepository(view.parts).map((g) => (
        <div key={g.repository} className={styles.stack} data-build-plan-repository={g.repository}>
          <b>{t('build_plan_repository', { repository: g.repository })}</b>
          {g.parts.map((p) => (
            <PartCard
              key={p.id}
              part={p}
              view={view}
              draft={draft}
              onDraft={setDraft}
            />
          ))}
        </div>
      ))}
      <ConfigurationCard view={view} draft={draft} environments={environments} onDraft={setDraft} />
      {error && <ErrorLine>{error}</ErrorLine>}
      {dirty && (
        <div className={styles.row}>
          <Button size="sm" disabled={busy} onClick={() => void save()} data-build-plan-save>
            {t('save')}
          </Button>
          <Button size="sm" variant="outline" disabled={busy} onClick={() => setDraft(view.configuration ?? {})}>
            {t('cancel')}
          </Button>
        </div>
      )}
    </section>
  );
}

/** One part: what is built, from what, how, what it makes and what deploys it. */
function PartCard({
  part: p,
  view,
  draft,
  onDraft,
}: {
  part: BuildPart;
  view: BuildSetupView;
  draft: BuildConfiguration;
  onDraft: (c: BuildConfiguration) => void;
}) {
  const { t } = useReleases();
  const [showDockerfile, setShowDockerfile] = useState(false);
  const o = overrideOf(draft, p.id);
  const included = p.supported && !o.exclude;
  const open = openFor(view, p.id);
  const generatedText = p.generated?.dockerfile ?? '';
  // The server's answer carries a saved edit already laid on; without one,
  // typing back Studio's own text drops the edit.
  const savedEdit = !!overrideOf(view.configuration ?? {}, p.id).dockerfile;
  const shown = o.dockerfile ?? generatedText;
  return (
    <div className={styles.buildGroup} data-build-plan-part={p.id} data-build-plan-recipe={p.recipe}>
      <div className={styles.wrapRow}>
        <label className={styles.row}>
          <Checkbox
            checked={included}
            disabled={!p.supported}
            onCheckedChange={(v) => onDraft(withIncluded(draft, p.id, v === true))}
            aria-label={t('build_plan_include')}
            data-build-plan-include={p.id}
          />
          <b>{p.output.image ?? p.dir}</b>
        </label>
        <Badge variant={p.supported ? 'info' : 'secondary'}>{t(recipeKey(p), { target: p.target ?? '' })}</Badge>
        {p.supported && <Badge variant="secondary">{t(`build_plan_confidence_${p.confidence}`)}</Badge>}
      </div>
      {!p.supported && p.reason && <p className={styles.muted} data-build-plan-reason>{p.reason}</p>}
      <dl className={styles.facts}>
        <dt>{t('build_plan_source')}</dt>
        <dd>
          <code>{sourceLine(p, t('build_plan_generated'))}</code>
        </dd>
        {p.toolchain.length > 0 && (
          <>
            <dt>{t('build_plan_toolchain')}</dt>
            <dd>{p.toolchain.map((x) => `${x.tool} ${x.version}`).join(', ')}</dd>
          </>
        )}
        {p.steps.length > 0 && (
          <>
            <dt>{t('build_plan_steps')}</dt>
            <dd>
              <ol className={styles.list} data-build-plan-steps>
                {p.steps.map((s) => (
                  <li key={s}>{s}</li>
                ))}
              </ol>
            </dd>
          </>
        )}
        <dt>{t('build_plan_output')}</dt>
        <dd data-build-plan-output>
          {t(`build_plan_output_${p.output.kind.replace(/-/g, '_')}`)}
          {p.output.image && (
            <>
              {' '}
              <code>{imageReference(view.image_reference, p.output.image)}</code>
            </>
          )}
        </dd>
        <dt>{t('build_plan_deployed_by')}</dt>
        <dd data-build-plan-consumers>
          {p.consumers.length > 0
            ? p.consumers.map((c) => `${c.path} (${c.says})`).join('; ')
            : p.supported
              ? t('build_plan_studio_chart')
              : '—'}
        </dd>
      </dl>
      {p.evidence.length > 0 && (
        <details>
          <summary className={styles.muted}>{t('build_plan_evidence', { count: p.evidence.length })}</summary>
          <ul className={styles.list} data-build-plan-evidence>
            {p.evidence.map((e) => (
              <li key={`${e.path}:${e.says}`}>
                <code>{e.path}</code> — {e.says}
              </li>
            ))}
          </ul>
        </details>
      )}
      {p.notes.length > 0 && (
        <ul className={styles.list}>
          {p.notes.map((x) => (
            <li key={x} className={styles.muted}>
              {x}
            </li>
          ))}
        </ul>
      )}
      {included && p.questions.length > 0 && (
        <div className={styles.buildForm} data-build-plan-questions>
          <span>{t('build_plan_ask')}</span>
          {p.questions.map((q) => (
            <label key={q.key} className={styles.buildField} data-build-plan-question={q.key}>
              <span>
                <code>{q.key}</code>
                {q.required ? ' *' : ''}
                {open.includes(q.key) && ` · ${t('build_plan_open')}`}
              </span>
              <Input
                className={styles.mono}
                value={q.kind === 'health_path' ? (o.health_path ?? '') : (o.build_args?.[q.key] ?? '')}
                placeholder={q.kind === 'health_path' ? '/health' : (q.default ?? '')}
                onChange={(e) =>
                  onDraft(
                    q.kind === 'health_path'
                      ? withHealthPath(draft, p.id, e.target.value)
                      : withArg(draft, p.id, q.key, e.target.value)
                  )
                }
              />
              <span className={styles.muted}>{q.prompt}</span>
            </label>
          ))}
        </div>
      )}
      {p.generated && (
        <div className={styles.stack}>
          <button
            type="button"
            className={styles.link}
            aria-expanded={showDockerfile}
            onClick={() => setShowDockerfile((s) => !s)}
            data-build-plan-dockerfile-toggle={p.id}
          >
            {showDockerfile ? '▾ ' : '▸ '}
            {t(p.generated.edited || o.dockerfile ? 'build_plan_dockerfile_edited' : 'build_plan_dockerfile')}
          </button>
          {showDockerfile && (
            <Textarea
              className={styles.mono}
              rows={Math.min(30, shown.split('\n').length + 1)}
              value={shown}
              onChange={(e) => onDraft(withDockerfile(draft, p.id, e.target.value, savedEdit ? null : generatedText))}
              aria-label={t('build_plan_dockerfile')}
              data-build-plan-dockerfile={p.id}
            />
          )}
        </div>
      )}
    </div>
  );
}

/** The build configuration: where builds run and publish, each "not chosen yet" until chosen. */
function ConfigurationCard({
  view,
  draft,
  environments,
  onDraft,
}: {
  view: BuildSetupView;
  draft: BuildConfiguration;
  environments: { id: string; name: string }[];
  onDraft: (c: BuildConfiguration) => void;
}) {
  const { t } = useReleases();
  return (
    <fieldset className={styles.buildGroup} data-build-plan-configuration>
      <legend className={styles.buildLegend}>{t('build_plan_configuration')}</legend>
      <span className={styles.muted}>{t('build_plan_configuration_about')}</span>
      <div className={styles.buildFields}>
        <label className={styles.buildField}>
          <span>{t('build_plan_build_on')}</span>
          <NativeSelect
            value={placeValue(draft.build_on)}
            onChange={(e) => onDraft(withPlace(draft, 'build_on', placeOf(e.target.value)))}
            aria-label={t('build_plan_build_on')}
            data-build-plan-build-on
          >
            <NativeSelectOption value="">{t('build_plan_not_chosen')}</NativeSelectOption>
            {environments.map((e) => (
              <NativeSelectOption key={e.id} value={`environment:${e.id}`}>
                {t('build_plan_on_environment', { environment: e.name })}
              </NativeSelectOption>
            ))}
            <NativeSelectOption value="ci">{t('build_plan_on_ci')}</NativeSelectOption>
          </NativeSelect>
        </label>
        <label className={styles.buildField}>
          <span>{t('build_plan_publish_to')}</span>
          <NativeSelect
            value={placeValue(draft.publish_to)}
            onChange={(e) => onDraft(withPlace(draft, 'publish_to', placeOf(e.target.value)))}
            aria-label={t('build_plan_publish_to')}
            data-build-plan-publish-to
          >
            <NativeSelectOption value="">{t('build_plan_not_chosen')}</NativeSelectOption>
            {environments.map((e) => (
              <NativeSelectOption key={e.id} value={`environment:${e.id}`}>
                {t('build_plan_to_registry', { environment: e.name })}
              </NativeSelectOption>
            ))}
          </NativeSelect>
        </label>
      </div>
      {view.stale_parts.length > 0 && (
        <p className={styles.muted} data-build-plan-stale>
          {t('build_plan_stale', { parts: view.stale_parts.join(', ') })}
        </p>
      )}
    </fieldset>
  );
}
