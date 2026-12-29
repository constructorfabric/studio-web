/**
 * Project › Spec graph, the Spec graph kit's screen: the project's spec
 * findings from the kit's gear (studio-spec-graph), by document.
 *
 * **Findings** reads the project's branch as it is now (a check, seconds): the deterministic rules,
 * and what a model found in the last run, while the passages it cites read the same. Those that do
 * not are out of date: kept aside, a click away.
 * Each finding is confirmed or dismissed: Application model's decision table keeps
 * the decision. A confirmed one stays in the list and says so; a dismissed one leaves checks and
 * reviews, and is kept in a list of its own with its reason, to be restored. A project
 * that is not set up gets a form for the documents to read.
 */

import React, { useCallback, useEffect, useRef, useState } from 'react';
import type { ChildMfeBridge } from '@gears-frontx/react';
import {
  apiRegistry,
  useSharedProperty,
  FRONTX_SHARED_PROPERTY_THEME,
} from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Skeleton } from '@gears-frontx/ui-kit';
import {
  ModelKeyPicker,
  keyToSend,
  openProfileModelKeys,
  useModelKeys,
} from '@constructor-studio/assistant-shared';
import { STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT, refusalText, useScreenAvailability } from '@constructor-studio/mfe-shared';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { DocumentFindings, Finding, Ontology, SpecGraphProject } from '../../api/types';
import { counts, decide, documentsInOrder, grouped, onlyRules, ruleCounts } from '../../model/findings';
import { findingNode } from '../../model/graph';
import { byOf, findingKey } from '../../model/scene';
import { familyColour, familyOf } from '../../model/picture';
import { documentsOf, invalid, scopeOf, TRACE_MODES, type Documents } from '../../model/scope';
import { useSpecGraphTranslations } from '../../i18n';
import { BuildChoice, GraphStatus, startBuild } from './GraphStatus';
import { findingActions } from './decisions';
import { GraphView } from './GraphView';
import { OntologyView } from './OntologyView';
import { QualityView } from './QualityView';
import { FindingGroup, FindingRow } from './FindingCard';
import { ProfilePanel } from './ProfilePanel';
import { PullsView } from './PullsView';
import styles from './SpecGraphScreen.module.css';

const DARK_HOST_THEMES = ['dark', 'dracula', 'dracula-large'];

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];
type View = 'findings' | 'pulls' | 'graph' | 'ontology' | 'quality';

/**
 * The domain type the Pull requests view shows (`sectionNeeds` in mfe.json):
 * project-git's `pull-request` (ADR-0071 §5). Without it the view is not
 * offered; the rest of the screen does not need it.
 */
export const PULL_REQUEST_TYPE = 'gts.cf.studio.domain.pull_request.v1~';

/** One reading of the project, for one ask. */
interface Reading {
  asked: number;
  docs: DocumentFindings[] | null;
  revision?: string;
  dismissed: DocumentFindings[];
  outdated: DocumentFindings[];
  /** The findings the graph does not hold yet, by id. */
  fresh: ReadonlySet<string>;
}

/** How many of these findings the rules or a model found; undefined while they are not read. */
const foundBy = (by: ReturnType<typeof byOf>, docs?: DocumentFindings[] | null) =>
  docs?.flatMap((d) => d.findings).filter((f) => byOf(f) === by).length;

// The gear's own sentence (a 503 names what to configure), not the transport's status line.
const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));

function useTheme(bridge: ChildMfeBridge): string {
  const read = () => {
    const v = bridge.getProperty(FRONTX_SHARED_PROPERTY_THEME)?.value;
    return typeof v === 'string' ? v : 'default';
  };
  const [value, setValue] = useState(read);
  useEffect(
    () =>
      bridge.subscribeToProperty(FRONTX_SHARED_PROPERTY_THEME, (p) => {
        if (typeof p.value === 'string') setValue(p.value);
      }),
    [bridge]
  );
  return value;
}

export const SpecGraphScreen: React.FC<{ bridge: ChildMfeBridge }> = ({ bridge }) => {
  const theme = useTheme(bridge);
  const { t, loading } = useSpecGraphTranslations();
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const projectId = typeof project === 'string' && project ? project : null;

  return (
    <div className={styles.screen} data-theme={DARK_HOST_THEMES.includes(theme) ? 'dark' : 'light'}>
      {loading ? (
        <Skeleton className={styles.skeleton} />
      ) : !projectId ? (
        <p className={styles.muted}>{t('no_project')}</p>
      ) : (
        // Keyed by the project: another project is another read, from nothing.
        <ProjectSpecGraph key={projectId} projectId={projectId} bridge={bridge} t={t} />
      )}
    </div>
  );
};

