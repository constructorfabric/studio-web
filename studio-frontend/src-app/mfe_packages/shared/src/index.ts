/**
 * The public surface of this package. The `host/`, `connector/`, `errors/` and `i18n/`
 * split inside is an implementation detail — MFEs import from here.
 */

export { useHostChrome, toKitTheme, type HostChrome } from './host/useHostChrome';
export {
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION,
  STUDIO_SHARED_PROPERTY_SESSION_PROFILE,
  STUDIO_SHARED_PROPERTY_CONTEXT_SECTION,
  STUDIO_SHARED_PROPERTY_CONTEXT_WORKSPACE,
  STUDIO_SHARED_PROPERTY_CONTEXT_ARTIFACT,
  STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL,
  STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY,
  isEditorFrameUrlProperty,
  STUDIO_SHARED_PROPERTY_LIVE_EVENT,
  STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE,
} from './host/hostProperties';
export {
  isAvailableScreens,
  kitAvailable,
  typeAvailable,
  routeAvailable,
  routeRefusal,
  shellTabsOf,
  projectTabRoute,
  claimedTabRoute,
  useScreenAvailability,
  SCREEN_LANDINGS,
  EDITOR_TAB,
  REQUIRED_BROWSERS,
  type LandingMoment,
  type AvailableScreens,
  type ScreenAvailability,
  type ScreenRefusal,
  type ShellTab,
} from './host/screens';
export { landingRoute, useLandingRoute } from './host/landing';
export { STUDIO_MFE_ENTRY_IFRAME } from './host/hostTypes';
export { projectPlaceOf, pullRequestAddress, type ProjectPlace } from './host/addresses';
export {
  STUDIO_ACTION_CONTEXT_PUBLISH,
  STUDIO_ACTION_WORKSPACES_PUBLISH,
  STUDIO_ACTION_ARTIFACT_OPEN,
  STUDIO_ACTION_NOTIFY,
  STUDIO_ACTION_SCREEN_OPEN,
  screenView,
  STUDIO_ACTION_PLACE_OPEN,
  openScreen,
  openPlace,
  type StudioPlace,
  STUDIO_ARTIFACT_KIND_PATTERN,
  STUDIO_NOTICE_KINDS,
  STUDIO_EXTENSION_WORKSPACE_CREATE,
  STUDIO_EXTENSION_CONNECTION_CREATE,
  STUDIO_EXTENSION_PROJECT_SOURCES_CONNECT,
  isStudioArtifactKind,
  sendToHost,
  openOverlay,
  closeOverlay,
  requestFromHost,
  type HostAction,
  type StudioNotice,
  type StudioArtifact,
  type StudioArtifactKind,
  type StudioArtifactRequest,
} from './host/hostActions';
export { requestOpenArtifact, type OpenableArtifact } from './host/openArtifact';
export {
  STUDIO_ACTION_CHAIN_DONE,
  STUDIO_ACTION_CHAIN_FAILED,
  createChainOutcomes,
  type ChainOutcomes,
} from './host/chainOutcome';
export { useNotify } from './host/useNotify';
export {
  KitContentSlot,
  KIT_CONTENT_SLOT_EVENT,
  KIT_CONTENT_CHANGED_EVENT,
  KIT_CONTENT_SHOWN_EVENT,
  useKitContentChanges,
  type KitContentSlotName,
  type KitContentSlotProps,
} from './host/KitContentSlot';
export { OverviewSideNote, OverviewSideSection, overviewSideClasses, type OverviewSideSectionProps } from './overview/OverviewSideSection';
export {
  BUILT_PREVIEWS_DIR,
  BUILT_PREVIEWS_INDEX,
  builtPreviewsOf,
  forgetBuiltPreviews,
  isPicture,
  loadScreenPreviews,
  newestBuild,
  pictureFor,
  type ScreenPreview,
} from './host/screenPreviews';
export {
  MFE_PREFERENCE_KEY,
  MFE_PREFERENCE_MAX_LENGTH,
  STUDIO_ACTION_PREFERENCE_SET,
  STUDIO_SHARED_PROPERTY_UI_PREFERENCES,
  useHostPreference,
} from './host/preferences';
export { STUDIO_ACTION_INBOX_COUNT, reportInboxCount } from './host/inboxCount';
export { StudioMfeLifecycle } from './mfe/StudioMfeLifecycle';
export { authShared } from './auth/authShared';
export {
  STUDIO_CHANNEL_HEADER,
  STUDIO_CHANNEL_UI,
  STUDIO_CLIENT_HEADER,
  STUDIO_CLIENT_PORTAL,
  withPortalLabels,
} from './auth/authTransportCore';
export {
  clearSharedAuthSession,
  publishSharedAuthSession,
  readSharedAuthSession,
  type SharedAuthSessionAccessor,
} from './auth/sharedAuthSession';
export { prewarmShadowStyles } from './mfe/shadowStyles';
export { anchorKitThemeOnShadowHost } from './mfe/anchorKitThemeOnShadowHost';
export {
  OrganizationProvider,
  useOrganization,
  useOrganizationId,
  type OrganizationRef,
  type OrganizationState,
} from './host/organization';
export {
  WorkspaceProvider,
  useWorkspace,
  type WorkspaceRef,
  type WorkspaceState,
} from './host/workspace';

