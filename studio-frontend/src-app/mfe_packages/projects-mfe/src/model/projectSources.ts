/** A picked repository as the source a project's config lists. */

import type { ProjectSource } from '@constructor-studio/mfe-shared';
import type { RepositoryPick } from './projectDraft';

/** The source a picked repository is attached as, from the wizard or from Connect source. */
export function sourceOf(pick: RepositoryPick): ProjectSource {
  return {
    connection_id: pick.connectionId,
    full_path: pick.fullPath,
    clone_url: pick.cloneUrl,
    ...(pick.defaultBranch ? { branch: pick.defaultBranch } : {}),
    share_mode: 'branch',
  };
}