const ProjectSpecGraph: React.FC<{ projectId: string; bridge: ChildMfeBridge; t: Text }> = ({ projectId, bridge, t }) => {
  // The key the runs with a model ask on: the person's first unless they choose another.
  const keys = useModelKeys();
  const [chosenKey, setChosenKey] = useState<string | null>(null);
  const modelKey = keys ? keyToSend(keys, chosenKey) : undefined;
  const keyPicker = (
    <ModelKeyPicker keys={keys} value={chosenKey} onChange={setChosenKey} onAddKey={() => openProfileModelKeys(bridge)} />
  );
  const api = apiRegistry.getService(SpecGraphApiService);
  const [setup, setSetup] = useState<SpecGraphProject | null>(null);
  const [chosen, choose] = useState<View>('findings');
  // Settings: the set-up form over a registered project (documents, trace mode)
  const [editing, setEditing] = useState(false);
  // the findings views' filter: chosen rules, gates and finders (none chosen: every finding); a new view starts unfiltered
  const [rules, setRules] = useState<Set<string>>(() => new Set());
  const [gates, setGates] = useState<Set<string>>(() => new Set());
  const [finders, setFinders] = useState<Set<string>>(() => new Set());
  const setView = (v: View) => {
    choose(v);
    setRules(new Set());
    setGates(new Set());
    setFinders(new Set());
  };
  // Unknown counts as installed, as on Tests.
  const pullsShown = useScreenAvailability().type(PULL_REQUEST_TYPE);
  const view: View = chosen === 'pulls' && !pullsShown ? 'findings' : chosen;
  // What Graph opens on: a finding, when it was opened from one, and the place it is in.
  const [graphStart, setGraphStart] = useState<{ key: string; at: string | null } | null>(null);
  const [showDismissed, setShowDismissed] = useState(false);
  const [showOutdated, setShowOutdated] = useState(false);
  // Each read is numbered: "Read again" asks for the next one.
  const [asked, setAsked] = useState(0);
  const [result, setResult] = useState<Reading | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The graph's ontology with the project's counts: how many nodes it holds, read again after a run.
  const [ontology, setOntology] = useState<Ontology | null>(null);
  const [ontologyError, setOntologyError] = useState<string | null>(null);
  // reads the ontology again alone (a retry), without remounting the views keyed on graphRead
  const [ontologyRead, setOntologyRead] = useState(0);
  // a build asked with the setup that did not start (the setup itself was saved)
  const [buildError, setBuildError] = useState<string | null>(null);
  const [graphRead, setGraphRead] = useState(0);
  // a finished run changes the graph and the findings both: these are read again too
  const graphChanged = useCallback(() => {
    setGraphRead((n) => n + 1);
    setAsked((n) => n + 1);
  }, []);
  const nodes = ontology?.counts ? Object.values(ontology.counts).reduce((a, b) => a + b, 0) : null;

  useEffect(() => {
    if (!setup?.registered) return undefined;
    let live = true;
    api
      .ontology({ projectId })
      .fetch({ staleTime: 0 })
      .then((r) => {
        if (!live) return;
        setOntology(r.answer);
        setOntologyError(null);
      })
      .catch((e: unknown) => {
        if (!live) return;
        setOntology(null);
        setOntologyError(message(e));
      });
    return () => {
      live = false;
    };
  }, [api, projectId, setup?.registered, graphRead, ontologyRead]);

  useEffect(() => {
    let live = true;
    api
      .project({ projectId })
      .fetch({ staleTime: 0 })
      .then((p) => live && setSetup(p))
      .catch((e: unknown) => live && setError(message(e)));
    return () => {
      live = false;
    };
  }, [api, projectId]);

  useEffect(() => {
    if (!setup?.registered || view !== 'findings') return undefined;
    let live = true;
    const reading: Promise<Reading> = api
      .check(projectId)
      .fetch({})
      .then((c) => ({
        asked,
        docs: c.documents,
        revision: c.revision,
        dismissed: c.dismissed_documents ?? [],
        outdated: c.outdated_documents ?? [],
        fresh: new Set(c.not_in_graph),
      }));
    reading
      .then((r) => {
        if (!live) return;
        setResult(r);
        setError(null);
      })
      .catch((e: unknown) => {
        if (!live) return;
        setResult({ asked, docs: null, dismissed: [], outdated: [], fresh: new Set() });
        setError(message(e));
      });
    return () => {
      live = false;
    };
  }, [api, projectId, setup?.registered, view, asked]);

  const findingsView = view === 'findings';
  const busy = !!setup?.registered && findingsView && result?.asked !== asked;
  const current = findingsView ? result : null;
  const docs = current?.docs ?? null;

  // a failed decision is the row's to say (it keeps its buttons): it is not caught here
  const actions = findingActions(api, projectId, (id, to) =>
    // Shown at once; the next read says what holds.
    setResult((r) => {
      if (!r?.docs) return r;
      const now = decide({ open: r.docs, dismissed: r.dismissed }, id, to);
      return { ...r, docs: now.open, dismissed: now.dismissed };
    }),
  );

  if (!setup) {
    return error ? <p className={styles.error}>{error}</p> : <Skeleton className={styles.skeleton} />;
  }
  if (!setup.registered) {
    return (
      <SetupForm
        modelKey={modelKey}
        keyPicker={keyPicker}
        projectId={projectId}
        t={t}
        proposed={setup.proposed_scope}
        onDone={(p, e) => {
          setSetup(p);
          setBuildError(e ?? null);
        }}
      />
    );
  }
  if (editing) {
    return (
      <SetupForm
        modelKey={modelKey}
        keyPicker={keyPicker}
        projectId={projectId}
        scope={setup.project?.scope}
        t={t}
        // the run bar was away while Settings was open: a run may have ended meanwhile, read again
        onCancel={() => {
          setEditing(false);
          graphChanged();
        }}
        onDone={(p, e) => {
          setSetup(p);
          setBuildError(e ?? null);
          setEditing(false);
          graphChanged();
        }}
      />
    );
  }
  const trace = setup.project?.trace;

  const all = docs ? documentsInOrder(docs) : [];
  const shown = onlyRules(all, rules, gates, finders);
  const flip = (set: Set<string>, key: string) => {
    const next = new Set(set);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    return next;
  };
  const n = counts(shown);
  const dismissed = documentsInOrder(current?.dismissed ?? []);
  const gone = counts(dismissed).total;
  const outdated = documentsInOrder(current?.outdated ?? []);
  const stale = counts(outdated).total;
  // on the graph only once it is built: before, there is nothing to open on
  const show = nodes
    ? (f: Finding, path: string | null) => {
        setGraphStart({ key: findingKey(f.id), at: findingNode(path, f) });
        setView('graph');
      }
    : undefined;
  return (
    <>
      <header className={styles.header}>
        <h1 className={styles.title}>{t('title')}</h1>
        <div className={styles.chips}>
          {setup.project?.repository && (
            <Badge variant="outline">
              {setup.project.repository.ref}
              {current?.revision ? ` @ ${current.revision.slice(0, 12)}` : ''}
            </Badge>
          )}
          {docs && <Badge variant={n.blocking ? 'destructive' : 'secondary'}>{t(n.blocking === 1 ? 'blocking_one' : 'blocking_many', { count: n.blocking })}</Badge>}
          {docs && <Badge variant="secondary">{t(n.total === 1 ? 'findings_one' : 'findings_many', { count: n.total })}</Badge>}
          {trace && (
            <Badge
              variant="outline"
              title={`${trace.why}${trace.share != null ? ` (${Math.round(trace.share * 100)}%)` : ''}`}
            >
              {t('trace_chip', {
                mode: t(`trace_${trace.mode}`),
                how: trace.asked === 'auto' ? t('trace_auto_short') : t('trace_set_short'),
              })}
            </Badge>
          )}
          {stale > 0 && (
            <Button
              size="sm"
              variant="outline"
              aria-expanded={showOutdated}
              title={t('judged_stale_hint')}
              onClick={() => setShowOutdated((v) => !v)}
            >
              {t('judged_stale', { count: stale })} {showOutdated ? '▾' : '▸'}
            </Button>
          )}
          {gone > 0 && (
            <Button
              size="sm"
              variant="outline"
              aria-expanded={showDismissed}
              title={t('dismissed_open')}
              onClick={() => setShowDismissed((v) => !v)}
            >
              {t(gone === 1 ? 'dismissed_one' : 'dismissed_many', { count: gone })} {showDismissed ? '▾' : '▸'}
            </Button>
          )}
        </div>
        <div className={styles.actions}>
          <Button variant={findingsView ? undefined : 'outline'} onClick={() => setView('findings')}>
            {t('view_findings')}
          </Button>
          {pullsShown && (
            <Button variant={view === 'pulls' ? undefined : 'outline'} onClick={() => setView('pulls')}>
              {t('view_pulls')}
            </Button>
          )}
          <Button variant={view === 'graph' ? undefined : 'outline'}
            onClick={() => {
              setGraphStart(null);
              setView('graph');
            }}
          >
            {t('view_graph')}
          </Button>
          <Button variant={view === 'ontology' ? undefined : 'outline'} onClick={() => setView('ontology')}>
            {t('view_ontology')}
          </Button>
          <Button variant={view === 'quality' ? undefined : 'outline'} onClick={() => setView('quality')}>
            {t('view_quality')}
          </Button>
          <Button variant="outline" disabled={busy || !findingsView} onClick={() => setAsked((n) => n + 1)}>
            {busy ? t('reading') : t('refresh')}
          </Button>
          <Button variant="ghost" onClick={() => setEditing(true)}>
            {t('settings')}
          </Button>
        </div>
      </header>
      {buildError && <p className={styles.error}>{buildError}</p>}
      <GraphStatus
        projectId={projectId}
        nodes={nodes}
        head={result?.revision}
        onChanged={graphChanged}
        modelKey={modelKey}
        keyPicker={keyPicker}
        compact={!findingsView}
        // as last read, beside the other views too
        dismissed={foundBy('model', result?.dismissed)}
        byRules={foundBy('rules', result?.docs)}
        byModel={foundBy('model', result?.docs)}
        t={t}
      />
      {view === 'pulls' && keyPicker}
      {/* the graph view has its own hint */}
      {view !== 'graph' && (
        <p className={styles.muted}>
          {findingsView
            ? t('findings_hint')
            : view === 'pulls'
              ? t('pulls_hint')
              : view === 'ontology'
                ? t('ontology_hint')
                : view === 'quality'
                  ? t('quality_hint')
                  : null}
        </p>
      )}
      {view === 'pulls' && (
        <PullsView
          projectId={projectId}
          repository={setup.repository ?? null}
          defaultBase={setup.project?.repository?.ref ?? 'main'}
          modelKey={modelKey}
          t={t}
        />
      )}
      {view === 'graph' && (
        <GraphView
          key={`${graphStart?.key ?? ''}|${graphRead}`}
          projectId={projectId}
          start={graphStart?.key ?? null}
          startAt={graphStart?.at}
          counts={ontology?.counts ?? null}
          countsError={ontologyError}
          onRetryCounts={() => setOntologyRead((n) => n + 1)}
          t={t}
        />
      )}
      {view === 'ontology' &&
        (ontology ? (
          <OntologyView ontology={ontology} t={t} />
        ) : ontologyError ? (
          <div className={styles.rowActions}>
            <p className={styles.error}>{ontologyError}</p>
            <Button size="sm" variant="outline" onClick={() => setOntologyRead((n) => n + 1)}>
              {t('refresh')}
            </Button>
          </div>
        ) : (
          <Skeleton className={styles.skeleton} />
        ))}
      {view === 'quality' && <QualityView key={graphRead} projectId={projectId} t={t} />}
      {error && <p className={styles.error}>{error}</p>}
      {findingsView && busy && !docs && <Skeleton className={styles.skeleton} />}
      {findingsView && showDismissed && gone > 0 && (
        <Card className={styles.document}>
          <CardHeader>
            <CardTitle>{t('dismissed_title')}</CardTitle>
          </CardHeader>
          <CardContent className={styles.list}>
            <p className={styles.muted}>{t('dismissed_hint')}</p>
            {dismissed.flatMap((d) =>
              d.findings.map((f) => (
                <FindingRow key={f.id} path={d.path} finding={f} t={t} {...actions} />
              )),
            )}
          </CardContent>
        </Card>
      )}
      {showOutdated && stale > 0 && (
        <Card className={styles.document}>
          <CardHeader>
            <CardTitle>{t('outdated_title')}</CardTitle>
          </CardHeader>
          <CardContent className={styles.list}>
            <p className={styles.muted}>{t('judged_stale_hint')}</p>
            {outdated.flatMap((d) =>
              d.findings.map((f) => (
                <FindingRow key={f.id} path={d.path} finding={f} t={t} onShow={show} />
              )),
            )}
          </CardContent>
        </Card>
      )}
      {findingsView && all.length > 0 && (
        <div className={styles.legend} role="group" aria-label={t('filter_rules')}>
          {(['block', 'advise'] as const).map((g) => (
            <button
              key={g}
              type="button"
              className={styles.typeSwitch}
              aria-pressed={gates.has(g)}
              onClick={() => setGates((s) => flip(s, g))}
            >
              <span className={gates.has(g) ? styles.chosen : undefined}>{g === 'block' ? t('gate_block') : t('gate_advise')}</span>
            </button>
          ))}
          {(['rules', 'model'] as const).map((by) => (
            <button
              key={by}
              type="button"
              className={styles.typeSwitch}
              aria-pressed={finders.has(by)}
              onClick={() => setFinders((s) => flip(s, by))}
            >
              <span className={finders.has(by) ? styles.chosen : undefined}>{t(`found_by_${by}`)}</span>
              <span className={styles.muted}>({foundBy(by, all)})</span>
            </button>
          ))}
          {ruleCounts(all).map((r) => (
            <button
              key={r.rule}
              type="button"
              className={styles.typeSwitch}
              aria-pressed={rules.has(r.rule)}
              onClick={() => setRules((s) => flip(s, r.rule))}
            >
              <span
                className={styles.swatch}
                style={
                  rules.has(r.rule) || !rules.size
                    ? { background: familyColour(familyOf(r.rule)), borderColor: familyColour(familyOf(r.rule)) }
                    : { borderColor: familyColour(familyOf(r.rule)) }
                }
                aria-hidden
              />
              <code className={rules.has(r.rule) ? styles.chosen : undefined}>{r.rule}</code>
              <span className={styles.muted}>({r.count})</span>
            </button>
          ))}
          {(rules.size > 0 || gates.size > 0 || finders.size > 0) && (
            <button
              type="button"
              className={styles.typeSwitch}
              onClick={() => {
                setRules(new Set());
                setGates(new Set());
                setFinders(new Set());
              }}
            >
              {t('filter_all')}
            </button>
          )}
        </div>
      )}
      {findingsView && docs && shown.length === 0 && <p className={styles.muted}>{t('nothing')}</p>}
      {(findingsView ? grouped(shown) : []).map((d) => (
        <Card key={d.path ?? '(corpus)'} className={styles.document}>
          <CardHeader>
            <CardTitle className={styles.path}>{d.path ?? t('corpus')}</CardTitle>
          </CardHeader>
          <CardContent className={styles.list}>
            {/* one cause in one place is one row; it opens to its findings */}
            {d.rows.map((row) =>
              row.items.length === 1 ? (
                <FindingRow
                  key={row.key}
                  path={row.items[0].path}
                  finding={row.items[0].finding}
                  t={t}
                  {...actions}
                  onShow={show}
                  fresh={current?.fresh}
                />
              ) : (
                <FindingGroup
                  key={row.key}
                  path={d.path}
                  items={row.items}
                  t={t}
                  {...actions}
                  onShow={show}
                  fresh={current?.fresh}
                />
              ),
            )}
          </CardContent>
        </Card>
      ))}
    </>
  );
};

