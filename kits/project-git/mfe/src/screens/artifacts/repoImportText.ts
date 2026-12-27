import type { ScreenText } from '@constructor-studio/mfe-shared';
import { syncReasonText, type RepoImport } from '@constructor-studio/project-git-shared/artifacts/sync';

/**
 * One line per repository that did not come through, in the member's
 * language: the tab's words (`t`), with the reason in the sync engine's
 * (`syncText`, mfe-shared's `useSyncText`).
 */
export function repoImportLine(t: ScreenText, syncText: ScreenText, repo: RepoImport): string {
  const reason =
    repo.reason === null
      ? repo.status === 'cancelled'
        ? t('artifacts_reason_cancelled')
        : ''
      : syncReasonText(syncText, repo.reason);
  return t('artifacts_repo_failed', { repo: repo.repo, reason });
}

export function notComeThrough(repo: RepoImport): boolean {
  return (
    repo.status === 'failed' ||
    repo.status === 'cancelled' ||
    repo.status === 'lost' ||
    repo.status === 'unsyncable'
  );
}
