import { describe, expect, it } from 'vitest';
import type { ProjectShare } from '../api/types';
import {
  answerable,
  awaitingProject,
  dayText,
  notForThisPerson,
  partsSummary,
  projectNote,
  refusalOf,
  shownInvitations,
  shownState,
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