export {
  ConnectorsApiService,
  CONNECTORS_API_BASE_URL,
  REPOSITORY_PAGE_LIMIT,
  connectionsPath,
  connectionTestPath,
  gitSpacePath,
  gitSpaceRequestsPath,
  repositoriesPath,
  sendMessagePath,
  targetsPath,
  type ConnectionsParams,
  type ConnectionTestParams,
  type RepositoriesParams,
  type SendMessageParams,
  type TargetsParams,
} from './connector/ConnectorsApiService';
export {
  SIGN_IN_CALLBACK_PATH,
  callbackParams,
  rememberSignInReturn,
  takeSignInReturn,
  type CallbackParams,
} from './connector/connectionSignIn';
export {
  projectConnectionsParams,
  useSourceConnections,
  type ConnectionsView,
  type SourceProvider,
} from './connector/useSourceConnections';
export { providerIconUrl } from './connector/providerIcon';
export type {
  ConnectionDto,
  ConnectionListDto,
  ConnectionTestDto,
  CreateConnectionBody,
  GitSpaceDecisionBody,
  GitSpaceInstallationDto,
  GitSpaceProgressDto,
  GitSpaceRequestDto,
  GitSpaceRequestListDto,
  GitSpaceSettingsBody,
  GitSpaceSettingsDto,
  GitSpaceStatus,
  GitSpaceStatusDto,
  NotifyTargetDto,
  NotifyTargetListDto,
  ProviderDto,
  ProviderFieldDto,
  ProviderListDto,
  RemoteRepoDto,
  RemoteRepoListDto,
  SendMessageBody,
  SentMessageDto,
} from './connector/connectorTypes';

export {
  parseProblemDetails,
  refusalFrom,
  refusalReason,
  refusalText,
  violationOfType,
  type ProblemDetails,
  type Refusal,
  type Violation,
} from './errors/problemDetails';

