/**
 * How the project builds (ADR-0054 §7), on Releases' Build stage: from
 * `product.gdl` on gears, or from the repository's own Dockerfiles and Helm
 * chart. Shows it, and lets a member who may write the project's settings
 * set the own build the short way -- Studio reads the repository's
 * Dockerfile and chart (`…/project-build/detected`) and asks only the build
 * args the Dockerfile needs -- with every setting under Advanced (filled by
 * hand, or from a `.json` file of the repository); or go back to gears. The
 * rules are in `model/project-build.ts`; the server checks them again and
 * its refusal (a 403 included) is shown as it says it.
 */

import { useEffect, useMemo, useState } from 'react';
import { Badge, Button, Checkbox, Input, NativeSelect, NativeSelectOption } from '@gears-frontx/ui-kit';
import { isNotFound, useScreenAvailability } from '@constructor-studio/mfe-shared';
import { ROUTES } from '../../model/path';
import type { DetectedBuild, EnvironmentBinding, ProjectBuild, ProjectConfigSource } from '../../api/types';
import {
  DEFAULT_BUILD_FILE,
  answersOf,
  argOf,
  bindingHost,
  buildOf,
  componentsOf,
  detectedBuildOf,
  detectedForm,
  emptyComponent,
  emptyImage,
  formOf,
  homeSource,
  isAddressArg,
  isOwnBuild,
  sourcePaths,
  unusedSources,
  withArgs,
  type BuildForm,
  type ComponentForm,
  type ImageForm,
} from '../../model/project-build';
import { Confirm, ErrorLine, errText, useApi, useReleases } from './parts';
import styles from './ReleasesScreen.module.css';

/** What the form is doing: the short way from the Dockerfile, or every setting of a saved build. */
type Mode = 'detect' | 'edit';

