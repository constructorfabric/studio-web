/**
 * The wire shapes of studio-product's assembly routes
 * (`@constructor-studio/project-product-shared/assembly/types`): the strategy a project's
 * product is assembled by (ADR-0072, ADR-0074), and the gear matches a service
 * strategy runs over the project's specifications
 * (docs/design/product-gear-match.md). The Project product kit's assembly
 * panel and the Gears matcher kit's screens read the same answers.
 */

/** A strategy's id as its kit declares it: `spec_mapping`, `gears_matcher`, or an organization's kit's own (ADR-0074). */
export type StrategyId = string;

/** What a product is assembled by: a strategy, or `manual` where none can be used. */
export type StrategyUsed = StrategyId | 'manual';

/** A strategy a kit that applies provides. */
export interface StrategyKit {
  id: StrategyId;
  name: string;
  description: string;
  /** The kit that provides it. */
  kit: string;
  /** The contract of the service that runs it (`gears-matcher/v1`); null for `spec_mapping`. */
  service?: string | null;
  /** It can be used now; else `reason` says why. */
  offered: boolean;
  reason?: string | null;
}

/**
 * `GET /project-assembly-strategy?project_id=` (a project's) and
 * `GET /assembly-strategy` (the organization's default).
 */
export interface AssemblyStrategy {
  organization_id: string;
  project_id?: string | null;
  /** What is used; `manual` where no strategy can be. */
  strategy: StrategyUsed;
  /** What the settings ask for. */
  chosen: StrategyUsed;
  source: 'project' | 'organization' | 'studio';
  /** The project's own choice; null: it follows the organization's default. */
  project?: StrategyId | null;
  /** The organization's default; null: what the installed kits make it. */
  organization_default?: StrategyId | null;
  fallback?: { code: string; reason: string } | null;
  gears_matcher: {
    kit_installed?: boolean | null;
    configured: boolean;
    missing?: string | null;
    offered: boolean;
  };
  /** The strategies the kits that apply provide; empty: the product is assembled by hand. */
  strategies: StrategyId[];
  /** The same, with names and whether each can be used now (absent from an older server). */
  strategy_kits?: StrategyKit[];
  settable: boolean;
  may_set_default: boolean;
}

/** `PUT /project-assembly-strategy` and `PUT /assembly-strategy`: `null` follows the default. */
export interface StrategyChoiceBody {
  strategy: StrategyId | null;
}

export type GearMatchState = 'queued' | 'running' | 'cancelling' | 'succeeded' | 'partial' | 'failed' | 'cancelled';

export type Coverage = 'covered' | 'partial' | 'gap' | 'clarification_needed' | 'not_assessed';

/** What a member decided about a requirement no gear covers: no gear can answer it, or wait until it is built. */
export type RequirementDecision = 'not_a_gear' | 'deferred';
/** Every value a decision can be saved with: on a gear, or on a requirement itself. */
export type GearMatchDecision = 'accepted' | 'rejected' | 'undecided' | RequirementDecision;

export type MatchAction = 'propose' | 'review' | 'create_gear' | 'answer' | 'rerun' | 'none';

export interface GearMatchTotals {
  requirements: number;
  covered: number;
  partial: number;
  gap: number;
  clarification_needed: number;
  not_assessed: number;
}

/** One run of a match, as `GET /gear-matches` lists them. */
export interface GearMatchItem {
  match_id: string;
  run_id?: string | null;
  state: GearMatchState | string;
  requested_by: string;
  created_at: string;
  finished_at?: string | null;
  matcher_run_id?: string | null;
  totals?: GearMatchTotals | null;
  progress?: { requirements_done?: number | null; requirements_total?: number | null } | null;
  error?: string | null;
}

export interface GearMatchCandidate {
  gear_id: string;
  pick: string;
  name?: string | null;
  verdict: string;
  confidence?: number | null;
  role: string;
  evidence: string;
  covers: string;
  missing: string;
  rationale: string;
  in_code?: boolean | null;
  listed?: string | null;
  proposed: boolean;
  decision?: 'accepted' | 'rejected' | string | null;
}

export interface GearMatchRequirement {
  requirement_id: string;
  kind: string;
  coverage: Coverage | string;
  confidence?: number | null;
  low_confidence: boolean;
  /** The PRD line starts `Planned.`: not built yet, so a gap is expected. */
  planned?: boolean;
  /** A member's decision on the requirement itself, kept with the project. */
  decision?: RequirementDecision | null;
  extracted: boolean;
  reason: string;
  gear_provides: string;
  remaining_work: string;
  action: MatchAction | string;
  candidates: GearMatchCandidate[];
  passage?: { path: string; line: number; text: string } | null;
}

export interface GearMatchQuestion {
  id: string;
  requirement_id?: string | null;
  topic: string;
  reason: string;
  quote?: string | null;
  path?: string | null;
  answer?: string | null;
  answered_by?: string | null;
}

export interface GearMatchDocument {
  path: string;
  matcher_path: string;
  sha256: string;
  bytes: number;
  doc_type?: string | null;
  commit?: string | null;
  branch?: string | null;
  answered: string[];
}

/** `GET /gear-matches/{match_id}`: one match, read per requirement. */
export interface GearMatch {
  summary: GearMatchItem;
  project_id: string;
  product: string;
  documents: GearMatchDocument[];
  matcher?: Record<string, unknown> | null;
  catalogue_commit?: string | null;
  schema_version?: string | null;
  usage?: { calls?: number; cache_hits?: number } | null;
  requirements: GearMatchRequirement[];
  questions: GearMatchQuestion[];
}

export interface GearMatchChange {
  requirement_id: string;
  before?: string | null;
  after?: string | null;
  gears_before: string[];
  gears_after: string[];
}

/** `GET /gear-matches/{match_id}/diff`: what changed since the run before it (or `base`). */
export interface GearMatchDiff {
  match_id: string;
  base: string;
  changes: GearMatchChange[];
  same: number;
}

/** `POST /gear-matches`: what the run reads; nothing named reads the project's PRDs. */
export interface StartGearMatchBody {
  paths?: string[];
  glob?: string;
  extract_max_calls?: number;
  idempotency_key?: string;
}

/** `POST /gear-matches`: the run it queued. */
export interface StartedGearMatch {
  run_id: string;
  match_id: string;
  state: string;
}

/** `PUT /gear-match-decisions`. */
export interface GearMatchDecisionBody {
  requirement_id: string;
  gear_id: string;
  decision: GearMatchDecision;
  match_id?: string;
}

/** `PUT /gear-match-answers`: a question with no requirement is named by its topic. */
export interface GearMatchAnswerBody {
  question_id: string;
  text: string;
  topic?: string;
  match_id?: string;
}

/** What a decision or an answer was kept as. */
export interface KeptGearMatchFact {
  subject: string;
  value?: string | null;
}
