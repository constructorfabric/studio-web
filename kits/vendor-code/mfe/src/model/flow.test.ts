// @vitest-environment node
import { describe, expect, it } from 'vitest';
import {
  failedBox,
  flowView,
  runStep,
  snapshotBranch,
  targetExists,
  type ConnectionCheck,
  type FlowInput,
} from './flow';
import { EMPTY_DRAFT, type SnapshotDraft } from './snapshots';

const OK: ConnectionCheck = { kind: 'ok', account: 'bot' };

const full: SnapshotDraft = {
  ...EMPTY_DRAFT,
  sourceConnectionId: 'gh',
  sourceRepository: 'partner/learn',
  gitRef: 'develop',
  targetOrgId: 'company',
  targetConnectionId: 'gitea',
  targetRepository: 'glasshouse/learn',
};

const input = (patch: Partial<FlowInput> = {}): FlowInput => ({
  draft: full,
  sourceCheck: OK,
  targetCheck: OK,
  run: { kind: 'idle' },
  ...patch,
});

describe('the Publish picture, while it is filled in', () => {
  it('starts with three empty boxes and Publish closed', () => {
    const v = flowView(input({ draft: EMPTY_DRAFT, sourceCheck: { kind: 'idle' }, targetCheck: { kind: 'idle' } }));
    expect([v.source.tone, v.snapshot.tone, v.target.tone]).toEqual(['empty', 'empty', 'empty']);
    expect(v.publishable).toBe(false);
  });

  it('fills a side as its fields are chosen, and checks its connection', () => {
    const picked = { ...EMPTY_DRAFT, sourceConnectionId: 'gh' };
    expect(flowView(input({ draft: picked, sourceCheck: { kind: 'checking' } })).source.tone).toBe('checking');
    expect(flowView(input({ draft: picked })).source.tone).toBe('partial');
    expect(flowView(input({ draft: { ...picked, sourceRepository: 'partner/learn' } })).source.tone).toBe('partial');
    expect(flowView(input()).source.tone).toBe('ready');
  });

  it('turns both sides green and opens Publish', () => {
    const v = flowView(input());
    expect([v.source.tone, v.snapshot.tone, v.target.tone]).toEqual(['ready', 'ready', 'ready']);
    expect(v.publishable).toBe(true);
  });

  it('turns a side red when its connection cannot be used, with the reason, and keeps Publish closed', () => {
    const v = flowView(input({ targetCheck: { kind: 'failed', reason: 'token revoked' } }));
    expect(v.target).toEqual({ tone: 'failed', reason: 'token revoked', problem: null });
    expect(v.source.tone).toBe('ready');
    expect(v.snapshot.tone).toBe('partial');
    expect(v.publishable).toBe(false);
  });

  it('says a company repository typed wrong is wrong, as it is typed', () => {
    const v = flowView(input({ draft: { ...full, targetRepository: 'no slash' } }));
    expect(v.target).toEqual({ tone: 'failed', reason: null, problem: 'target_repository' });
    expect(v.publishable).toBe(false);
    expect(flowView(input({ draft: { ...full, gitRef: 'a..b' } })).source.problem).toBe('git_ref');
  });

  it('does not open Publish until a connection answered', () => {
    expect(flowView(input({ sourceCheck: { kind: 'checking' } })).publishable).toBe(false);
    expect(flowView(input({ targetCheck: { kind: 'idle' } })).publishable).toBe(false);
  });
});

describe('the Publish picture, once sent', () => {
  it('marks the step the run is at, the ones before it done', () => {
    const at = (progress: string | null) => {
      const v = flowView(input({ run: { kind: 'running', progress } }));
      return [v.source.tone, v.target.tone, v.snapshot.tone];
    };
    expect(at('reading the connections')).toEqual(['active', 'ready', 'ready']);
    expect(at("looking for the company's repository")).toEqual(['done', 'active', 'ready']);
    expect(at('publishing partner/learn develop into glasshouse/learn')).toEqual(['done', 'done', 'active']);
    expect(flowView(input({ run: { kind: 'running', progress: null } })).publishable).toBe(false);
  });

  it('ends all green', () => {
    const v = flowView(input({ run: { kind: 'done', commit: 'abc', branch: 'main', summary: null } }));
    expect([v.source.tone, v.snapshot.tone, v.target.tone]).toEqual(['done', 'done', 'done']);
  });

  it('puts the error in the box it belongs to', () => {
    const failed = (reason: string) => flowView(input({ run: { kind: 'failed', reason } }));
    expect(failed("the vendor's connection cannot be used: 401").source).toMatchObject({ tone: 'failed' });
    expect(failed("the company Git's connection cannot be used: 403").target).toMatchObject({
      tone: 'failed',
      reason: "the company Git's connection cannot be used: 403",
    });
    expect(failed('pushing the snapshot failed: denied').target.tone).toBe('failed');
    expect(failed('the scratch directory could not be made').snapshot.tone).toBe('failed');
    expect(failed('the scratch directory could not be made').source.tone).toBe('ready');
  });

  it('reads the step and the failing box from the run', () => {
    expect(runStep(null)).toBe('source');
    expect(runStep('making glasshouse/learn')).toBe('target');
    expect(failedBox("'v9' is not a branch, tag or commit")).toBe('source');
    expect(failedBox('glasshouse/learn could not be read (x) nor made (y)')).toBe('target');
  });
});

describe('which branch a snapshot lands on', () => {
  it('is main for a repository that is not there, vendor for one that is, unknown before the look-up', () => {
    const hits = [{ id: '1', name: 'learn', full_path: 'Glasshouse/Learn', clone_url: '' }];
    expect(targetExists('glasshouse/learn', hits)).toBe('exists');
    expect(targetExists('glasshouse/learn2', hits)).toBe('missing');
    expect(targetExists('', hits)).toBe('unknown');
    expect(snapshotBranch('missing')).toBe('main');
    expect(snapshotBranch('exists')).toBe('vendor');
    expect(snapshotBranch('unknown')).toBeNull();
  });
});