export {
  AccountsApiService,
  ACCOUNTS_API_BASE_URL,
  type CreateTenantBody,
} from './accounts/AccountsApiService';
export {
  TenantRemovalApiService,
  ORGANIZATIONS_API_BASE_URL,
  confirmsName,
  organizationRemovalPath,
  projectRemovalPath,
  workspaceRemovalPath,
} from './accounts/TenantRemovalApiService';
export {
  TENANT_TYPES,
  CHILDREN_PAGE_LIMIT,
  type Tenant,
  type TenantStatus,
  type Page,
  type Me,
  type User,
  type MetadataEntry,
} from './accounts/accountsTypes';
export {
  childrenPath,
  childrenOfTypePath,
  mePath,
  organizationsPath,
  projectsPath,
  tenantMetadataPath,
  tenantPath,
  tenantUserPath,
  tenantsPath,
  workspacesPath,
} from './accounts/accountsPaths';
export { isNotFound, orNullOnNotFound, responseStatus } from './errors/notFound';
export {
  loadScreenTranslations,
  useEverLoaded,
  type TranslationModule,
  type TranslationModules,
} from './i18n/screenTranslations';
export {
  createScreenTranslations,
  createText,
  screenText,
  type ScreenText,
} from './i18n/screenText';
export { useScreenLanguage } from './i18n/screenLanguage';
export { errorMessage } from './errors/message';
export { typeAbsence, type TypeAbsence } from './errors/typeAbsent';
export { kitAbsent, KIT_NOT_INSTALLED, type KitAbsence } from './errors/kitAbsent';
export {
  PROJECT_CONFIG_TYPE,
  type ProjectConfig,
  type ProjectMode,
  type ProjectSource,
  type ProjectStatus,
} from './project/projectConfig';
export { checkoutDirectory, sessionSources, type SessionSource } from './project/sessionSources';
export { projectConfigQuery, useProjectConfig, type ProjectConfigState } from './project/useProjectConfig';
export {
  branchNameProblem,
  repositoryHost,
  repositoryKey,
  sameRepository,
  withBranch,
  withShareMode,
  withSources,
  withoutSource,
  type ShareMode,
} from './project/projectSources';
export { writeProjectSources } from './project/writeProjectSources';
export { noteSourcesAttached, sourcesAttachedInTab } from './project/sourcesAttached';
export {
  SOURCE_FACTS_CHANGED_EVENT,
  publishSourceFacts,
  sourceFactsOf,
  usePublishSourceFacts,
  useSourceFacts,
  withdrawSourceFacts,
  type SourceFact,
  type SourceFactColumn,
  type SourceFactRow,
} from './project/sourceFacts';
export {
  PROJECT_DOCUMENTS_CHANGED_EVENT,
  projectDocumentsOf,
  shareProjectDocuments,
  useSharedProjectDocuments,
  useShareProjectDocuments,
  withdrawProjectDocuments,
  type ProjectDocumentsShare,
  type SharedDocument,
} from './project/projectDocuments';
export {
  handOffSource,
  sourceHandoffKey,
  takeSourceHandoff,
  useSourceHandoff,
  type SourceHandoff,
} from './project/sourceHandoff';
export {
  NO_PROJECT_SCOPE,
  createProjectScope,
  scopeSubscription,
  type ProjectScope,
  type ProjectScopeHolder,
  type ProjectScopeSource,
} from './project/projectScope';
export {
  StudioEventsApiService,
  STUDIO_EVENTS_API_BASE_URL,
  organizationOfStreamUrl,
  type StudioEvent,
  type StudioEventPage,
  type StudioRunEvent,
} from './tasks/StudioEventsApiService';
export {
  StudioTasksApiService,
  STUDIO_TASKS_API_BASE_URL,
  type RunsParams,
  type StudioRun,
  type StudioRunList,
  type StudioRunState,
} from './tasks/StudioTasksApiService';
export { isRunSettled, runCount, runUpdateFromRun, type RunUpdate } from './tasks/runs';
export {
  LIVE_REFRESH_DELAY_MS,
  domainChanged,
  isRunEvent,
  isRunEnding,
  isRunEndingFor,
  isRunTransition,
  isStudioEvent,
  isWorkRunEnding,
  runProjectId,
  useLiveStudioEvent,
  useStudioEventRefresh,
} from './tasks/liveEvents';
export {
  applyClient,
  EMPTY_LIST_STATE,
  nextSort,
  readListState,
  URL_CHANGE_EVENT,
  useListState,
  writeListState,
  type ClientFilter,
  type ClientResult,
  type ClientSpec,
  type ListControls,
  type ListState,
  type SortDir,
  type SortState,
} from './lists/listState';
export {
  createRunFollower,
  readCursor,
  type RunFollower,
  type RunFollowerOptions,
} from './tasks/followRuns';
// Polling that rests while the tab is hidden.
export {
  isPageHidden,
  pollWhileVisible,
  runWhenVisible,
  usePollWhileVisible,
  type PollWhileVisibleOptions,
} from './polling/pollWhileVisible';
export {
  DerivedViewStrip,
  agoText,
  isComputing,
  useDerivedViewPoll,
  viewCommits,
  type DerivedViewInput,
  type DerivedViewLabels,
  type DerivedViewState,
} from './derived/derivedView';

