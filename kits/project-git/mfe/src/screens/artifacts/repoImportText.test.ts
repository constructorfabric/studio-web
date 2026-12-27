import { describe, expect, it } from 'vitest';
import { screenText, type Refusal } from '@constructor-studio/mfe-shared';
import type { RepoImport, RepoImportStatus } from '@constructor-studio/project-git-shared/artifacts/sync';
import { notComeThrough, repoImportLine } from './repoImportText';

const t = screenText((key, params) => (params ? `${params.repo}: ${params.reason}` : `<${key}>`), 'en');
/** The sync engine's dictionary (mfe-shared's `useSyncText`), apart from the tab's. */
const syncText = screenText((key) => `[${key}]`, 'en');

function row(status: RepoImportStatus, reason: Refusal | null = null): RepoImport {
  return {
    repo: 'acme/api',
    runId: 'r-1',
    status,
    phase: null,
    summary: null,
    reason,
    lastError: null,
    stored: 0,
    cancelling: false,
    refusal: null,
  };
}

describe('repoImportLine', () => {
  it("says the sync engine's own reason in its words, in the member's language", () => {
    const line = repoImportLine(t, syncText, row('failed', { kind: 'i18n', key: 'artifacts_reason_request_failed' }));
    expect(line).toBe('acme/api: [artifacts_reason_request_failed]');
  });

  it("says the provider's reason as it was said", () => {
    expect(repoImportLine(t, syncText, row('failed', { kind: 'provider', text: 'rate limited' }))).toBe('acme/api: rate limited');
  });

  it('says a cancelled sync with no reason was cancelled, not failed', () => {
    expect(repoImportLine(t, syncText, row('cancelled'))).toBe('acme/api: <artifacts_reason_cancelled>');
  });

  it('says no reason when a failed sync has none', () => {
    expect(repoImportLine(t, syncText, row('failed'))).toBe('acme/api: ');
  });
});

describe('notComeThrough', () => {
  it.each<[RepoImportStatus, boolean]>([
    ['queued', false],
    ['running', false],
    ['succeeded', false],
    ['failed', true],
    ['cancelled', true],
    ['lost', true],
    ['unsyncable', true],
  ])('is %s → %s', (status, expected) => {
    expect(notComeThrough(row(status))).toBe(expected);
  });
});
