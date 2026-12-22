/**
 * Project › Issues — the Issues kit (ADR-0068 §7, ADR-0069 §5), the
 * prototype's Issues tab carried over (`SpecModelTab only="issues"` and
 * `ResolveView`, spec-model-tab.tsx and domain-model-screens.tsx at
 * 00828880): everything to decide about the project in one table — what stops
 * a build, what to look at, how the documentation could be better, what was
 * decided — with a verdict line over it and the model's build in the header.
 *
 * The queue, its groups and the actions each row offers come from the server
 * (`GET /project-domain-model/issues`), and so does whether anything stops a build
 * (`GET /project-domain-model/readiness`), and so do the documentation's thin
 * places with the change each proposes (`GET /project-domain-model/doc-quality`,
 * over the facts members did not reject); the prototype computed all three in
 * the browser. A row whose entity was saved on this screen is hidden until a
 * build reads the document again.
 */

import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ChildMfeBridge } from '@gears-frontx/react';
import {
  apiRegistry,
  useSharedProperty,
  FRONTX_SCREEN_DOMAIN,
  FRONTX_SHARED_PROPERTY_THEME,
} from '@gears-frontx/react';
import { Badge, Button } from '@gears-frontx/ui-kit';
import {
  freshness,
  kitAbsent,
  sendToHost,
  STUDIO_ACTION_ARTIFACT_OPEN,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  STUDIO_SHARED_PROPERTY_CONTEXT_WORKSPACE,
  useOrganization,
  usePollWhileVisible,
  type KitAbsence,
} from '@constructor-studio/mfe-shared';
import {
  isNoKeyRefusal,
  keyToSend,
  ModelKeyPicker,
  openProfileModelKeys,
  useModelKeys,
} from '@constructor-studio/assistant-shared';
import { GridFailed } from '@constructor-studio/mfe-shared/grid';
import { KitAbsentState, PageEmpty, PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { IssuesApiService } from '../../api/IssuesApiService';
import type {
  DocQualityRow,
  NewIssue,
  SpecModelEntityEdit,
  SpecModelIssueRow,
  SpecModelIssueRowList,
  SpecModelReadiness,
  ServedSpecModel,
} from '../../api/types';
import { estimateLabel, etaLabel, readFraction, tokensLabel, type SpecModelBuildEstimate } from '../../model/build-eta';
import { issueRows, withoutSaved, type IssueRow } from '../../model/issue-rows';
import { pruneSaved, withSaved, type SavedEdit } from '../../model/saved-entities';
import { buildLine, unreadNote } from '../../model/spec-model';
import { useIssuesTranslations } from '../../i18n';
import type { Text } from './IssueItems';
import { IssuesGrid } from './IssuesGrid';
import styles from './IssuesScreen.module.css';

const DARK_HOST_THEMES = ['dark', 'dracula', 'dracula-large'];
const POLL_MS = 3000;

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

type Person = { name: string; login: string };

/** The project and workspace in scope, from the shell's shared properties. */
function useScope(): { projectId: string | null; workspaceId: string | null } {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const workspace = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_WORKSPACE) as { id?: string } | null;
  return {
    projectId: typeof project === 'string' && project ? project : null,
    workspaceId: workspace && typeof workspace.id === 'string' ? workspace.id : null,
  };
}