// The Studio domain model at run time (ADR-0066): the shell's model tabs and
// the generic screens that list a type's objects.
export {
  ancestorsOf,
  fieldsOfModel,
  kindOf,
  modelOf,
  relationTarget,
  relationsOfModel,
  type DomainFieldKind,
  type DomainModel,
  type GtsCatalog,
  type GtsId,
  type ModelEntity,
  type ModelField,
  type ModelProperty,
  type ModelRelation,
} from './domain/runtime';
export {
  GENERIC_SECTION_PREFIX,
  SHOWS,
  TAB_LEVELS,
  WORKSPACE_SETTINGS_TYPE,
  genericSection,
  genericTabName,
  hiddenToSave,
  isTabLevel,
  levelSettingsType,
  modelTabs,
  parseHiddenTabs,
  shownTabs,
  withHiddenTabs,
  type ModelTab,
  type TabLevel,
} from './domain/levelTabs';
export {
  LIST_PAGE,
  QUERY_MAX_LIMIT,
  SELF_KEY,
  SYSTEM_BUCKET,
  attributesWrite,
  inputValue,
  listQuery,
  nextSort as nextQuerySort,
  objectQuery,
  parsedValue,
  readableFields,
  selfQuery,
  shownValue,
  tableColumns,
  type DomainAggregate,
  type DomainBucket,
  type DomainGroup,
  type DomainMutation,
  type DomainMutationResult,
  type DomainOperation,
  type DomainOrderBy,
  type DomainQueryRequest,
  type DomainQueryResult,
  type DomainQueryRow,
  type DomainRowSet,
  type DomainSelection,
  type DomainFieldOf,
  type DomainIncludeOf,
  type DomainOrderByOf,
  type DomainQueryOf,
  type DomainResultOf,
  type DomainRowOf,
  type DomainSelectionOf,
  type DomainValueOf,
  type SortDirection,
  type SortState as QuerySortState,
} from './domain/domainQuery';
// The generated model the typed query reads (scripts/gen-domain-client.mjs).
export type { DomainEntities, DomainEntity, DomainRelations } from './domain/model.gen';
export {
  DomainModelApiService,
  DOMAIN_MODEL_API_BASE_URL,
  type DomainTypesResponse,
} from './domain/DomainModelApiService';

// The data layer: one gateway convention, every-page reads, the domain model as cached data.
export {
  DEFAULT_STALE_TIME_MS,
  GATEWAY_BASE_URL,
  GatewayApiService,
  gateway,
  gatewayKey,
  invalidateGateway,
  withQuery,
  type InvalidatingCache,
} from './data/gateway';
// A POST that starts work carries a key, so a resend is the same intent.
export { IDEMPOTENCY_KEY_HEADER, IdempotencyKeyPlugin } from './data/idempotencyKeyPlugin';
export {
  fetchAllCursorPages,
  fetchAllPages,
  useAllPages,
  type AllPages,
  type AllPagesOptions,
  type CursorPage,
  type OffsetPage,
} from './data/pages';
export {
  DOMAIN_MODEL_PATH,
  DOMAIN_TYPES_STALE_TIME_MS,
  PageCursors,
  domainMutate,
  domainObjectsKey,
  domainQuery,
  domainQuerySend,
  domainTypes,
  domainTypesPath,
  fetchDomainAll,
  invalidateDomainObjects,
  invalidateDomainTypes,
  useDomainQuery,
  useDomainTypes,
  type DomainCache,
  type PagedQuery,
} from './data/domain';
export {
  invalidateOrganizationVendor,
  organizationVendor,
  organizationVendorPath,
} from './data/organizationVendor';
export { SHARED_FRESH_MS, freshness } from './data/freshness';
// People and teams (people-mfe, team-mfe).
export * from './people';

export { onFrameMessage } from './frames/frameMessages';
// A list on the kit's DataGrid (#1076) has its own entry, `@constructor-studio/mfe-shared/grid`
// (`grid.ts`), so importing this one does not load the kit's DataGrid. The themed
// root a popup portals into needs no grid, so it is here too.
export { useThemedRoot } from './lists/grid/useThemedRoot';
