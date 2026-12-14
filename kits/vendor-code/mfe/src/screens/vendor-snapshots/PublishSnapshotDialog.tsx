/**
 * "Publish a snapshot" as a picture (#1135): the vendor's repository → the
 * snapshot (one commit, no history) → the company's repository, each box
 * filling in as its fields are chosen. Each connection is tested when it is
 * picked (the test Connections' "Test again" runs) and its box turns green or
 * red with the reason beside it; the company's repository is checked as it is
 * typed, and looked up to say whether the snapshot lands on `main` (a new
 * repository) or `vendor` (one that is there). Publish opens once both sides
 * are green. Sent, the same picture follows the run: the step it is at, then
 * the commit and a link to the company's repository, or the error in the box
 * it belongs to.
 *
 * The form keeps only what the person chose; every default (the only
 * connection, the only other organization, the company's name, the product
 * name, the company's repository) is derived from what was read, so nothing
 * is copied into state behind their back.
 *
 * Opened from a Vendor product project (Project › Shared with, `product`),
 * the source is one of the project's repositories, each through the
 * organization's connection Sources attached it with, at the type's default
 * ref or the repository's branch; the run records the project.
 */

import React, { useEffect, useRef, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Field,
  FieldDescription,
  FieldLabel,
  Input,
  NativeSelect,
  NativeSelectOption,
  Switch,
} from '@gears-frontx/ui-kit';
import type { ConnectionDto, RemoteRepoDto, Tenant } from '@constructor-studio/mfe-shared';
import { VendorCodeApiService } from '../../api/VendorCodeApiService';
import {
  EMPTY_DRAFT,
  defaultLabel,
  defaultOwner,
  defaultTargetRepository,
  gitConnections,
  isSettled,
  publishBody,
  repositoryOk,
  repositoryUrl,
  shortCommit,
  type SnapshotDraft,
} from '../../model/snapshots';
import {
  CHECK_IDLE,
  existenceSearch,
  flowView,
  snapshotBranch,
  targetExists,
  type BoxView,
  type ConnectionCheck,
  type RunView,
  type TargetExists,
} from '../../model/flow';
import { shareRef, type ProductScope } from '../../model/sharedWith';
import { errText, type Text } from './text';
import styles from './VendorSnapshotsScreen.module.css';

/** How often the publishing run is read. */
export const RUN_POLL_MS = 2000;
/** How many of the source connection's repositories a search shows. */
const REPOSITORY_HITS = 20;
/** How many of the target connection's repositories its owner is guessed from. */
const TARGET_SAMPLE = 100;
/** How long typing pauses before the company's repository is looked up. */
const TYPING_PAUSE_MS = 300;

/** The fields a person typed into, which their default no longer fills. */
interface Touched {
  label: boolean;
  company: boolean;
  target: boolean;
  /** The ref, in a product's dialog (elsewhere picking a repository sets it). */
  ref: boolean;
}

const UNTOUCHED: Touched = { label: false, company: false, target: false, ref: false };

/** A product's repository as a choice: its connection and path. */
const repoKey = (connectionId: string, repository: string) => `${connectionId}|${repository}`;

interface Props {
  /** The vendor's organization: the source's tenant and where the run is filed. */
  org: { id: string; name: string };
  /** The organizations the caller may publish into; null while read. */
  orgs: Tenant[] | null;
  t: Text;
  onClose: () => void;
  /** A snapshot was queued or its run ended: the list is read again. */
  onChanged: () => void;
  /** Published from a Vendor product project: its repositories are the sources. */
  product?: ProductScope;
}

export function PublishSnapshotDialog({
  open,
  container,
  ...props
}: Props & {
  open: boolean;
  container: React.RefObject<HTMLDivElement | null>;
}) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && props.onClose()}>
      {open && (
        <DialogContent container={container} size="lg" closeLabel={props.t('close')} className={styles.dialog}>
          {/* Mounted per opening: a dialog opened again starts from nothing. */}
          <PublishForm {...props} />
        </DialogContent>
      )}
    </Dialog>
  );
}

/**
 * The connection test for one connection of one organization, run when it is
 * picked; a connection picked again is not tested twice while the dialog is open.
 */
