/**
 * The prototype's client calls the Project domain model tab made (src/api.ts at
 * 00828880), with its names and arguments minus the bearer (it travels with
 * `authShared()`), over `DomainModelApiService`. Every read asks the server
 * again — the tab reads after each write, as the prototype's did — except
 * the model, its glossary and the build estimate, shared for a few seconds
 * unless asked `fresh` (`SHARED_FRESH_MS`).
 */

import { apiRegistry } from '@gears-frontx/react';
import { fetchAllPages } from '@constructor-studio/mfe-shared';
import { DomainModelApiService, type ReviewItem } from './DomainModelApiService';
import type { GlossaryDocRow, KitInstallation, SpecModelEntityEdit, SpecModelSentence } from './types';

export * from './types';
export type { ReviewItem } from './DomainModelApiService';

const svc = (): DomainModelApiService => apiRegistry.getService(DomainModelApiService);

const FRESH = { staleTime: 0 };

/**
 * The model, its glossary and the build estimate are heavy reads (the model
 * store and every document behind it), asked by this screen and the Issues
 * screen alike: a read within this long of the last answer shares it (and a
 * read in flight is joined), unless the caller asks `fresh` — after a write
 * or once a build has ended.
 */
export const SHARED_FRESH_MS = 15_000;
const SHARED = { staleTime: SHARED_FRESH_MS };
const freshness = (fresh?: boolean) => (fresh ? FRESH : SHARED);

/** A page of kit installations at most; the prototype walked every page. */
const KIT_PAGE = 100;

export const dmApi = {
  specModel: (projectId: string, fresh?: boolean) => svc().specModel({ projectId }).fetch(freshness(fresh)),
  /** The running or last build alone: polled while one runs, instead of the whole model. */
  specModelBuild: (projectId: string) => svc().buildState({ projectId }).fetch(FRESH),
  /** `key`: the key the person picked (`GET /studio-llm/v1/keys`); absent is the first they have. */
  startSpecModelBuild: (projectId: string, path?: string, key?: string) =>
    svc()
      .startBuild()
      .fetch({ project_id: projectId, ...(path ? { path } : {}), ...(key ? { key } : {}) }),
  specModelBuildEstimate: (projectId: string, path?: string, fresh?: boolean) =>
    svc().buildEstimate({ projectId, path }).fetch(freshness(fresh)),

  specModelUploads: (projectId: string) => svc().uploads({ projectId }).fetch(FRESH),
  uploadSpecModelSource: (projectId: string, name: string, content: string) =>
    svc().upload().fetch({ project_id: projectId, name, content }),
  removeSpecModelUpload: (projectId: string, uploadId: string) => svc().removeUpload(projectId, uploadId).fetch(undefined),

  specModelReviews: (projectId: string) => svc().reviews({ projectId }).fetch(FRESH),
  reviewSpecModelFacts: (projectId: string, items: ReviewItem[]) =>
    svc().review().fetch({ project_id: projectId, items }),

  specRequirements: (projectId: string) => svc().requirements({ projectId }).fetch(FRESH),
  requirementTrace: (projectId: string) => svc().trace({ projectId }).fetch(FRESH),
  relatedRequirements: (projectId: string) => svc().related({ projectId }).fetch(FRESH),
  workLinks: (projectId: string) => svc().work({ projectId }).fetch(FRESH),
  specModelCheckMethods: (projectId: string, kits: string[]) => svc().checkMethods({ projectId, kits }).fetch(FRESH),

  saveSpecModelEntity: (projectId: string, entity: SpecModelEntityEdit) => svc().saveEntity(projectId).fetch(entity),

  glossary: (projectId: string, fresh?: boolean) => svc().glossary({ projectId }).fetch(freshness(fresh)),
  glossaryDocument: (projectId: string) => svc().glossaryDocument({ projectId }).fetch(FRESH),
  decideGlossaryEntry: (projectId: string, key: string, decision: { name: string | null; alias_of: string | null }) =>
    svc()
      .decideGlossaryEntry()
      .fetch({ project_id: projectId, key, ...decision }),
  decideGlossaryDistinct: (projectId: string, a: string, b: string) =>
    svc().decideGlossaryDistinct().fetch({ project_id: projectId, a, b }),
  proposeGlossaryRename: (projectId: string, from: string, to: string) =>
    svc().proposeGlossaryRename(projectId).fetch({ from, to }),
  proposeGlossaryDocument: (projectId: string, rows: GlossaryDocRow[]) =>
    svc().proposeGlossaryDocument().fetch({ project_id: projectId, rows }),

  proposeSpecModelSentence: (projectId: string, proposal: SpecModelSentence) =>
    svc().proposeSentence(projectId).fetch(proposal),
  proposeSpecModelFile: (projectId: string, path: string, content: string, title: string) =>
    svc().proposeFile().fetch({ project_id: projectId, path, content, title }),
  createProjectDocument: (
    workspaceId: string,
    projectId: string,
    body: { type_key: string; title: string; content?: string }
  ) => svc().createProjectDocument(workspaceId, projectId).fetch(body),

  // The organization on screen is an argument (`orgId`), read from the scope by the caller.
  productFindings: (projectId: string, orgId: string | null) => svc().productFindings({ projectId, orgId }).fetch(FRESH),
  projectPlan: (projectId: string, orgId: string | null) => svc().projectPlan({ projectId, orgId }).fetch(FRESH),
  gearboxCatalogue: (orgId: string | null) => svc().gearboxCatalogue({ orgId }).fetch(FRESH),

  /** Every installation of the project, page by page, as the prototype's `requestAllPages` read them. */
  kitInstallations: async (projectId: string): Promise<{ items: KitInstallation[] }> => {
    const read = await fetchAllPages<KitInstallation>(
      (offset) => svc().kitInstallations({ projectId, offset }).fetch(FRESH),
      { pageSize: KIT_PAGE }
    );
    return { items: read.items };
  },
};

export type DomainModelApi = typeof dmApi;