export const IssuesScreen: React.FC<{ bridge: ChildMfeBridge }> = ({ bridge }) => {
  const theme = useSharedProperty(FRONTX_SHARED_PROPERTY_THEME);
  const { t, loading } = useIssuesTranslations();
  const { projectId, workspaceId } = useScope();
  const { org } = useOrganization();

  return (
    <div
      className={styles.screen}
      data-theme={typeof theme === 'string' && DARK_HOST_THEMES.includes(theme) ? 'dark' : 'light'}
    >
      {loading ? (
        <ProjectPage title={null} busy>
          <PageLoading />
        </ProjectPage>
      ) : !projectId ? (
        <ProjectPage title={t('title')}>
          <PageEmpty title={t('no_project')} />
        </ProjectPage>
      ) : (
        // Keyed by the scope: another project is another read, from nothing.
        <ProjectIssues
          key={`${projectId}:${workspaceId ?? ''}`}
          projectId={projectId}
          orgId={org?.id ?? null}
          t={t}
          onAddKey={() => openProfileModelKeys(bridge)}
          onOpenFile={(path) =>
            sendToHost(bridge, {
              type: STUDIO_ACTION_ARTIFACT_OPEN,
              target: FRONTX_SCREEN_DOMAIN,
              payload: { projectId, artifactId: path, repository: '', path, kind: 'file' },
            })
          }
        />
      )}
    </div>
  );
};

IssuesScreen.displayName = 'IssuesScreen';

interface Read {
  model: ServedSpecModel;
  queue: SpecModelIssueRowList;
  readiness: SpecModelReadiness;
  /** The documentation's thin places; empty from a backend before the route. */
  better: DocQualityRow[];
}

/** A backend from before the doc-quality route answers 404: the queue still shows. */
const noRows = { items: [] as DocQualityRow[], total: 0, by_kind: {} };