function useConnectionCheck(api: VendorCodeApiService, tenantId: string, connectionId: string): ConnectionCheck {
  /** The settled answers, by `tenant/connection`; a picked connection without one is being checked. */
  const [answers, setAnswers] = useState<Record<string, ConnectionCheck>>({});
  const key = tenantId && connectionId ? `${tenantId}/${connectionId}` : '';
  const answered = key ? answers[key] : undefined;
  useEffect(() => {
    if (!key || answered) return;
    // Left before it answered: the answer is dropped and the connection asked again when picked again.
    let live = true;
    api
      .connectionTest({ connectionId, tenantId })
      .fetch(undefined)
      .then((answer) => {
        if (live) setAnswers((a) => ({ ...a, [key]: { kind: 'ok', account: answer?.account || null } }));
      })
      .catch((e: unknown) => {
        if (live) setAnswers((a) => ({ ...a, [key]: { kind: 'failed', reason: errText(e) } }));
      });
    return () => {
      live = false;
    };
  }, [api, key, answered, connectionId, tenantId]);
  if (!key) return CHECK_IDLE;
  return answered ?? { kind: 'checking' };
}

function PublishForm({ org, orgs, t, onClose, onChanged, product }: Props) {
  const api = apiRegistry.getService(VendorCodeApiService);
  // Shared again with a company: its repository and the source it had, as if chosen.
  const [draft, setDraft] = useState<SnapshotDraft>(() => ({ ...EMPTY_DRAFT, ...(product?.again ?? {}) }));
  const [touched, setTouched] = useState<Touched>(() => (product?.again ? { ...UNTOUCHED, target: true } : UNTOUCHED));
  const [run, setRun] = useState<RunView>({ kind: 'idle' });
  const [runId, setRunId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sourceConns, setSourceConns] = useState<ConnectionDto[] | null>(null);
  /** The target organization's Git connections, with the organization they were read for. */
  const [targetRead, setTargetRead] = useState<{ orgId: string; items: ConnectionDto[] } | null>(null);
  const [search, setSearch] = useState('');
  const [repos, setRepos] = useState<RemoteRepoDto[] | null>(null);
  /** The owner guessed for a target connection, with the connection it was guessed for. */
  const [ownerRead, setOwnerRead] = useState<{ connectionId: string; owner: string } | null>(null);
  /** Whether the company's repository is there, with what was looked up. */
  const [existsRead, setExistsRead] = useState<{ key: string; exists: TargetExists } | null>(null);

  const set = (patch: Partial<SnapshotDraft>) => setDraft((x) => ({ ...x, ...patch }));

  // The draft as it will be sent: the person's choices over the defaults.
  const others = (orgs ?? []).filter((o) => o.id !== org.id);
  // A product's source: the repository chosen, else its only one.
  const productRepos = product?.repositories ?? null;
  const productRepo = productRepos
    ? (productRepos.find((r) => r.connection_id === draft.sourceConnectionId && r.full_path === draft.sourceRepository) ??
      (productRepos.length === 1 ? productRepos[0] : null))
    : null;
  const sourceRepository = productRepos ? (productRepo?.full_path ?? '') : draft.sourceRepository;
  const gitRef = productRepos && !touched.ref ? (productRepo ? shareRef(productRepo, product?.defaultRef) : '') : draft.gitRef;
  const sourceConnectionId = productRepos
    ? (productRepo?.connection_id ?? '')
    : draft.sourceConnectionId || (sourceConns?.length === 1 ? sourceConns[0].id : '');
  const sourceConn = sourceConns?.find((c) => c.id === sourceConnectionId) ?? null;
  const targetOrgId = draft.targetOrgId || (others.length === 1 ? others[0].id : '');
  const targetOrg = orgs?.find((o) => o.id === targetOrgId) ?? null;
  const targetConns = targetRead?.orgId === targetOrgId ? targetRead.items : null;
  const targetConnectionId = draft.targetConnectionId || (targetConns?.length === 1 ? targetConns[0].id : '');
  const targetConn = targetConns?.find((c) => c.id === targetConnectionId) ?? null;
  const owner = targetConn && ownerRead?.connectionId === targetConn.id ? ownerRead.owner : '';
  const d: SnapshotDraft = {
    ...draft,
    sourceConnectionId,
    sourceRepository,
    gitRef,
    targetOrgId,
    targetConnectionId,
    targetRepository: touched.target ? draft.targetRepository : defaultTargetRepository(owner, sourceRepository),
    label: touched.label ? draft.label : defaultLabel(sourceRepository),
    company: touched.company ? draft.company : (targetOrg?.name ?? ''),
  };

  const sourceCheck = useConnectionCheck(api, org.id, sourceConnectionId);
  const targetCheck = useConnectionCheck(api, targetOrgId, targetConn ? targetConnectionId : '');
  const targetRepository = d.targetRepository.trim().replace(/^\/+|\/+$/g, '');
  const existsKey = targetConn && repositoryOk(targetRepository) ? `${targetConn.id}/${targetRepository}` : '';
  const exists: TargetExists = existsRead && existsRead.key === existsKey ? existsRead.exists : 'unknown';
  const branch = snapshotBranch(exists);
  const flow = flowView({ draft: d, sourceCheck, targetCheck, run });

  // This organization's Git connections.
  useEffect(() => {
    let live = true;
    api
      .connections({ tenantId: org.id })
      .fetch({ staleTime: 0 })
      .then((list) => {
        if (live) setSourceConns(gitConnections(list?.items ?? []));
      })
      .catch((e: unknown) => {
        if (!live) return;
        setSourceConns([]);
        setError(errText(e));
      });
    return () => {
      live = false;
    };
  }, [api, org.id]);

  // The source connection's repositories matching the search, a moment after typing stops.
  useEffect(() => {
    if (!sourceConnectionId) return;
    let live = true;
    const timer = setTimeout(() => {
      api
        .repositories({
          connectionId: sourceConnectionId,
          tenantId: org.id,
          search: search.trim() || undefined,
          limit: REPOSITORY_HITS,
        })
        .fetch({ staleTime: 0 })
        .then((list) => {
          if (live) setRepos(list?.items ?? []);
        })
        .catch(() => {
          // The connection's own check says why; the list says it found nothing.
          if (live) setRepos([]);
        });
    }, 250);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [api, org.id, sourceConnectionId, search]);

  // The company's organization's Git connections.
  useEffect(() => {
    if (!targetOrgId) return;
    let live = true;
    api
      .connections({ tenantId: targetOrgId })
      .fetch({ staleTime: 0 })
      .then((list) => {
        if (live) setTargetRead({ orgId: targetOrgId, items: gitConnections(list?.items ?? []) });
      })
      .catch((e: unknown) => {
        if (!live) return;
        setTargetRead({ orgId: targetOrgId, items: [] });
        setError(errText(e));
      });
    return () => {
      live = false;
    };
  }, [api, targetOrgId]);

  // The owner the company's repository goes under: where the connection's repositories live.
  useEffect(() => {
    if (!targetConn) return;
    let live = true;
    const guessed = (repos: RemoteRepoDto[]) => {
      if (live) setOwnerRead({ connectionId: targetConn.id, owner: defaultOwner(repos, targetConn.account) });
    };
    api
      .repositories({ connectionId: targetConn.id, tenantId: targetOrgId, limit: TARGET_SAMPLE })
      .fetch({ staleTime: 0 })
      .then((list) => guessed(list?.items ?? []))
      // Nothing listed: the default owner.
      .catch(() => guessed([]));
    return () => {
      live = false;
    };
  }, [api, targetConn, targetOrgId]);

  // Whether the company's repository is there: its name searched among the connection's repositories.
  const existsConnId = targetConn?.id ?? '';
  useEffect(() => {
    if (!existsKey || targetCheck.kind !== 'ok') return;
    let live = true;
    const timer = setTimeout(() => {
      api
        .repositories({
          connectionId: existsConnId,
          tenantId: targetOrgId,
          search: existenceSearch(targetRepository),
          limit: REPOSITORY_HITS,
        })
        .fetch({ staleTime: 0 })
        .then((list) => {
          if (live) setExistsRead({ key: existsKey, exists: targetExists(targetRepository, list?.items ?? []) });
        })
        .catch(() => {
          if (live) setExistsRead({ key: existsKey, exists: 'unknown' });
        });
    }, TYPING_PAUSE_MS);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [api, existsKey, existsConnId, targetOrgId, targetRepository, targetCheck.kind]);

  const pick = (repo: RemoteRepoDto) =>
    set({ sourceRepository: repo.full_path, gitRef: repo.default_branch || 'main' });

  // The run, read until it ends. The callbacks through a ref: a new one must not restart the reads.
  const latest = useRef({ onChanged, t });
  useEffect(() => {
    latest.current = { onChanged, t };
  });
  useEffect(() => {
    if (!runId) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const read = () => {
      api
        .run({ runId, tenantId: org.id })
        .fetch({ staleTime: 0 })
        .then((r) => {
          if (!live) return;
          if (isSettled(r.state)) {
            const result = r.result ?? {};
            setRun(
              r.state === 'succeeded'
                ? {
                    kind: 'done',
                    commit: typeof result.commit === 'string' ? result.commit : null,
                    branch: typeof result.branch === 'string' ? result.branch : null,
                    summary: r.summary,
                  }
                : { kind: 'failed', reason: r.last_error || latest.current.t(`status_${r.state}`) }
            );
            latest.current.onChanged();
            return;
          }
          setRun({ kind: 'running', progress: r.progress });
          timer = setTimeout(read, RUN_POLL_MS);
        })
        .catch(() => {
          // A read that failed says nothing about the run: try again.
          if (live) timer = setTimeout(read, RUN_POLL_MS);
        });
    };
    read();
    return () => {
      live = false;
      if (timer) clearTimeout(timer);
    };
  }, [api, runId, org.id]);

  const submit = async () => {
    if (!flow.publishable) return;
    setError(null);
    setRun({ kind: 'sending' });
    try {
      const accepted = await api.publish.fetch(publishBody(d, org.id, product?.projectId));
      setRun({ kind: 'running', progress: null });
      setRunId(accepted.run_id);
      onChanged();
    } catch (e) {
      setRun({ kind: 'idle' });
      setError(errText(e));
    }
  };

  const targetLink = targetConn ? repositoryUrl(targetConn.base_url, targetRepository) : null;
  const editing = run.kind === 'idle';
  const connLabel = (c: ConnectionDto | null) => (c ? `${c.label || c.provider} (${c.provider})` : '');
  const sourceRef = d.sourceRepository && d.gitRef.trim() ? `${d.sourceRepository}@${d.gitRef.trim()}` : '';

  return (
    <section className={styles.dialogBody} data-publish-dialog>
      <DialogHeader>
        <DialogTitle>{product ? t('share_dialog_title') : t('dialog_title')}</DialogTitle>
        <DialogDescription>
          {product ? t('share_dialog_hint', { org: org.name }) : t('dialog_hint', { org: org.name })}
        </DialogDescription>
      </DialogHeader>
      {error && (
        <p role="alert" className={styles.error}>
          {error}
        </p>
      )}

      <div className={styles.flow} data-publish-flow>
        <FlowBox id="source" title={t('box_source')} view={flow.source} t={t} showReason={!editing}>
          {editing && productRepos ? (
            <>
              <Field>
                <FieldLabel htmlFor="vs-product-repository">{t('repository')}</FieldLabel>
                <NativeSelect
                  id="vs-product-repository"
                  value={productRepo ? repoKey(productRepo.connection_id, productRepo.full_path) : ''}
                  onChange={(e) => {
                    const picked = productRepos.find((r) => repoKey(r.connection_id, r.full_path) === e.target.value);
                    setTouched((x) => ({ ...x, ref: false }));
                    set({ sourceConnectionId: picked?.connection_id ?? '', sourceRepository: picked?.full_path ?? '' });
                  }}
                  data-product-repository
                >
                  <NativeSelectOption value="">{t('choose')}</NativeSelectOption>
                  {productRepos.map((r) => (
                    <NativeSelectOption key={repoKey(r.connection_id, r.full_path)} value={repoKey(r.connection_id, r.full_path)}>
                      {r.full_path}
                    </NativeSelectOption>
                  ))}
                </NativeSelect>
                {productRepos.length === 0 ? (
                  <FieldDescription>{t('no_product_repositories')}</FieldDescription>
                ) : (
                  sourceConn && <FieldDescription>{t('product_connection', { connection: connLabel(sourceConn) })}</FieldDescription>
                )}
                <CheckLine check={sourceCheck} t={t} side="source" />
              </Field>
              {productRepo && (
                <Field>
                  <FieldLabel htmlFor="vs-ref">{t('ref')}</FieldLabel>
                  <Input
                    id="vs-ref"
                    value={d.gitRef}
                    aria-invalid={flow.source.problem === 'git_ref' || undefined}
                    onChange={(e) => {
                      setTouched((x) => ({ ...x, ref: true }));
                      set({ gitRef: e.target.value });
                    }}
                    data-source-ref
                  />
                  {flow.source.problem === 'git_ref' ? (
                    <p className={styles.fieldError} data-field-error="git_ref">
                      {t('problem_git_ref')}
                    </p>
                  ) : (
                    <FieldDescription>{t('product_ref_hint')}</FieldDescription>
                  )}
                </Field>
              )}
            </>
          ) : editing ? (
            <>
              <Field>
                <FieldLabel htmlFor="vs-source-connection">{t('connection')}</FieldLabel>
                <NativeSelect
                  id="vs-source-connection"
                  value={d.sourceConnectionId}
                  onChange={(e) => {
                    set({ sourceConnectionId: e.target.value, sourceRepository: '', gitRef: '' });
                    setRepos(null);
                  }}
                  data-source-connection
                >
                  <NativeSelectOption value="">{t('choose')}</NativeSelectOption>
                  {(sourceConns ?? []).map((c) => (
                    <NativeSelectOption key={c.id} value={c.id}>
                      {connLabel(c)}
                    </NativeSelectOption>
                  ))}
                </NativeSelect>
                {sourceConns?.length === 0 && <FieldDescription>{t('no_source_connections')}</FieldDescription>}
                <CheckLine check={sourceCheck} t={t} side="source" />
              </Field>
              {d.sourceConnectionId && sourceCheck.kind !== 'failed' && (
                <Field>
                  <FieldLabel htmlFor="vs-source-search">{t('repository')}</FieldLabel>
                  <Input
                    id="vs-source-search"
                    value={search}
                    placeholder={t('search_repositories')}
                    onChange={(e) => setSearch(e.target.value)}
                    data-source-search
                  />
                  <ul className={styles.repoList} data-source-repositories>
                    {repos === null ? (
                      <li className={styles.muted}>{t('reading')}</li>
                    ) : repos.length === 0 ? (
                      <li className={styles.muted}>{t('no_repositories')}</li>
                    ) : (
                      repos.map((r) => (
                        <li key={r.id}>
                          <button
                            type="button"
                            className={styles.repo}
                            aria-pressed={d.sourceRepository === r.full_path}
                            onClick={() => pick(r)}
                            data-source-repository={r.full_path}
                          >
                            <code className={styles.code}>{r.full_path}</code>
                            {r.default_branch && <span className={styles.muted}> · {r.default_branch}</span>}
                          </button>
                        </li>
                      ))
                    )}
                  </ul>
                </Field>
              )}
              {d.sourceRepository && (
                <Field>
                  <FieldLabel htmlFor="vs-ref">{t('ref')}</FieldLabel>
                  <Input
                    id="vs-ref"
                    value={d.gitRef}
                    aria-invalid={flow.source.problem === 'git_ref' || undefined}
                    onChange={(e) => set({ gitRef: e.target.value })}
                    data-source-ref
                  />
                  {flow.source.problem === 'git_ref' ? (
                    <p className={styles.fieldError} data-field-error="git_ref">
                      {t('problem_git_ref')}
                    </p>
                  ) : (
                    <FieldDescription>{t('ref_hint', { repository: d.sourceRepository })}</FieldDescription>
                  )}
                </Field>
              )}
            </>
          ) : (
            <dl className={styles.facts}>
              <dt>{t('connection')}</dt>
              <dd>{connLabel(sourceConn)}</dd>
              <dt>{t('repository')}</dt>
              <dd>
                <code className={styles.code}>{sourceRef}</code>
              </dd>
            </dl>
          )}
        </FlowBox>

        <Arrow label={d.gitRef.trim() ? t('arrow_tree', { ref: d.gitRef.trim() }) : t('arrow_tree_empty')} />

        <FlowBox id="snapshot" title={t('box_snapshot')} view={flow.snapshot} t={t} showReason={!editing}>
          <p className={styles.boxLine}>{t('snapshot_one_commit')}</p>
          {sourceRef && (
            <p className={styles.boxLine}>
              {t('snapshot_tree')} <code className={styles.code}>{sourceRef}</code>
            </p>
          )}
          <p className={styles.boxLine} data-snapshot-branch={branch ?? 'unknown'}>
            {branch === 'main'
              ? t('snapshot_branch_main')
              : branch === 'vendor'
                ? t('snapshot_branch_vendor')
                : t('snapshot_branch_unknown')}
          </p>
          {editing ? (
            <>
              <Field>
                <FieldLabel htmlFor="vs-label">{t('label')}</FieldLabel>
                <Input
                  id="vs-label"
                  value={d.label}
                  onChange={(e) => {
                    setTouched((x) => ({ ...x, label: true }));
                    set({ label: e.target.value });
                  }}
                  data-snapshot-label
                />
                <FieldDescription>{t('label_hint')}</FieldDescription>
              </Field>
              <label className={styles.control}>
                <Switch
                  size="sm"
                  checked={d.private}
                  onCheckedChange={(on) => set({ private: on })}
                  data-snapshot-private
                />
                {t('private')}
              </label>
            </>
          ) : run.kind === 'running' || run.kind === 'sending' ? (
            <p role="status" className={styles.boxLine} data-publish-running>
              {t('publishing')}
              {run.kind === 'running' && run.progress ? ` — ${run.progress}` : ''}
            </p>
          ) : run.kind === 'done' && run.summary ? (
            <p className={styles.boxLine}>{run.summary}</p>
          ) : null}
        </FlowBox>

        <Arrow label={branch ? t('arrow_branch', { branch }) : t('arrow_push')} />

        <FlowBox id="target" title={t('box_target')} view={flow.target} t={t} showReason={!editing}>
          {editing ? (
            <>
              <Field>
                <FieldLabel htmlFor="vs-target-org">{t('organization')}</FieldLabel>
                <NativeSelect
                  id="vs-target-org"
                  value={d.targetOrgId}
                  onChange={(e) => set({ targetOrgId: e.target.value, targetConnectionId: '' })}
                  data-target-org
                >
                  <NativeSelectOption value="">{t('choose')}</NativeSelectOption>
                  {(orgs ?? []).map((o) => (
                    <NativeSelectOption key={o.id} value={o.id}>
                      {o.name}
                    </NativeSelectOption>
                  ))}
                </NativeSelect>
                {orgs?.length === 0 && <FieldDescription>{t('no_organizations')}</FieldDescription>}
              </Field>
              {d.targetOrgId && (
                <Field>
                  <FieldLabel htmlFor="vs-target-connection">{t('connection')}</FieldLabel>
                  <NativeSelect
                    id="vs-target-connection"
                    value={d.targetConnectionId}
                    onChange={(e) => set({ targetConnectionId: e.target.value })}
                    data-target-connection
                  >
                    <NativeSelectOption value="">{t('choose')}</NativeSelectOption>
                    {(targetConns ?? []).map((c) => (
                      <NativeSelectOption key={c.id} value={c.id}>
                        {connLabel(c)}
                      </NativeSelectOption>
                    ))}
                  </NativeSelect>
                  {targetConns?.length === 0 && (
                    <FieldDescription>{t('no_target_connections', { org: targetOrg?.name ?? '' })}</FieldDescription>
                  )}
                  <CheckLine check={targetCheck} t={t} side="target" />
                </Field>
              )}
              <Field>
                <FieldLabel htmlFor="vs-target-repository">{t('target_repository')}</FieldLabel>
                <Input
                  id="vs-target-repository"
                  value={d.targetRepository}
                  placeholder="glasshouse/learn"
                  aria-invalid={flow.target.problem === 'target_repository' || undefined}
                  onChange={(e) => {
                    setTouched((x) => ({ ...x, target: true }));
                    set({ targetRepository: e.target.value });
                  }}
                  data-target-repository
                />
                {flow.target.problem === 'target_repository' ? (
                  <p className={styles.fieldError} data-field-error="target_repository">
                    {t('problem_target_repository')}
                  </p>
                ) : exists !== 'unknown' ? (
                  <FieldDescription data-target-exists={exists}>
                    {t(exists === 'exists' ? 'target_exists' : 'target_missing', { repository: targetRepository })}
                  </FieldDescription>
                ) : (
                  <FieldDescription>{t('target_repository_hint')}</FieldDescription>
                )}
              </Field>
              <Field>
                <FieldLabel htmlFor="vs-company">{t('company')}</FieldLabel>
                <Input
                  id="vs-company"
                  value={d.company}
                  onChange={(e) => {
                    setTouched((x) => ({ ...x, company: true }));
                    set({ company: e.target.value });
                  }}
                  data-snapshot-company
                />
              </Field>
            </>
          ) : (
            <>
              <dl className={styles.facts}>
                <dt>{t('organization')}</dt>
                <dd>{targetOrg?.name ?? ''}</dd>
                <dt>{t('connection')}</dt>
                <dd>{connLabel(targetConn)}</dd>
                <dt>{t('repository')}</dt>
                <dd>
                  <code className={styles.code}>{targetRepository}</code>
                </dd>
              </dl>
              {run.kind === 'done' && (
                <div role="status" className={styles.notice} data-publish-done>
                  <p className={styles.strong}>{t('published')}</p>
                  {run.commit && (
                    <p>
                      {t('commit')}: <code className={styles.code}>{shortCommit(run.commit)}</code>
                      {run.branch && ` (${run.branch})`}
                    </p>
                  )}
                  {targetLink && (
                    <a href={targetLink} target="_blank" rel="noreferrer" className={styles.link} data-publish-link>
                      {t('open_repository')}
                    </a>
                  )}
                </div>
              )}
            </>
          )}
        </FlowBox>
      </div>

      {editing && !flow.publishable && (
        <p className={styles.muted} data-publish-blocked>
          {t('publish_blocked')}
        </p>
      )}

      <DialogFooter>
        {editing || run.kind === 'sending' ? (
          <>
            <Button variant="outline" onClick={onClose}>
              {t('cancel')}
            </Button>
            <Button
              onClick={() => void submit()}
              disabled={!flow.publishable || run.kind === 'sending'}
              data-publish-submit
            >
              {run.kind === 'sending' ? t('sending') : t('publish_submit')}
            </Button>
          </>
        ) : run.kind === 'failed' ? (
          <>
            <Button variant="outline" onClick={onClose}>
              {t('close')}
            </Button>
            <Button
              onClick={() => {
                setRunId(null);
                setRun({ kind: 'idle' });
              }}
              data-publish-again
            >
              {t('back_to_form')}
            </Button>
          </>
        ) : (
          <Button variant="outline" onClick={onClose}>
            {run.kind === 'running' ? t('close_keep_running') : t('close')}
          </Button>
        )}
      </DialogFooter>
    </section>
  );
}

/** One box of the picture: its title, its state in words and colour, what is chosen in it. */
function FlowBox({
  id,
  title,
  view,
  t,
  showReason,
  children,
}: {
  id: 'source' | 'snapshot' | 'target';
  title: string;
  view: BoxView;
  t: Text;
  /** Once sent: the run's error goes in its box. While editing, beside the field it concerns. */
  showReason: boolean;
  children: React.ReactNode;
}) {
  return (
    <section className={styles.box} data-box={id} data-tone={view.tone} aria-label={title}>
      <header className={styles.boxHeader}>
        <h3 className={styles.boxTitle}>{title}</h3>
        <span className={styles.boxState} data-box-state>
          {t(`tone_${view.tone}`)}
        </span>
      </header>
      {children}
      {showReason && view.tone === 'failed' && view.reason && (
        <p role="alert" className={styles.fieldError} data-box-reason>
          {view.reason}
        </p>
      )}
    </section>
  );
}

/** What a connection's test said, beside the connection. */
function CheckLine({ check, t, side }: { check: ConnectionCheck; t: Text; side: 'source' | 'target' }) {
  if (check.kind === 'idle') return null;
  if (check.kind === 'checking') {
    return (
      <p className={styles.muted} data-check={side} data-check-state="checking">
        {t('check_checking')}
      </p>
    );
  }
  if (check.kind === 'ok') {
    return (
      <p className={styles.checkOk} data-check={side} data-check-state="ok">
        {check.account ? t('check_ok', { account: check.account }) : t('check_ok_plain')}
      </p>
    );
  }
  return (
    <p className={styles.fieldError} data-check={side} data-check-state="failed">
      {t('check_failed', { reason: check.reason })}
    </p>
  );
}

/** What moves from one box to the next: right on a wide dialog, down on a narrow one. */
function Arrow({ label }: { label: string }) {
  return (
    <div className={styles.arrow} aria-hidden="true">
      <span className={styles.arrowLabel}>{label}</span>
      <span className={styles.arrowGlyph} />
    </div>
  );
}
