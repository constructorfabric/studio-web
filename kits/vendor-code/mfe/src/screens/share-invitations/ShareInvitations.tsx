/**
 * "Invitations from vendors": the company's side of a project share (ADR-0086
 * §5). The shell names no kit; the block is a slot contribution drawn in three
 * places (`shareInvitationsLifecycle.tsx`): the Inbox, above its list
 * (`organization.inbox.content`); Organization › Workspaces, above the list
 * (`organization.workspaces.content`), where Projects leads while the
 * organization has no workspace; and above a workspace's project list
 * (`workspace.projects.content`). A vendor organization shares a project with
 * this organization; an owner of it accepts or declines here, and Studio makes
 * the company's "Work on vendor code" project on accept. Nothing here needs a
 * workspace (Amendment 4): outside one the block is told none, and the
 * project goes to the vendor's workspace, made on accept when the company has
 * none.
 *
 * Each invitation names the vendor, the project, the kinds of parts offered
 * and the day it was sent. The project goes to the vendor's workspace in the
 * company (ADR-0086 Amendment 3): when the company has one, the entry says
 * which and Accept answers at once; when it has none, Accept asks first,
 * proposing a new workspace named after the vendor (in the person's language,
 * editable) or one the company has. Decline asks first, since a declined
 * share stays declined. What an answer came to stays on the block while it is
 * on screen: the share's state, the workspace the project went to with a way
 * to open it (unless it is the one on screen), the company's project with a
 * way to open it once made, why it was not made, or the gear's refusal in the
 * person's language.
 *
 * Read from the gear only (`GET /studio-vendor-code/v1/share-invitations`,
 * and `GET …/shares/{id}/workspace` for where each would go), answered with
 * `POST …/shares/{id}/accept` and `…/decline`: the calls of the
 * `project_share_invitations`, `project_share_workspace`,
 * `project_share_accept` and `project_share_decline` MCP tools. Only the organization's owners may read
 * the invitations: for anybody else the block draws nothing. On accept the
 * project lists of the workspace on screen (when there is one) and of the one
 * the project goes to are read again, and again when a run ends while the
 * company's project is being made, so the project shows up in its list. The
 * organization's workspaces are read again when the accept made one and when
 * such a run ends, so Organization › Workspaces shows the new workspace and
 * its project. A workspace the accept made is published to the shell
 * (`workspaces.publish`, `created`), which adds it to its workspace menu; in a
 * workspace it also moves there, outside one it stays on the screen.
 */

import React, { useCallback, useEffect, useState } from 'react';
import { FRONTX_SCREEN_DOMAIN, apiRegistry, useMfeBridge, useQueryCache } from '@gears-frontx/react';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Badge,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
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
  Item,
  ItemActions,
  ItemContent,
  ItemDescription,
  ItemGroup,
  ItemTitle,
  NativeSelect,
  NativeSelectOption,
} from '@gears-frontx/ui-kit';
import {
  AccountsApiService,
  STUDIO_ACTION_WORKSPACES_PUBLISH,
  isWorkRunEnding,
  openPlace,
  sendToHost,
  useHostChrome,
  useOrganization,
  useScreenLanguage,
  useStudioEventRefresh,
  useWorkspace,
} from '@constructor-studio/mfe-shared';
import { VendorCodeApiService, type ShareAnswer } from '../../api/VendorCodeApiService';
import type { AcceptShareBody, ProjectShare, ShareWorkspacePlan } from '../../api/types';
import {
  REFUSAL_KEYS,
  WORKSPACE_NAME_MAX,
  acceptBody,
  acceptedInto,
  acceptStep,
  answerable,
  awaitingProject,
  dayText,
  notForThisPerson,
  openMissOf,
  partsSummary,
  placeReady,
  projectNote,
  readReceived,
  refusalOf,
  shownInvitations,
  shownState,
  workspaceNote,
  type AcceptStep,
  type Answer,
  type Answers,
  type OpenMiss,
  type Place,
  type PlanRead,
} from '../../model/invitations';
import { shareStateVariant } from '../../model/sharedWith';
import { useVendorSnapshotsTranslations } from '../../i18n';
import { errText, type Text } from '../vendor-snapshots/text';
import styles from './ShareInvitations.module.css';