function ProjectIssues({
  projectId,
  orgId,
  t,
  onOpenFile,
  onAddKey,
}: {
  projectId: string;
  orgId: string | null;
  t: Text;
  onOpenFile: (path: string) => void;
  /** Profile › Model keys, where a person without a key adds one. */
  onAddKey: () => void;
}) {
  const api = useMemo(() => apiRegistry.getService(IssuesApiService), []);
  const [read, setRead] = useState<Read | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The queue is the domain-model kit's (studio-documents): a gear that refuses it
  // with KIT_NOT_INSTALLED says the kit is not here, which is no failure.
  const [absent, setAbsent] = useState<KitAbsence | null>(null);
  /** Entities saved this visit: their rows stay hidden until a build reads them. */
  const [saved, setSaved] = useState<SavedEdit[]>([]);
  const [estimate, setEstimate] = useState<SpecModelBuildEstimate | null>(null);
  const [starting, setStarting] = useState(false);
  /** The keys a build may run on, and the one the person picked (`null`: the first). */
  const modelKeys = useModelKeys();
  const [chosenKey, setChosenKey] = useState<string | null>(null);
  const [people, setPeople] = useState<Person[]>([]);
  /** When the screen last read: the build's ETA is counted from it, never from render. */
  const [now, setNow] = useState(0);

  /** `fresh`: the model asked again rather than shared a few seconds old (after a write, once a build ended). */
  const load = useCallback(async (fresh = false) => {
    try {
      const [model, queue, readiness, better] = await Promise.all([
        api.model({ projectId }).fetch(freshness(fresh)),
        api.issues(projectId),
        api.readiness({ projectId }).fetch({ staleTime: 0 }),
        api.docQuality(projectId).catch(() => noRows),
      ]);
      setRead({ model, queue, readiness, better: better.items });
      setSaved((s) => pruneSaved(s, model.build));
      setNow(Date.now());
      setError(null);
      setAbsent(null);
    } catch (e) {
      const why = kitAbsent(e);
      setAbsent(why);
      setError(why ? null : message(e));
    }
  }, [api, projectId]);

  // The first read starts after the effect: every state it sets comes from its answers.
  useEffect(() => {
    void Promise.resolve().then(() => load());
  }, [load]);

  // While a build runs, ask where it stands until it stops: the build is in
  // the backend's process, and nothing pushes its progress. Only the build
  // (`GET …/build`) — not the model, the queue, the readiness and the
  // documentation's thin places, each a read of the model store — and all of
  // them once, when it stops. A backend before the build route answers 404:
  // everything is read, as before.
  const running = read?.model.build.running ?? false;
  // One end-of-build read at a time: `running` stays true until it lands,
  // and a tick meanwhile would start another.
  const ending = useRef(false);
  const readAfterBuild = useCallback(() => {
    if (ending.current) return;
    ending.current = true;
    void load(true).finally(() => {
      ending.current = false;
    });
  }, [load]);
  const pollBuild = useCallback(() => {
    if (ending.current) return;
    api
      .buildState({ projectId })
      .fetch({ staleTime: 0 })
      .then(
        (build) => {
          if (!build.running) {
            readAfterBuild();
            return;
          }
          setRead((r) => (r ? { ...r, model: { ...r.model, build } } : r));
          setNow(Date.now());
        },
        () => readAfterBuild()
      );
  }, [api, projectId, readAfterBuild]);
  // Not while the tab is hidden: shown again, it reads at once.
  usePollWhileVisible(pollBuild, POLL_MS, running);

  // What the next build would read and how long it should take, read again
  // whenever a build stops — then fresh, the build having changed it. An
  // older backend answers 404: no estimate shown.
  const wasRunning = useRef(false);
  useEffect(() => {
    if (running) {
      wasRunning.current = true;
      return;
    }
    let live = true;
    // Fresh only right after a build stopped, not on a project switch.
    const fresh = wasRunning.current;
    wasRunning.current = false;
    api
      .buildEstimate({ projectId })
      .fetch(freshness(fresh))
      .then((e) => live && setEstimate(e))
      .catch(() => live && setEstimate(null));
    return () => {
      live = false;
    };
  }, [api, projectId, running]);

  // Who an issue can go to: the organization's members with a GitHub login
  // among their confirmed or claimed accounts.
  useEffect(() => {
    if (!orgId) return;
    let live = true;
    api
      .orgMembers(orgId)
      .then((members) =>
        members.map((m) => {
          const gh = (m.aliases ?? []).find((a) => a.kind === 'github' && a.confidence !== 'suggested');
          return gh ? { name: m.display_name || m.email || gh.external_id, login: gh.external_id } : null;
        })
      )
      .then((list) => live && setPeople(list.filter((p): p is Person => !!p)))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [api, orgId]);

  const startBuild = async () => {
    setStarting(true);
    try {
      const key = modelKeys ? keyToSend(modelKeys, chosenKey) : undefined;
      await api.startBuild.fetch(key ? { project_id: projectId, key } : { project_id: projectId });
      await load(true);
    } catch (e) {
      setError(message(e));
    } finally {
      setStarting(false);
    }
  };

  /** The rows and the verdict again: a decision or an opened issue changes them on the server. */
  const reloadQueue = async () => {
    const [queue, readiness, better] = await Promise.all([
      api.issues(projectId),
      api.readiness({ projectId }).fetch({ staleTime: 0 }),
      api.docQuality(projectId).catch(() => noRows),
    ]);
    setRead((r) => (r ? { ...r, queue, readiness, better: better.items } : r));
  };

  const decide = async (item: SpecModelIssueRow, decision: 'confirmed' | 'dismissed') => {
    if (!item.fingerprint) return;
    try {
      await api.decideFinding(item.fingerprint).fetch({ project_id: projectId, decision });
      await reloadQueue();
    } catch (e) {
      setError(message(e));
    }
  };

  const saveEntity = async (edit: SpecModelEntityEdit) => {
    const write = await api.saveEntity(projectId).fetch(edit);
    setSaved((s) => withSaved(s, { edit, write, at: Date.now() }));
    return write;
  };

  const sameThing = async (alias: string, of: string) => {
    try {
      await api.decideGlossaryEntry.fetch({ project_id: projectId, key: alias, name: null, alias_of: of });
      await reloadQueue();
    } catch (e) {
      setError(message(e));
    }
  };

  const createIssue = async (key: string, issue: NewIssue) => {
    const made = await api.createIssue.fetch({ project_id: projectId, ...issue });
    if (made.url) {
      try {
        await api.review.fetch({
          project_id: projectId,
          items: [{ fact_key: `iss:${key}`, state: 'opened', path: '', revision: '', note: made.url }],
        });
        await reloadQueue();
      } catch (e) {
        setError(message(e));
      }
    }
    return made;
  };

  const model = read?.model ?? null;
  // Kept apart from the readiness: a thin passage does not stop a build.
  const better = useMemo(() => withoutSaved(read?.better ?? [], saved), [read, saved]);
  const rows = useMemo(() => issueRows(read?.queue.items ?? [], better), [read, better]);
  const issueOf = (r: IssueRow): string | null => r.queue?.issue_url ?? r.doc?.issue_url ?? null;

  // No key at all: the picker says so once, with "Add a key"; the build's
  // "no key for you" refusal would only say it again.
  const noKey = modelKeys !== null && modelKeys.length === 0;
  const stopped = model && !(noKey && isNoKeyRefusal(model.build.error)) ? model.build.error : null;
  const line = model ? buildLine({ ...model.build, error: stopped }) : '';
  const note = model ? unreadNote(model) : null;
  return (
    <ProjectPage
      title={t('title')}
      help={t('about')}
      helpLabel={t('help_label')}
      chips={
        <div className={styles.chips} data-issues-status>
          {model && <span className={styles.muted}>{t.count('documents', model.documents.length)}</span>}
          {line && (
            <Badge variant={running ? 'info' : stopped ? 'danger' : 'success'} data-build-line>
              {line}
            </Badge>
          )}
          {model && running && model.build.documents > 0 && model.build.done < model.build.documents && (
            <span className={styles.progress} data-build-progress>
              <progress value={readFraction(model.build)} max={1} />
              {etaLabel(model.build, now)}
            </span>
          )}
        </div>
      }
      actions={
        <>
          <ModelKeyPicker
            keys={modelKeys}
            value={chosenKey}
            onChange={setChosenKey}
            disabled={running || starting}
            onAddKey={onAddKey}
          />
          {/* A disabled button shows no tooltip in every browser: the span carries it. */}
          <span title={noKey ? t('build_no_key_title') : undefined} data-build-no-key={noKey || undefined}>
            <Button
              disabled={noKey || running || starting || model?.documents.length === 0}
              onClick={() => void startBuild()}
              title={
                noKey
                  ? t('build_no_key_title')
                  : t('build_title') +
                    (estimate && estimate.documents > 0
                      ? ` (${tokensLabel(estimate.input_tokens)}; ${estimate.measured ? t('build_timed') : t('build_guess')})`
                      : '')
              }
              data-build-button
            >
              {running
                ? t('building')
                : estimate && estimate.documents > 0
                  ? t('build_on_key_estimate', { estimate: estimateLabel(estimate) })
                  : t('build_on_key')}
            </Button>
          </span>
        </>
      }
    >
      {error &&
        (read ? (
          <p role="alert" className={styles.error}>
            {error}
          </p>
        ) : (
          // Nothing read yet: the list's own failure, with a retry.
          <GridFailed message={error} retry={t('retry')} onRetry={() => void load(true)} />
        ))}
      {absent && !read && <KitAbsentState absence={absent} />}
      {!read && !error && !absent && <PageLoading label={t('loading')} />}
      {note && (
        <p className={styles.hint} data-no-documentation data-unread={model?.unread_documents ?? 0}>
          {note}
        </p>
      )}

      {read && (
        <IssuesGrid
          rows={rows}
          readiness={read.readiness}
          built={read.model.facts.length > 0}
          people={people}
          issueOf={issueOf}
          t={t}
          onDecide={decide}
          onPropose={(item) => api.proposeFix(projectId, item.fingerprint ?? '').fetch()}
          onSave={saveEntity}
          onSameThing={sameThing}
          onProposeSentence={(s) => api.proposeSentence(projectId).fetch(s)}
          onCreateIssue={createIssue}
          onOpenFile={onOpenFile}
        />
      )}
    </ProjectPage>
  );
}