export function BuildSetup({
  round,
  bindings,
  onChanged,
  onEnvironment,
}: {
  /** Bumped when the screen reads again. */
  round: number;
  /** The project's environment bindings: a host there fills an address arg. */
  bindings?: EnvironmentBinding[];
  onChanged: (message: string) => void;
  /** Open the Environment stage, where each environment's deploy values are. */
  onEnvironment: () => void;
}) {
  const { t, projectId } = useReleases();
  const api = useApi();
  const [build, setBuild] = useState<ProjectBuild | null>(null);
  const [readError, setReadError] = useState<string | null>(null);
  const [mode, setMode] = useState<Mode | null>(null);
  const [form, setForm] = useState<BuildForm | null>(null);
  const [detected, setDetected] = useState<DetectedBuild | null>(null);
  const [detecting, setDetecting] = useState(false);
  const [detectError, setDetectError] = useState<string | null>(null);
  const [advanced, setAdvanced] = useState(false);
  const [toGears, setToGears] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const host = useMemo(() => bindingHost(bindings), [bindings]);
  // The project's repositories: a build takes images from any of them.
  const [sources, setSources] = useState<ProjectConfigSource[]>([]);

  useEffect(() => {
    let live = true;
    api
      .projectConfig({ projectId })
      .fetch({ staleTime: 0 })
      .then((c) => live && setSources(c.value?.sources ?? []))
      .catch(() => live && setSources([]));
    return () => {
      live = false;
    };
  }, [api, projectId, round]);

  useEffect(() => {
    let live = true;
    api
      .projectBuild({ projectId })
      .fetch({ staleTime: 0 })
      .then((b) => {
        if (!live) return;
        setBuild(b);
        setReadError(null);
      })
      .catch((e: unknown) => live && setReadError(isNotFound(e) ? null : errText(e)));
    return () => {
      live = false;
    };
  }, [api, projectId, round]);

  const close = () => {
    setMode(null);
    setForm(null);
    setDetected(null);
    setDetectError(null);
    setAdvanced(false);
    setError(null);
  };

  const save = async (next: ProjectBuild, message: string) => {
    setBusy(true);
    setError(null);
    try {
      setBuild(await api.saveProjectBuild(projectId).fetch(next));
      close();
      setToGears(false);
      onChanged(message);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const submit = () => {
    if (!form) return;
    const out = mode === 'detect' ? detectedBuildOf(form, detected?.required_args) : buildOf(form);
    if (out.problem) {
      setError(t(out.problem.key, out.problem.params));
      return;
    }
    void save(out.build, t('build_setup_saved'));
  };

  /** The short way: read the repository's Dockerfile and chart, and fill the form from them. */
  const startDetect = async () => {
    setError(null);
    setDetectError(null);
    setMode('detect');
    setAdvanced(false);
    setForm(null);
    setDetecting(true);
    try {
      const d = await api.projectBuildDetected({ projectId }).fetch({ staleTime: 0 });
      setDetected(d);
      setForm(detectedForm(d, answersOf(d, host)));
      // Nothing proposed: every setting is to be given by hand.
      if (!d.build) setAdvanced(true);
    } catch (e) {
      setDetected(null);
      setDetectError(errText(e));
      setForm(formOf(null));
      setAdvanced(true);
    } finally {
      setDetecting(false);
    }
  };

  const own = isOwnBuild(build);
  // Building on gears needs the Project product kit; without it (Glasshouse)
  // a project builds only its repository's own Dockerfile.
  const gears = useScreenAvailability().route(ROUTES.product);
  return (
    <section className={`${styles.card} ${styles.buildSetupCard}`} data-build-setup={own ? 'own' : 'gears'}>
      <div className={styles.sectionHead}>
        <span className={styles.groupText}>
          <h3 className={styles.subTitle}>{t('build_setup')}</h3>
          <Badge variant={own ? 'info' : 'secondary'}>{t(own ? 'build_setup_own' : gears ? 'build_setup_gears' : 'build_setup_none')}</Badge>
        </span>
        {!mode && (
          <span className={styles.row}>
            {own ? (
              <Button size="sm" variant="outline" onClick={() => { setError(null); setMode('edit'); setForm(formOf(build)); }} data-build-setup-edit>
                {t('build_setup_edit')}
              </Button>
            ) : (
              <Button size="sm" variant="outline" onClick={() => void startDetect()} data-build-setup-edit>
                {t('build_setup_set_own')}
              </Button>
            )}
            {own && gears && (
              <Button size="sm" variant="outline" onClick={() => { setError(null); setToGears(true); }} data-build-setup-gears>
                {t('build_setup_to_gears')}
              </Button>
            )}
          </span>
        )}
      </div>
      {readError && <ErrorLine>{readError}</ErrorLine>}
      {!mode && build && (own ? <OwnBuildFacts build={build} sources={sources} /> : <p className={styles.muted}>{t(gears ? 'build_setup_gears_about' : 'build_setup_none_about')}</p>)}
      {!mode && own && (
        <p className={styles.muted}>
          {t('build_setup_values_where')}{' '}
          <button type="button" className={styles.link} onClick={onEnvironment} data-build-setup-values>
            {t('build_setup_values_open')}
          </button>
        </p>
      )}
      {mode === 'detect' && (
        <div className={styles.buildForm} data-build-setup-detect>
          {detecting && <p className={styles.muted}>{t('build_setup_reading')}</p>}
          {detectError && <p className={styles.muted} data-build-setup-detect-error>{t('build_setup_detect_failed', { error: detectError })}</p>}
          {detected && !detected.build && <p className={styles.muted}>{t('build_setup_no_dockerfile')}</p>}
          {detected?.build && form && (
            <DetectedSummary detected={detected} form={form} host={host} onForm={setForm} />
          )}
          {form && (
            <div className={styles.buildGroupPlain}>
              <button
                type="button"
                className={styles.link}
                aria-expanded={advanced}
                onClick={() => setAdvanced((a) => !a)}
                data-build-setup-advanced
              >
                {advanced ? '▾ ' : '▸ '}
                {t('build_setup_advanced')}
              </button>
              {advanced && <span className={styles.muted}>{t('build_setup_advanced_about')}</span>}
            </div>
          )}
          {form && advanced && <BuildEditor form={form} sources={sources} busy={busy} onForm={setForm} onError={setError} />}
          {form && <Actions busy={busy} onSave={submit} onCancel={close} />}
        </div>
      )}
      {mode === 'edit' && form && (
        <div className={styles.buildForm}>
          <BuildEditor form={form} sources={sources} busy={busy} onForm={setForm} onError={setError} />
          <Actions busy={busy} onSave={submit} onCancel={close} />
        </div>
      )}
      {error && !toGears && <ErrorLine>{error}</ErrorLine>}
      {toGears && (
        <Confirm
          title={t('build_setup_to_gears_title')}
          body={t('build_setup_to_gears_body')}
          confirmLabel={t('build_setup_to_gears')}
          busy={busy}
          error={error}
          onCancel={() => { setToGears(false); setError(null); }}
          onConfirm={() => void save({ kind: 'gears' }, t('build_setup_on_gears'))}
        />
      )}
    </section>
  );
}

function Actions({ busy, onSave, onCancel }: { busy: boolean; onSave: () => void; onCancel: () => void }) {
  const { t } = useReleases();
  return (
    <div className={styles.row}>
      <Button size="sm" disabled={busy} onClick={onSave} data-build-setup-save>
        {t('save')}
      </Button>
      <Button size="sm" variant="outline" disabled={busy} onClick={onCancel}>
        {t('cancel')}
      </Button>
    </div>
  );
}

/** "Studio read your Dockerfile": what the build will be, from the form (so
 *  Advanced's changes show), and the args the Dockerfile still needs. */
function DetectedSummary({
  detected,
  form,
  host,
  onForm,
}: {
  detected: DetectedBuild;
  form: BuildForm;
  host: string;
  onForm: (f: BuildForm) => void;
}) {
  const { t } = useReleases();
  const image = form.images[0];
  const file = detected.dockerfiles?.find((d) => d.path === image?.dockerfile) ?? detected.dockerfiles?.[0];
  const uid = form.web.runAsUser.trim();
  const user = file?.user?.trim();
  const required = detected.required_args ?? [];
  return (
    <div className={styles.buildGroup} data-build-setup-summary>
      <b>{t('build_setup_read_title')}</b>
      <dl className={styles.facts}>
        <dt>{t('build_setup_read_dockerfile')}</dt>
        <dd>
          <code>{image?.dockerfile}</code>
        </dd>
        <dt>{t('build_setup_read_image')}</dt>
        <dd>
          <code>{image?.name}</code>
        </dd>
        {!form.chart.trim() && (
          <>
            <dt>{t('build_setup_read_port')}</dt>
            <dd>{form.web.port.trim() || '8080'}</dd>
            <dt>{t('build_setup_read_user')}</dt>
            <dd>
              {uid
                ? user && user !== uid
                  ? t('build_setup_read_user_line', { user, uid })
                  : uid
                : t('build_setup_read_user_image')}
            </dd>
            <dt>{t('build_setup_read_health')}</dt>
            <dd>
              <code>{form.web.healthPath.trim() || '/'}</code>
            </dd>
          </>
        )}
        <dt>{t('build_setup_read_chart')}</dt>
        <dd>
          {form.chart.trim()
            ? t('build_setup_read_chart_repo', { chart: form.chart.trim() })
            : t('build_setup_read_chart_default')}
        </dd>
      </dl>
      {(detected.notes ?? []).length > 0 && (
        <ul className={styles.list} data-build-setup-notes>
          {(detected.notes ?? []).map((n) => (
            <li key={n} className={styles.muted}>
              {n}
            </li>
          ))}
        </ul>
      )}
      {required.length > 0 ? (
        <div className={styles.buildForm} data-build-setup-ask>
          <span>{t('build_setup_read_ask')}</span>
          {required.map((a) => {
            const value = argOf(form, a.name);
            const prefilled = !!host && isAddressArg(a.name) && value === `https://${host}`;
            return (
              <label key={a.name} className={styles.buildField} data-build-setup-arg-input={a.name}>
                <span>
                  <code>{a.name}</code>
                  {a.enforced ? ' *' : ''}
                </span>
                <Input
                  className={styles.mono}
                  value={value}
                  placeholder={isAddressArg(a.name) ? 'https://…' : ''}
                  onChange={(e) => onForm(withArgs(form, { [a.name]: e.target.value }))}
                />
                {a.comment && <span className={styles.muted}>{a.comment}</span>}
                {prefilled && <span className={styles.muted}>{t('build_setup_arg_prefilled', { host })}</span>}
              </label>
            );
          })}
        </div>
      ) : (
        <span className={styles.muted}>{t('build_setup_read_ok')}</span>
      )}
    </div>
  );
}

/** The own build as it is saved: each component's repository, images and
 *  chart, then the cache. A build of one repository shows no repository. */
function OwnBuildFacts({ build, sources }: { build: ProjectBuild; sources: ProjectConfigSource[] }) {
  const { t } = useReleases();
  const components = componentsOf(build);
  const several = components.length > 1 || components.some((c) => !!c.source);
  const home = homeSource(sources);
  return (
    <div className={styles.stack} data-build-setup-facts>
      {components.map((c, n) => (
        <div key={c.source ?? `home-${n}`} className={several ? styles.buildGroup : styles.stack} data-build-setup-component={c.source || home || n}>
          {several && <b>{t('build_setup_component_of', { source: c.source || home || t('build_setup_home_repo') })}</b>}
          <ul className={styles.rows}>
            {(c.images ?? []).map((i) => {
              const args = Object.entries(i.build_args ?? {});
              return (
                <li key={i.app} className={styles.wrapRow} data-build-setup-image={i.app}>
                  <b>{i.app}</b>
                  <span className={styles.muted}>
                    {t('build_setup_image_line', { name: i.name, dockerfile: i.dockerfile, context: i.context ?? '.' })}
                    {i.target ? ` · ${t('build_setup_target_line', { target: i.target })}` : ''}
                  </span>
                  {args.length > 0 && (
                    <code className={styles.mono}>{args.map(([k, v]) => `${k}=${v}`).join(' ')}</code>
                  )}
                </li>
              );
            })}
          </ul>
          <dl className={styles.facts}>
            <dt>{t('build_setup_chart')}</dt>
            <dd>
              {c.chart ? (
                <code>{c.chart}</code>
              ) : (
                t('build_setup_default_chart_line', {
                  port: c.web?.port ?? 8080,
                  paths: (c.web?.writable_paths ?? []).join(', ') || '—',
                })
              )}
            </dd>
          </dl>
        </div>
      ))}
      <dl className={styles.facts}>
        <dt>{t('build_setup_cache')}</dt>
        <dd>
          {build.cache
            ? t('build_setup_cache_line', { size: build.cache.size ?? '', storage: build.cache.storage_class || t('build_setup_default_class') })
            : t('build_setup_no_cache')}
        </dd>
      </dl>
    </div>
  );
}

/** Every setting of the own build: each component -- a repository of the
 *  project, its images with their build args, its chart or how Studio's
 *  chart runs its image -- then the cache; and filling it all from a
 *  `.json` file of the repository. A project with one repository sees one
 *  component and no repository choice. Fields flow in a grid that wraps to
 *  one column on a phone; nothing scrolls inside. */
function BuildEditor({
  form,
  sources,
  busy,
  onForm,
  onError,
}: {
  form: BuildForm;
  sources: ProjectConfigSource[];
  busy: boolean;
  onForm: (f: BuildForm) => void;
  onError: (message: string | null) => void;
}) {
  const { t, projectId } = useReleases();
  const api = useApi();
  const [path, setPath] = useState(DEFAULT_BUILD_FILE);
  const [reading, setReading] = useState(false);
  const several = sourcePaths(sources).length > 1 || form.more.length > 0 || !!form.source.trim();
  const unused = unusedSources(form, sources);
  const home = homeSource(sources);
  // Images are numbered across the build, as a refusal names them.
  const all = [form, ...form.more];
  const offsets = all.map((_, n) => all.slice(0, n).reduce((sum, c) => sum + c.images.length, 0));

  const fill = async () => {
    setReading(true);
    onError(null);
    try {
      onForm(formOf(await api.projectBuildFile({ projectId, path: path.trim() }).fetch({ staleTime: 0 })));
    } catch (e) {
      onError(isNotFound(e) ? t('build_setup_no_file', { path: path.trim() }) : errText(e));
    } finally {
      setReading(false);
    }
  };
  const setFirst = (c: ComponentForm) => onForm({ ...form, ...c });
  const setMore = (n: number, c: ComponentForm | null) =>
    onForm({ ...form, more: c ? form.more.map((x, k) => (k === n ? c : x)) : form.more.filter((_, k) => k !== n) });

  return (
    <div className={styles.buildForm} data-build-setup-form>
      <div className={styles.buildFields} data-build-setup-file>
        <label className={`${styles.buildField} ${styles.buildFieldWide}`}>
          <span>{t('build_setup_from_file')}</span>
          <span className={styles.buildInline}>
            <Input className={styles.grow} value={path} onChange={(e) => setPath(e.target.value)} aria-label={t('build_setup_file_path')} />
            <Button size="sm" variant="outline" disabled={reading || busy || !path.trim()} onClick={() => void fill()} data-build-setup-fill>
              {t('build_setup_fill')}
            </Button>
          </span>
        </label>
      </div>
      {several ? (
        <fieldset className={styles.buildGroup} data-build-setup-component-form={0}>
          <ComponentEditor component={form} offset={0} sources={sources} home={home} onChange={setFirst} />
        </fieldset>
      ) : (
        <ComponentEditor component={form} offset={0} sources={sources} home={home} onChange={setFirst} />
      )}
      {form.more.map((c, n) => (
        <fieldset key={n} className={styles.buildGroup} data-build-setup-component-form={n + 1}>
          <ComponentEditor
            component={c}
            offset={offsets[n + 1] ?? 0}
            sources={sources}
            home={home}
            onChange={(next) => setMore(n, next)}
            onRemove={() => setMore(n, null)}
          />
        </fieldset>
      ))}
      {unused.length > 0 && (
        <span>
          <Button
            size="sm"
            variant="outline"
            onClick={() => onForm({ ...form, more: [...form.more, emptyComponent(unused[0])] })}
            data-build-setup-add-component
          >
            {t('build_setup_add_component')}
          </Button>
        </span>
      )}
      <label className={styles.row}>
        <Checkbox checked={form.cache} onCheckedChange={(v) => onForm({ ...form, cache: v === true })} data-build-setup-cache />
        <span>{t('build_setup_keep_cache')}</span>
      </label>
      {form.cache && (
        <div className={styles.buildFields}>
          <Field
            label={t('build_setup_cache_size')}
            value={form.cacheSize}
            placeholder="50"
            onChange={(cacheSize) => onForm({ ...form, cacheSize })}
          />
          <Field
            label={t('build_setup_storage_class')}
            value={form.storageClass}
            placeholder={t('build_setup_default_class')}
            onChange={(storageClass) => onForm({ ...form, storageClass })}
          />
        </div>
      )}
    </div>
  );
}

/** One component: its repository (when the project has several), its
 *  images, and its chart or how Studio's default chart runs its image. */
function ComponentEditor({
  component,
  offset,
  sources,
  home,
  onChange,
  onRemove,
}: {
  component: ComponentForm;
  /** How many images come before it: its images are numbered on from there. */
  offset: number;
  sources: ProjectConfigSource[];
  home: string;
  onChange: (c: ComponentForm) => void;
  onRemove?: () => void;
}) {
  const { t } = useReleases();
  const c = component;
  const paths = sourcePaths(sources);
  // The repository it names stays offered even if the project no longer has it.
  const offered = c.source && !paths.some((p) => p.toLowerCase() === c.source.toLowerCase()) ? [...paths, c.source] : paths;
  const setImage = (n: number, patch: Partial<ImageForm>) =>
    onChange({ ...c, images: c.images.map((i, k) => (k === n ? { ...i, ...patch } : i)) });
  return (
    <div className={styles.buildForm} data-build-setup-component={c.source || home}>
      {(paths.length > 1 || onRemove || c.source) && (
        <div className={styles.buildInline}>
          <label className={`${styles.buildField} ${styles.grow}`}>
            <span>{t('build_setup_repository')}</span>
            <NativeSelect
              value={c.source || (onRemove ? '' : home)}
              onChange={(e) => onChange({ ...c, source: !onRemove && e.target.value === home ? '' : e.target.value })}
              aria-label={t('build_setup_repository')}
              data-build-setup-source
            >
              {onRemove && <NativeSelectOption value="">{t('build_setup_pick_repository')}</NativeSelectOption>}
              {!onRemove && !home && <NativeSelectOption value="">{t('build_setup_home_repo')}</NativeSelectOption>}
              {offered.map((p) => (
                <NativeSelectOption key={p} value={p}>
                  {p === home ? t('build_setup_home_repo_named', { source: p }) : p}
                </NativeSelectOption>
              ))}
            </NativeSelect>
          </label>
          {onRemove && (
            <Button size="sm" variant="outline" onClick={onRemove} data-build-setup-remove-component>
              {t('remove')}
            </Button>
          )}
        </div>
      )}
      {c.images.map((i, n) => (
        <fieldset key={n} className={styles.buildGroup} data-build-setup-image-form={offset + n}>
          <legend className={styles.buildLegend}>
            {t('build_setup_image_n', { image: offset + n + 1 })}
            {c.images.length > 1 && (
              <Button size="sm" variant="outline" onClick={() => onChange({ ...c, images: c.images.filter((_, k) => k !== n) })}>
                {t('remove')}
              </Button>
            )}
          </legend>
          <div className={styles.buildFields}>
            <Field label={t('build_setup_name')} value={i.name} placeholder="shop-api" onChange={(name) => setImage(n, { name })} />
            <Field
              label={t('build_setup_dockerfile')}
              value={i.dockerfile}
              placeholder="deploy/Dockerfile"
              onChange={(dockerfile) => setImage(n, { dockerfile })}
            />
            <Field label={t('build_setup_context')} value={i.context} placeholder="." onChange={(context) => setImage(n, { context })} />
            <Field label={t('build_setup_target')} value={i.target} placeholder="runtime" onChange={(target) => setImage(n, { target })} />
            <Field label={t('build_setup_app')} value={i.app} placeholder="backend" onChange={(app) => setImage(n, { app })} />
          </div>
          <div className={styles.buildForm}>
            <span className={styles.muted}>{t('build_setup_args')}</span>
            {i.args.map((a, k) => (
              <div key={k} className={styles.buildArgRow} data-build-arg={k}>
                <Input
                  className={styles.mono}
                  value={a.key}
                  placeholder="APP"
                  aria-label={t('build_setup_arg_name')}
                  onChange={(e) =>
                    setImage(n, { args: i.args.map((x, j) => (j === k ? { ...x, key: e.target.value.toUpperCase() } : x)) })
                  }
                />
                <Input
                  className={styles.mono}
                  value={a.value}
                  aria-label={t('build_setup_arg_value')}
                  onChange={(e) => setImage(n, { args: i.args.map((x, j) => (j === k ? { ...x, value: e.target.value } : x)) })}
                />
                <Button size="sm" variant="outline" onClick={() => setImage(n, { args: i.args.filter((_, j) => j !== k) })}>
                  {t('remove')}
                </Button>
              </div>
            ))}
            <span>
              <Button size="sm" variant="outline" onClick={() => setImage(n, { args: [...i.args, { key: '', value: '' }] })} data-build-arg-add>
                {t('build_setup_arg_add')}
              </Button>
            </span>
          </div>
        </fieldset>
      ))}
      <span>
        <Button size="sm" variant="outline" onClick={() => onChange({ ...c, images: [...c.images, emptyImage()] })} data-build-setup-add-image>
          {t('build_setup_add_image')}
        </Button>
      </span>
      <div className={styles.buildFields}>
        <Field
          label={t('build_setup_chart')}
          value={c.chart}
          placeholder={t('build_setup_chart_placeholder')}
          onChange={(chart) => onChange({ ...c, chart })}
        />
      </div>
      {!c.chart.trim() && (
        <fieldset className={styles.buildGroup} data-build-setup-web>
          <legend className={styles.buildLegend}>{t('build_setup_default_chart')}</legend>
          <div className={styles.buildFields}>
            <Field label={t('build_setup_port')} value={c.web.port} placeholder="8080" onChange={(port) => onChange({ ...c, web: { ...c.web, port } })} />
            <Field
              label={t('build_setup_health_path')}
              value={c.web.healthPath}
              placeholder="/"
              onChange={(healthPath) => onChange({ ...c, web: { ...c.web, healthPath } })}
            />
            <Field
              label={t('build_setup_run_as_user')}
              value={c.web.runAsUser}
              placeholder="10001"
              onChange={(runAsUser) => onChange({ ...c, web: { ...c.web, runAsUser } })}
            />
            <Field
              label={t('build_setup_writable_paths')}
              value={c.web.writablePaths}
              placeholder="/data, /config"
              onChange={(writablePaths) => onChange({ ...c, web: { ...c.web, writablePaths } })}
            />
          </div>
          <label className={styles.row}>
            <Checkbox
              checked={c.web.readOnlyRoot}
              onCheckedChange={(v) => onChange({ ...c, web: { ...c.web, readOnlyRoot: v === true } })}
              data-build-setup-readonly
            />
            <span>{t('build_setup_read_only_root')}</span>
          </label>
        </fieldset>
      )}
    </div>
  );
}

function Field({
  label,
  value,
  placeholder,
  onChange,
}: {
  label: string;
  value: string;
  placeholder?: string;
  onChange: (value: string) => void;
}) {
  return (
    <label className={styles.buildField}>
      <span>{label}</span>
      <Input value={value} placeholder={placeholder} onChange={(e) => onChange(e.target.value)} />
    </label>
  );
}