export const ShareInvitations: React.FC = () => {
  const { org } = useOrganization();
  const { workspace } = useWorkspace();
  const { containerRef, dataTheme } = useHostChrome();
  const { t, loading } = useVendorSnapshotsTranslations();
  // The root is drawn even while empty: the host's chrome (direction, theme) hangs on it.
  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme} data-share-invitations-root>
      {!loading && org && (
        // Keyed by the organization: another one is another read, from nothing.
        <Invitations key={org.id} org={org} workspaceId={workspace?.id ?? null} t={t} container={containerRef} />
      )}
    </div>
  );
};

ShareInvitations.displayName = 'ShareInvitations';

/** The share without a name of its own: the gear names both when it knows them. */
function names(share: ProjectShare, t: Text) {
  return {
    vendor: share.vendor_name || t('invitation_a_vendor'),
    project: share.project_name || share.product_name || t('invitation_a_project'),
  };
}

function Invitations({
  org,
  workspaceId,
  t,
  container,
}: {
  org: { id: string; name: string };
  /**
   * The workspace whose project list the block sits on, to read again after an
   * accept; null outside a workspace (the Inbox, Organization › Workspaces).
   */
  workspaceId: string | null;
  t: Text;
  container: React.RefObject<HTMLDivElement | null>;
}) {
  const api = apiRegistry.getService(VendorCodeApiService);
  const cache = useQueryCache();
  const bridge = useMfeBridge();
  const language = useScreenLanguage();
  const [read, setRead] = useState<ProjectShare[] | null>(null);
  /** Not this person's to read (not an owner): nothing is drawn. */
  const [quiet, setQuiet] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reads, setReads] = useState(0);
  const [answers, setAnswers] = useState<Answers>({});
  const [busy, setBusy] = useState<Readonly<Record<string, ShareAnswer>>>({});
  /** The share whose Decline waits for the person's confirmation. */
  const [declining, setDeclining] = useState<ProjectShare | null>(null);
  /** Where each open invitation's project would go, by share id. */
  const [plans, setPlans] = useState<Readonly<Record<string, PlanRead>>>({});
  /** The share whose Accept asks where its project goes. */
  const [placing, setPlacing] = useState<{ share: ProjectShare; plan: ShareWorkspacePlan } | null>(null);
  /** Why a company project asked to open did not: not there yet, or not read; by share id. */
  const [missed, setMissed] = useState<Readonly<Record<string, OpenMiss | null>>>({});
  const reload = useCallback(() => setReads((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const shares = await readReceived((offset) =>
          api.invitations({ organizationId: org.id, offset }).fetch({ staleTime: 0 })
        );
        if (!live) return;
        setQuiet(false);
        setError(null);
        setRead(shares);
      } catch (e) {
        if (!live) return;
        if (notForThisPerson(e)) setQuiet(true);
        else setError(errText(e));
      }
    })();
    return () => {
      live = false;
    };
  }, [api, org.id, reads]);

  // Where each open invitation's project would go: the vendor's workspace, or none yet.
  useEffect(() => {
    if (!read) return;
    let live = true;
    for (const share of read.filter((s) => s.state === 'invited')) {
      api
        .shareWorkspace({ shareId: share.id, organizationId: org.id })
        .fetch({ staleTime: 0 })
        .then((plan) => {
          if (live) setPlans((p) => ({ ...p, [share.id]: plan ? { kind: 'read', plan } : { kind: 'failed' } }));
        })
        .catch(() => {
          // Unread: Accept leaves the choice to the gear.
          if (live) setPlans((p) => ({ ...p, [share.id]: { kind: 'failed' } }));
        });
    }
    return () => {
      live = false;
    };
  }, [api, org.id, read]);

  const accounts = useCallback(() => {
    if (!apiRegistry.has(AccountsApiService)) apiRegistry.register(AccountsApiService);
    return apiRegistry.getService(AccountsApiService);
  }, []);

  /**
   * The project lists of the workspace on screen and of the workspaces accepts
   * sent a project to, read again through the shared cache: the company's
   * project joins its own.
   */
  const refreshProjects = useCallback(
    (destinations: readonly string[]) => {
      for (const id of new Set([workspaceId, ...destinations])) {
        if (id) void cache.invalidate(accounts().getProjects({ parentId: id }));
      }
    },
    [accounts, cache, workspaceId]
  );

  /** The organization's workspaces, read again through the shared cache: Organization › Workspaces lists them. */
  const refreshWorkspaces = useCallback(() => {
    void cache.invalidate(accounts().getWorkspaces({ organizationId: org.id }));
  }, [accounts, cache, org.id]);

  /**
   * An accept made `workspace`: the organization's workspaces are read again,
   * and the shell is told, whose workspace menu reads its own catalog rather
   * than the cache.
   */
  const publishWorkspace = useCallback(
    (workspace: { id: string; name: string }) => {
      refreshWorkspaces();
      sendToHost(bridge, {
        type: STUDIO_ACTION_WORKSPACES_PUBLISH,
        target: FRONTX_SCREEN_DOMAIN,
        payload: { kind: 'created', workspace: { id: workspace.id, name: workspace.name }, organizationId: org.id },
      });
    },
    [bridge, org.id, refreshWorkspaces]
  );

  // While a project accepted here is being made, a run's ending may be its
  // creation: the workspace it went to counts one project more.
  const waiting = read !== null && awaitingProject(read, answers);
  useStudioEventRefresh(
    (event) => waiting && isWorkRunEnding(event),
    () => {
      reload();
      refreshProjects(acceptedInto(answers));
      refreshWorkspaces();
    }
  );

  const answer = async (share: ProjectShare, kind: ShareAnswer, body?: AcceptShareBody) => {
    setBusy((b) => ({ ...b, [share.id]: kind }));
    let outcome: Answer;
    try {
      const answered = await api.answerShare({ shareId: share.id, organizationId: org.id, answer: kind }).fetch(body);
      outcome =
        kind === 'accept'
          ? { kind: 'accepted', workspace: answered?.workspace ?? null, projectError: answered?.project_error ?? null }
          : { kind: 'declined' };
    } catch (e) {
      outcome = { kind: 'refused', refusal: refusalOf(e) };
    }
    setAnswers((a) => ({ ...a, [share.id]: outcome }));
    setBusy((b) => {
      const next = { ...b };
      delete next[share.id];
      return next;
    });
    if (outcome.kind === 'accepted') {
      refreshProjects(outcome.workspace ? [outcome.workspace.id] : []);
      if (outcome.workspace?.created) publishWorkspace(outcome.workspace);
    }
    reload();
  };

  /** Accept at once where the gear says, or ask first when the company has no workspace of the vendor's. */
  const accept = (share: ProjectShare, step: AcceptStep) => {
    if (step.kind === 'ask') setPlacing({ share, plan: step.plan });
    else if (step.kind !== 'reading') void answer(share, 'accept');
  };

  /** The company's project lives in a workspace the share does not name: its tenant says which. */
  const openProject = async (share: ProjectShare) => {
    const projectId = share.linked_project_id;
    if (!projectId) return;
    const miss = (m: OpenMiss | null) => setMissed((n) => ({ ...n, [share.id]: m }));
    let workspace: string | null | undefined;
    try {
      workspace = (await api.tenant({ tenantId: projectId }).fetch({ staleTime: 0 }))?.parent_id;
    } catch (e) {
      miss(openMissOf(e));
      return;
    }
    if (!workspace) {
      // A project with no workspace yet is still being made too.
      miss({ kind: 'not_yet' });
      return;
    }
    miss(null);
    openPlace(bridge, { organizationId: org.id, workspaceId: workspace, projectId });
  };

  /** The workspace an accept sent the project to: its project list, where the company's project shows once made. */
  const openWorkspace = (workspaceId: string) => openPlace(bridge, { organizationId: org.id, workspaceId });

  if (quiet || (read === null && error === null)) return null;
  const shown = read ? shownInvitations(read, answers) : [];
  if (shown.length === 0 && error === null) return null;

  const confirming = declining ? names(declining, t) : null;
  return (
    <>
      <Card className={styles.card} data-share-invitations>
        <CardHeader>
          <CardTitle>{t('invitations_title')}</CardTitle>
          <CardDescription>{t('invitations_about', { org: org.name })}</CardDescription>
        </CardHeader>
        <CardContent>
          {error && (
            <p role="alert" className={styles.refusal} data-invitations-unread>
              {t('invitations_unread', { reason: error })}
            </p>
          )}
          {shown.length > 0 && (
            <ItemGroup className={styles.list} aria-label={t('invitations_title')}>
              {shown.map((share) => {
                const step = acceptStep(plans[share.id]);
                return (
                  <InvitationRow
                    key={share.id}
                    share={share}
                    answer={answers[share.id]}
                    busy={busy[share.id]}
                    step={step}
                    missed={missed[share.id] ?? null}
                    language={language}
                    org={org}
                    workspaceId={workspaceId}
                    t={t}
                    onAccept={() => accept(share, step)}
                    onDecline={() => setDeclining(share)}
                    onOpen={() => void openProject(share)}
                    onOpenWorkspace={openWorkspace}
                  />
                );
              })}
            </ItemGroup>
          )}
        </CardContent>
      </Card>
      <AlertDialog open={declining !== null} onOpenChange={(open) => !open && setDeclining(null)}>
        <AlertDialogContent container={container}>
          <AlertDialogHeader>
            <AlertDialogTitle>{confirming ? t('invitation_decline_title', confirming) : ''}</AlertDialogTitle>
            <AlertDialogDescription>
              {confirming ? t('invitation_decline_body', { vendor: confirming.vendor, org: org.name }) : ''}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('cancel')}</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              data-invitation-decline-confirm
              onClick={() => {
                const share = declining;
                setDeclining(null);
                if (share) void answer(share, 'decline');
              }}
            >
              {t('invitation_decline')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
      {placing && (
        <PlaceDialog
          key={placing.share.id}
          share={placing.share}
          plan={placing.plan}
          org={org}
          t={t}
          container={container}
          onClose={() => setPlacing(null)}
          onAccept={(body) => {
            const share = placing.share;
            setPlacing(null);
            void answer(share, 'accept', body);
          }}
        />
      )}
    </>
  );
}