/** The scope the backend proposes when the repository has no CyPilot registry. */
const DEFAULT_SCOPE = '--docs-root docs --name docs .';

const SetupForm: React.FC<{
  projectId: string;
  /** A registered project's scope: the form edits it (Settings); absent: a first set-up. */
  scope?: string;
  /** The key a build with a model asks on, and its choice. */
  modelKey?: string;
  keyPicker: React.ReactNode;
  t: Text;
  /** A first set-up: the scope the repository's CyPilot registry proposes, else the backend's default. */
  proposed?: string;
  /** The setup is saved; `buildError` when the build asked with it did not start. */
  onDone: (p: SpecGraphProject, buildError?: string) => void;
  onCancel?: () => void;
}> = ({ projectId, scope, modelKey, keyPicker, t, proposed, onDone, onCancel }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const editing = scope !== undefined;
  const offered = !editing && !!proposed?.trim() ? proposed.trim() : undefined;
  const [docs, setDocs] = useState<Documents>(documentsOf(scope ?? offered));
  // a name the registry gives is kept; the default's `docs` gives way to the first source's name
  const [named, setNamed] = useState(editing || (!!offered && offered !== DEFAULT_SCOPE));
  // read by the default name's late answer: a name the person typed meanwhile stays
  const namedRef = useRef(named);
  // a changed trace mode reshapes the graph (none drops the CPT layer): build again by default
  const [buildNow, setBuildNow] = useState(!editing);
  const [model, setModel] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The label defaults to the first source's name (the repository the graph reads).
  useEffect(() => {
    let live = true;
    api
      .sources({ projectId })
      .fetch({ staleTime: 0 })
      .then((r) => {
        const name = r.items?.find((s) => s.name && s.name !== '_root')?.name;
        if (live && name && !namedRef.current) setDocs((d) => ({ ...d, name }));
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [api, projectId]);
  const why = invalid(docs);
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (why) return;
    setBusy(true);
    setError(null);
    try {
      const done = await api.setup(projectId).fetch({ scope: scopeOf(docs) });
      // the setup holds whatever the build does: a build that did not start is said beside the bar
      let buildError: string | undefined;
      if (buildNow) await startBuild(api, projectId, model, modelKey).catch((err: unknown) => (buildError = message(err)));
      onDone(done, buildError);
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  };
  const set = (patch: Partial<Documents>) => setDocs((d) => ({ ...d, ...patch }));
  return (
    <Card className={styles.document}>
      <CardHeader>
        <CardTitle>{editing ? t('settings_title') : t('setup_title')}</CardTitle>
      </CardHeader>
      <CardContent>
        <p className={styles.muted}>{editing ? t('settings_hint') : t('setup_hint')}</p>
        <form className={styles.setupForm} onSubmit={(e) => void submit(e)}>
          <fieldset className={styles.traceModes}>
            <legend className={styles.label}>{t('setup_layout')}</legend>
            <label className={styles.radio}>
              <input type="radio" name="layout" checked={docs.layout === 'docs'} onChange={() => set({ layout: 'docs' })} />
              {t('setup_layout_docs')}
            </label>
            <label className={styles.radio}>
              <input type="radio" name="layout" checked={docs.layout === 'gears'} onChange={() => set({ layout: 'gears' })} />
              {t('setup_layout_gears')}
            </label>
          </fieldset>
          {docs.layout === 'docs' ? (
            <div className={styles.fields}>
              <label className={styles.label}>
                {t('setup_root')}
                <input className={styles.input} value={docs.root} onChange={(e) => set({ root: e.target.value })} />
              </label>
              <label className={styles.label}>
                {t('setup_name')}
                <input
                  className={styles.input}
                  value={docs.name}
                  onChange={(e) => {
                    namedRef.current = true;
                    setNamed(true);
                    set({ name: e.target.value });
                  }}
                />
                <span className={styles.muted}>{t('setup_name_hint')}</span>
              </label>
            </div>
          ) : (
            <label className={styles.label}>
              {t('setup_gears')}
              <textarea
                className={styles.input}
                rows={4}
                value={docs.gears}
                placeholder={'gears/file-storage\ngears/system/oagw'}
                onChange={(e) => set({ gears: e.target.value })}
              />
              <span className={styles.muted}>{t('setup_gears_hint')}</span>
            </label>
          )}
          <fieldset className={styles.traceModes}>
            <legend className={styles.label}>{t('trace_legend')}</legend>
            {TRACE_MODES.map((m) => (
              <label key={m} className={styles.radio}>
                <input
                  type="radio"
                  name="trace"
                  checked={(docs.trace ?? 'auto') === m}
                  onChange={() => {
                    set({ trace: m });
                    if (editing) setBuildNow(true);
                  }}
                />
                <span>
                  <strong>{t(`trace_${m}`)}</strong> <span className={styles.muted}>{t(`trace_${m}_hint`)}</span>
                </span>
              </label>
            ))}
          </fieldset>
          {editing && <ProfilePanel projectId={projectId} t={t} onChanged={() => setBuildNow(true)} />}
          <p className={styles.muted}>
            {t('setup_scope_preview')} <code>{why ? t(why) : scopeOf(docs)}</code>
          </p>
          <div className={styles.buildNow}>
            <label className={styles.radio}>
              <input type="checkbox" checked={buildNow} onChange={(e) => setBuildNow(e.target.checked)} />
              {t('setup_build')}
            </label>
            {buildNow && <BuildChoice model={model} onModel={setModel} t={t} />}
            {buildNow && model && keyPicker}
          </div>
          <div className={styles.rowActions}>
            <Button type="submit" disabled={busy || !!why}>
              {busy ? t('reading') : editing ? t('settings_save') : t('setup_submit')}
            </Button>
            {onCancel && (
              <Button type="button" variant="ghost" onClick={onCancel}>
                {t('settings_cancel')}
              </Button>
            )}
          </div>
        </form>
        {error && <p className={styles.error}>{error}</p>}
      </CardContent>
    </Card>
  );
};
