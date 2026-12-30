// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { GitSpaceRequestDto, GitSpaceStatusDto } from '@constructor-studio/mfe-shared';
import { gitSpaceView, mayAsk, stillMoving } from './gitSpace';

const request = (status: GitSpaceRequestDto['status']): GitSpaceRequestDto => ({
  organization_id: 'o1',
  organization_name: 'Acme',
  status,
  requested_by: 'u',
  requested_at: '2026-12-15T10:00:00Z',
  progress: { member_added: false },
  updated_at: '2026-12-15T10:00:00Z',
});

const status = (over: Partial<GitSpaceStatusDto>): GitSpaceStatusDto => ({
  organization_id: 'o1',
  available: true,
  connected: false,
  request: null,
  ...over,
});

describe('gitSpaceView', () => {
  it('offers the request only where the platform has an installation Git and the organization no connection', () => {
    expect(gitSpaceView(status({}))).toBe('ask');
    expect(gitSpaceView(status({ available: false }))).toBe('hidden');
    expect(gitSpaceView(status({ connected: true }))).toBe('hidden');
    expect(gitSpaceView(null)).toBe('hidden');
  });

  it("shows a request's own state, and lets a rejected one be asked again", () => {
    for (const s of ['pending', 'provisioning', 'ready', 'failed'] as const) {
      expect(gitSpaceView(status({ request: request(s) }))).toBe(s);
    }
    expect(gitSpaceView(status({ request: request('rejected') }))).toBe('rejected');
    expect(mayAsk('rejected')).toBe(true);
    expect(mayAsk('ask')).toBe(true);
    expect(mayAsk('pending')).toBe(false);
    expect(mayAsk('ready')).toBe(false);
  });

  it('reads the status again only while the space is on its way', () => {
    expect(stillMoving('pending')).toBe(true);
    expect(stillMoving('provisioning')).toBe(true);
    expect(stillMoving('ready')).toBe(false);
    expect(stillMoving('failed')).toBe(false);
  });
});