/**
 * Where an invitation's project goes when the company has no workspace of the
 * vendor's: a new one, named after the vendor in the person's language and
 * editable (marked as the vendor's, so its next projects go there too), or a
 * workspace the company has.
 */
function PlaceDialog({
  share,
  plan,
  org,
  t,
  container,
  onClose,
  onAccept,
}: {
  share: ProjectShare;
  plan: ShareWorkspacePlan;
  org: { id: string; name: string };
  t: Text;
  container: React.RefObject<HTMLDivElement | null>;
  onClose: () => void;
  onAccept: (body: AcceptShareBody) => void;
}) {
  const { vendor, project } = names(share, t);
  /** The workspace chosen; '' for a new one. */
  const [where, setWhere] = useState('');
  const [name, setName] = useState(() => t('invitation_place_default_name', { vendor }));
  const place: Place = where ? { kind: 'existing', id: where } : { kind: 'new', name };
  const ready = placeReady(place);
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent container={container} closeLabel={t('close')}>
        <form
          className={styles.place}
          data-invitation-place={share.id}
          onSubmit={(e) => {
            e.preventDefault();
            if (ready) onAccept(acceptBody(place));
          }}
        >
          <DialogHeader>
            <DialogTitle>{t('invitation_place_title', { project })}</DialogTitle>
            <DialogDescription>{t('invitation_place_about', { vendor, org: org.name })}</DialogDescription>
          </DialogHeader>
          <Field>
            <FieldLabel htmlFor="vc-invitation-where">{t('invitation_place_where')}</FieldLabel>
            <NativeSelect
              id="vc-invitation-where"
              value={where}
              onChange={(e) => setWhere(e.target.value)}
              data-invitation-place-where
            >
              <NativeSelectOption value="">{t('invitation_place_new')}</NativeSelectOption>
              {plan.workspaces.map((w) => (
                <NativeSelectOption key={w.id} value={w.id}>
                  {w.name}
                </NativeSelectOption>
              ))}
            </NativeSelect>
          </Field>
          {where === '' && (
            <Field>
              <FieldLabel htmlFor="vc-invitation-name">{t('invitation_place_name')}</FieldLabel>
              <Input
                id="vc-invitation-name"
                value={name}
                maxLength={WORKSPACE_NAME_MAX}
                onChange={(e) => setName(e.target.value)}
                data-invitation-place-name
              />
              <FieldDescription>{t('invitation_place_name_hint', { vendor })}</FieldDescription>
            </Field>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {t('cancel')}
            </Button>
            <Button type="submit" disabled={!ready} data-invitation-place-accept>
              {t('invitation_accept')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function InvitationRow({
  share,
  answer,
  busy,
  step,
  missed,
  language,
  org,
  workspaceId,
  t,
  onAccept,
  onDecline,
  onOpen,
  onOpenWorkspace,
}: {
  share: ProjectShare;
  answer: Answer | undefined;
  busy: ShareAnswer | undefined;
  /** What Accept does: where the project goes, or that it asks. */
  step: AcceptStep;
  /** Why the company's project did not open when last asked. */
  missed: OpenMiss | null;
  language: string;
  org: { id: string; name: string };
  /** The workspace on screen, if any: the entry offers no way to the workspace it is in. */
  workspaceId: string | null;
  t: Text;
  onAccept: () => void;
  onDecline: () => void;
  onOpen: () => void;
  onOpenWorkspace: (workspaceId: string) => void;
}) {
  const { vendor, project } = names(share, t);
  const parts = partsSummary(share.parts);
  const note = projectNote(share);
  const open = answerable(share, answer);
  const state = shownState(share, answer);
  const refusal = answer?.kind === 'refused' ? answer.refusal : null;
  const refusalKey = refusal?.code ? REFUSAL_KEYS[refusal.code] : undefined;
  const placed = workspaceNote(answer);
  const projectError = answer?.kind === 'accepted' ? answer.projectError : null;
  return (
    <Item variant="outline" size="sm" data-invitation={share.id} data-invitation-state={share.state}>
      <ItemContent>
        <ItemTitle>{t('invitation_title', { vendor, project })}</ItemTitle>
        <ItemDescription className={styles.meta}>
          <span>{t('invitation_invited', { date: dayText(share.invited_at, language) })}</span>
          {parts.repositories > 0 && (
            <Badge variant="outline" data-invitation-part="repository">
              {t.count('invitation_part_repositories', parts.repositories)}
            </Badge>
          )}
          {parts.others.map((kind) => (
            <Badge key={kind} variant="outline" data-invitation-part={kind}>
              {partLabel(kind, t)}
            </Badge>
          ))}
        </ItemDescription>
        {open && step.kind === 'into' && (
          <p className={styles.note} data-invitation-goes-to={step.workspace.id}>
            {t('invitation_goes_to', { workspace: step.workspace.name })}
          </p>
        )}
        {state === 'declined' && <p className={styles.note}>{t('invitation_declined_note', { vendor })}</p>}
        {placed && (
          <p className={styles.note} data-invitation-workspace={placed.key}>
            {t(placed.key, { workspace: placed.workspace })}
          </p>
        )}
        {note === 'made' && (
          <p className={styles.note} data-invitation-project={share.linked_project_id ?? ''}>
            {missed?.kind === 'not_yet' ? t('invitation_project_not_yet') : t('invitation_project_made')}
          </p>
        )}
        {note === 'made' && missed?.kind === 'unread' && (
          <p role="alert" className={styles.refusal} data-invitation-open-failed>
            {t('invitation_open_failed', { reason: missed.reason })}
          </p>
        )}
        {note === 'after_version' && <p className={styles.note}>{t('invitation_project_after_version', { vendor })}</p>}
        {note === 'not_made' && <p className={styles.note}>{t('invitation_project_not_made', { vendor })}</p>}
        {projectError && (
          <p role="alert" className={styles.refusal} data-invitation-project-error>
            {t('invitation_project_failed', { reason: projectError })}
          </p>
        )}
        {refusal && (
          <p role="alert" className={styles.refusal} data-invitation-refused={refusal.code ?? ''}>
            {refusalKey ? t(refusalKey, { org: org.name }) : refusal.text}
          </p>
        )}
      </ItemContent>
      <ItemActions className={styles.actions}>
        {!open && (
          <Badge variant={shareStateVariant(state)} data-invitation-badge={state}>
            {t(`invitation_state_${state}`)}
          </Badge>
        )}
        {open && (
          <>
            <Button
              size="sm"
              onClick={onAccept}
              disabled={busy !== undefined || step.kind === 'reading'}
              data-invitation-accept
            >
              {busy === 'accept' ? t('invitation_accepting') : t('invitation_accept')}
            </Button>
            <Button size="sm" variant="outline" onClick={onDecline} disabled={busy !== undefined} data-invitation-decline>
              {busy === 'decline' ? t('invitation_declining') : t('invitation_decline')}
            </Button>
          </>
        )}
        {placed && placed.id !== workspaceId && (
          <Button size="sm" variant="outline" onClick={() => onOpenWorkspace(placed.id)} data-invitation-open-workspace={placed.id}>
            {t('invitation_open_workspace')}
          </Button>
        )}
        {note === 'made' && (
          <Button size="sm" variant="outline" onClick={onOpen} data-invitation-open>
            {t('invitation_open_project')}
          </Button>
        )}
      </ItemActions>
    </Item>
  );
}

/** A part kind beside the repositories, in the person's language; the gear's word for one the block does not know. */
function partLabel(kind: string, t: Text): string {
  const key = `invitation_part_${kind}`;
  const said = t(key);
  return said === key || said.endsWith(`:${key}`) ? kind : said;
}
