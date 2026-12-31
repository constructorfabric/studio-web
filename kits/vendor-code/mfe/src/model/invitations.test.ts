// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { ProjectShare, ShareWorkspacePlan } from '../api/types';
import {
  acceptBody,
  acceptStep,
  acceptedInto,
  answerable,
  awaitingProject,
  dayText,
  notForThisPerson,
  openMissOf,
  partsSummary,
  projectNote,
  readReceived,
  refusalOf,
  placeReady,
  shownInvitations,
  shownState,
  workspaceNote,
} from './invitations';

const share = (id: string, over: Partial<ProjectShare> = {}): ProjectShare => ({
  id,
  side: 'company',
  vendor_organization_id: 'vendor',
  vendor_name: 'Acme',
  project_name: 'Shop',
  company_organization_id: 'company',
  state: 'invited',
  parts: [],
  invited_by: 'someone',
  invited_at: '2026-12-01T10:00:00Z',
  updated_at: '2026-12-01T10:00:00Z',
  whole_project: true,
  private: true,
  ...over,
});

const refused = (status: number, data: unknown) => ({ message: 'Request failed', response: { status, data } });

describe('the invitations the block lists', () => {
  it('lists those waiting for an answer, and those answered from it, in the gear\'s order', () => {
    const shares = [
      share('a'),
      share('b', { state: 'accepted' }),
      share('c', { state: 'declined' }),
      share('d', { state: 'revoked' }),
      share('e'),
    ];
    expect(shownInvitations(shares, {}).map((s) => s.id)).toEqual(['a', 'e']);
    expect(shownInvitations(shares, { b: { kind: 'accepted' }, d: { kind: 'refused', refusal: { code: 'SHARE_REVOKED', text: 'x' } } }).map((s) => s.id)).toEqual(['a', 'b', 'd', 'e']);
  });

  it('may be answered while invited and not answered from the block; a refused answer may be tried again', () => {
    expect(answerable(share('a'), undefined)).toBe(true);
    expect(answerable(share('a'), { kind: 'refused', refusal: { code: null, text: 'down' } })).toBe(true);
    expect(answerable(share('a'), { kind: 'accepted' })).toBe(false);
    expect(answerable(share('a', { state: 'revoked' }), { kind: 'refused', refusal: { code: 'SHARE_REVOKED', text: '' } })).toBe(false);
  });

  it("shows the answer given until the list says so itself, then the share's state", () => {
    expect(shownState(share('a'), undefined)).toBe('invited');
    expect(shownState(share('a'), { kind: 'accepted' })).toBe('accepted');
    expect(shownState(share('a'), { kind: 'declined' })).toBe('declined');
    expect(shownState(share('a', { state: 'revoked' }), { kind: 'accepted' })).toBe('revoked');
  });

  it('reads every page of the received shares, so an old invitation behind answered ones is not lost', async () => {
    const all = [share('a', { state: 'accepted' }), share('b', { state: 'declined' }), share('c')];
    const offsets: number[] = [];
    const read = (offset: number) => {
      offsets.push(offset);
      return Promise.resolve({ items: all.slice(offset, offset + 2), total: all.length });
    };

    expect((await readReceived(read)).map((s) => s.id)).toEqual(['a', 'b', 'c']);
    expect(offsets).toEqual([0, 2]);
  });
});

describe('what a share offers', () => {
  it('counts the repositories and names each other kind once, in order', () => {
    expect(
      partsSummary([
        { kind: 'repository' },
        { kind: 'specifications' },
        { kind: 'repository' },
        { kind: 'dependency-map' },
        { kind: 'specifications' },
      ])
    ).toEqual({ repositories: 2, others: ['specifications', 'dependency-map'] });
    expect(partsSummary([])).toEqual({ repositories: 0, others: [] });
  });
});

describe("the company's project", () => {
  it('is made once the gear names it; before, it waits for a version or for the next one', () => {
    expect(projectNote(share('a'))).toBeNull();
    expect(projectNote(share('a', { state: 'accepted', linked_project_id: 'p' }))).toBe('made');
    expect(projectNote(share('a', { state: 'accepted', latest_version: null }))).toBe('after_version');
    expect(projectNote(share('a', { state: 'accepted', latest_version: 1 }))).toBe('not_made');
  });

  it('is not there yet only when its read finds no such project; any other failure is shown as it is', () => {
    expect(openMissOf(refused(404, {}))).toEqual({ kind: 'not_yet' });
    expect(openMissOf(refused(503, { detail: 'accounts are down' }))).toEqual({
      kind: 'unread',
      reason: 'accounts are down',
    });
    expect(openMissOf(refused(403, {})).kind).toBe('unread');
    expect(openMissOf(new Error('Network Error'))).toEqual({ kind: 'unread', reason: 'Network Error' });
  });

  it('is awaited only after an accept from the block, and not while no version is published', () => {
    const made = share('a', { state: 'accepted', linked_project_id: 'p', latest_version: 1 });
    expect(awaitingProject([made], {})).toBe(false);
    expect(awaitingProject([made], { a: { kind: 'accepted' } })).toBe(true);
    expect(awaitingProject([share('a', { state: 'accepted' })], { a: { kind: 'accepted' } })).toBe(false);
    expect(awaitingProject([share('a', { state: 'declined' })], { a: { kind: 'declined' } })).toBe(false);
  });
});

