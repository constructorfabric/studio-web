/**
 * "Invitations from vendors": the company's side of a project share (ADR-0086
 * §5), above a workspace's project list (the shell's
 * `workspace.projects.content` slot; the shell names no kit). A vendor
 * organization shares a project with this organization; an owner of it
 * accepts or declines here, and Studio makes the company's "Work on vendor
 * code" project on accept.
 *
 * Each invitation names the vendor, the project, the kinds of parts offered
 * and the day it was sent. Accept answers at once; Decline asks first, since
 * a declined share stays declined. What an answer came to stays on the block
 * while it is on screen: the share's state, the company's project with a way
 * to open it once made, or the gear's refusal in the person's language.
 *
 * Read from the gear only (`GET /studio-vendor-code/v1/share-invitations`),
 * answered with `POST …/shares/{id}/accept` and `…/decline`: the calls of the
 * `project_share_invitations`, `project_share_accept` and
 * `project_share_decline` MCP tools. Only the organization's owners may read
 * the invitations: for anybody else the block draws nothing. On accept the
 * workspace's project list is read again, and again when a run ends while the
 * company's project is being made, so the project shows up in it.
 */

import React, { useCallback, useEffect, useState } from 'react';
import { apiRegistry, useMfeBridge, useQueryCache } from '@gears-frontx/react';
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
  Item,
  ItemActions,
  ItemContent,
  ItemDescription,
  ItemGroup,
  ItemTitle,
} from '@gears-frontx/ui-kit';
import {
  AccountsApiService,
  isWorkRunEnding,
  openPlace,
  useHostChrome,
  useOrganization,
  useScreenLanguage,
  useStudioEventRefresh,
  useWorkspace,
} from '@constructor-studio/mfe-shared';
import { VendorCodeApiService, type ShareAnswer } from '../../api/VendorCodeApiService';
import type { ProjectShare } from '../../api/types';
import {
  REFUSAL_KEYS,
  answerable,
  awaitingProject,
  dayText,
  notForThisPerson,
  partsSummary,
  projectNote,
  refusalOf,
  shownInvitations,
  shownState,
  type Answer,
  type Answers,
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
  /** The workspace whose project list the block sits on, to read again after an accept. */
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
  /** A company project asked to open that is not there yet, by share id. */
  const [notYet, setNotYet] = useState<Readonly<Record<string, boolean>>>({});
  const reload = useCallback(() => setReads((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const list = await api.invitations({ organizationId: org.id }).fetch({ staleTime: 0 });
        if (!live) return;
        setQuiet(false);
        setError(null);
        setRead(list?.items ?? []);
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

  /** The workspace's project list, read again through the shared cache: the company's project joins it. */
  const refreshProjects = useCallback(() => {
    if (!workspaceId) return;
    if (!apiRegistry.has(AccountsApiService)) apiRegistry.register(AccountsApiService);
    void cache.invalidate(apiRegistry.getService(AccountsApiService).getProjects({ parentId: workspaceId }));
  }, [cache, workspaceId]);

  // While a project accepted here is being made, a run's ending may be its creation.
  const waiting = read !== null && awaitingProject(read, answers);
  useStudioEventRefresh(
    (event) => waiting && isWorkRunEnding(event),
    () => {
      reload();
      refreshProjects();
    }
  );

  const answer = async (share: ProjectShare, kind: ShareAnswer) => {
    setBusy((b) => ({ ...b, [share.id]: kind }));
    let outcome: Answer;
    try {
      await api.answerShare({ shareId: share.id, organizationId: org.id, answer: kind }).fetch(undefined);
      outcome = { kind: kind === 'accept' ? 'accepted' : 'declined' };
    } catch (e) {
      outcome = { kind: 'refused', refusal: refusalOf(e) };
    }
    setAnswers((a) => ({ ...a, [share.id]: outcome }));
    setBusy((b) => {
      const next = { ...b };
      delete next[share.id];
      return next;
    });
    if (outcome.kind === 'accepted') refreshProjects();
    reload();
  };

  /** The company's project lives in a workspace the share does not name: its tenant says which. */
  const openProject = async (share: ProjectShare) => {
    const projectId = share.linked_project_id;
    if (!projectId) return;
    try {
      const project = await api.tenant({ tenantId: projectId }).fetch({ staleTime: 0 });
      const workspace = project?.parent_id;
      if (!workspace) throw new Error('the project has no workspace yet');
      setNotYet((n) => ({ ...n, [share.id]: false }));
      openPlace(bridge, { organizationId: org.id, workspaceId: workspace, projectId });
    } catch {
      // Not made yet: its creation run is still going.
      setNotYet((n) => ({ ...n, [share.id]: true }));
    }
  };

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
              {shown.map((share) => (
                <InvitationRow
                  key={share.id}
                  share={share}
                  answer={answers[share.id]}
                  busy={busy[share.id]}
                  notYet={notYet[share.id] === true}
                  language={language}
                  org={org}
                  t={t}
                  onAccept={() => void answer(share, 'accept')}
                  onDecline={() => setDeclining(share)}
                  onOpen={() => void openProject(share)}
                />
              ))}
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
    </>
  );
}

function InvitationRow({
  share,
  answer,
  busy,
  notYet,
  language,
  org,
  t,
  onAccept,
  onDecline,
  onOpen,
}: {
  share: ProjectShare;
  answer: Answer | undefined;
  busy: ShareAnswer | undefined;
  notYet: boolean;
  language: string;
  org: { id: string; name: string };
  t: Text;
  onAccept: () => void;
  onDecline: () => void;
  onOpen: () => void;
}) {
  const { vendor, project } = names(share, t);
  const parts = partsSummary(share.parts);
  const note = projectNote(share);
  const open = answerable(share, answer);
  const state = shownState(share, answer);
  const refusal = answer?.kind === 'refused' ? answer.refusal : null;
  const refusalKey = refusal?.code ? REFUSAL_KEYS[refusal.code] : undefined;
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
        {state === 'declined' && <p className={styles.note}>{t('invitation_declined_note', { vendor })}</p>}
        {note === 'made' && (
          <p className={styles.note} data-invitation-project={share.linked_project_id ?? ''}>
            {notYet ? t('invitation_project_not_yet') : t('invitation_project_made')}
          </p>
        )}
        {note === 'after_version' && <p className={styles.note}>{t('invitation_project_after_version', { vendor })}</p>}
        {note === 'not_made' && <p className={styles.note}>{t('invitation_project_not_made', { vendor })}</p>}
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
            <Button size="sm" onClick={onAccept} disabled={busy !== undefined} data-invitation-accept>
              {busy === 'accept' ? t('invitation_accepting') : t('invitation_accept')}
            </Button>
            <Button size="sm" variant="outline" onClick={onDecline} disabled={busy !== undefined} data-invitation-decline>
              {busy === 'decline' ? t('invitation_declining') : t('invitation_decline')}
            </Button>
          </>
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