describe('refusals', () => {
  it('draws nothing for anybody but an owner, an ended session or a missing route', () => {
    expect(notForThisPerson(refused(403, { context: { reason: 'NOT_AN_OWNER' } }))).toBe(true);
    expect(notForThisPerson(refused(401, {}))).toBe(true);
    expect(notForThisPerson(refused(404, {}))).toBe(true);
    expect(notForThisPerson(refused(503, { detail: 'down' }))).toBe(false);
    expect(notForThisPerson(new Error('network'))).toBe(false);
  });

  it("takes the reason a permission refusal names, with the gear's words", () => {
    expect(refusalOf(refused(403, { detail: 'not an owner', context: { reason: 'NOT_AN_OWNER' } }))).toEqual({
      code: 'NOT_AN_OWNER',
      text: 'not an owner',
    });
  });

  it("takes the kind a precondition violation names, with its sentence", () => {
    const answered = refused(400, {
      detail: 'Operation precondition not met',
      context: { violations: [{ type: 'SHARE_ANSWERED', subject: 'share', description: 'the share was accepted already' }] },
    });
    expect(refusalOf(answered)).toEqual({ code: 'SHARE_ANSWERED', text: 'the share was accepted already' });
    const revoked = refused(400, { context: { violations: [{ type_: 'SHARE_REVOKED', description: 'revoked' }] } });
    expect(refusalOf(revoked).code).toBe('SHARE_REVOKED');
  });

  it("keeps the gear's words when it names no reason", () => {
    expect(refusalOf(refused(503, { detail: 'AUDIT_UNAVAILABLE: the audit could not keep the step' }))).toEqual({
      code: null,
      text: 'AUDIT_UNAVAILABLE: the audit could not keep the step',
    });
    expect(refusalOf(new Error('network down'))).toEqual({ code: null, text: 'network down' });
  });
});

describe('the day an invitation was sent', () => {
  it("is written in the person's language, and left as it is when it is no date", () => {
    expect(dayText('2026-12-01T10:00:00Z', 'en')).toContain('2026');
    expect(dayText('not a date', 'en')).toBe('not a date');
  });
});

describe('where an accepted project goes', () => {
  const plan = (over: Partial<ShareWorkspacePlan> = {}): ShareWorkspacePlan => ({
    workspace: null,
    default_name: 'Acme — projects',
    workspaces: [{ id: 'ws-1', name: 'Default', created: false }],
    ...over,
  });

  it('accepts at once into the vendor workspace the gear names', () => {
    const vendors = { id: 'ws-2', name: 'Acme work', found_by: 'marker' as const, created: false };
    expect(acceptStep({ kind: 'read', plan: plan({ workspace: vendors }) })).toEqual({ kind: 'into', workspace: vendors });
  });

  it('asks where when the company has no workspace of the vendor, and waits for the plan', () => {
    expect(acceptStep({ kind: 'read', plan: plan() }).kind).toBe('ask');
    expect(acceptStep(undefined).kind).toBe('reading');
    // Unread: the gear decides, as it does for an agent.
    expect(acceptStep({ kind: 'failed' }).kind).toBe('direct');
  });

  it('sends a new name trimmed, or the workspace chosen', () => {
    expect(placeReady({ kind: 'new', name: '  ' })).toBe(false);
    expect(placeReady({ kind: 'new', name: 'x'.repeat(256) })).toBe(false);
    expect(placeReady({ kind: 'new', name: ' Acme — проекты ' })).toBe(true);
    expect(placeReady({ kind: 'existing', id: '' })).toBe(false);
    expect(acceptBody({ kind: 'new', name: ' Acme — проекты ' })).toEqual({ workspace_name: 'Acme — проекты' });
    expect(acceptBody({ kind: 'existing', id: 'ws-1' })).toEqual({ workspace_id: 'ws-1' });
  });

  it('says the workspace an accept put the project in', () => {
    expect(workspaceNote({ kind: 'accepted', workspace: { id: 'w', name: 'Acme — projects', created: true } })).toEqual({
      key: 'invitation_workspace_made',
      workspace: 'Acme — projects',
      id: 'w',
    });
    expect(workspaceNote({ kind: 'accepted', workspace: { id: 'w', name: 'Default', created: false } })?.key).toBe(
      'invitation_workspace_used'
    );
    expect(workspaceNote({ kind: 'accepted' })).toBeNull();
    expect(workspaceNote({ kind: 'declined' })).toBeNull();
  });

  it('names the workspaces the accepts sent a project to, whose lists are read again', () => {
    expect(
      acceptedInto({
        a: { kind: 'accepted', workspace: { id: 'ws-acme', name: 'Acme — projects', created: true } },
        b: { kind: 'accepted' },
        c: { kind: 'declined' },
        d: { kind: 'refused', refusal: { code: null, text: 'down' } },
      })
    ).toEqual(['ws-acme']);
  });
});
