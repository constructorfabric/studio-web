/** What studio-spec-graph answers (its gear's DTOs; findings in Studio's spec_finding shape). */

export interface Anchor {
  section: string | null;
  line_start: number | null;
  line_end: number | null;
  quote: string | null;
}

export interface Finding {
  /** The fingerprint: one finding's identity on every surface. */
  id: string;
  rule: string;
  detector: string;
  severity: 'high' | 'medium' | 'low';
  /** `block`: deterministic, may fail a check; `advise`: a model's judgment. */
  gate: 'block' | 'advise';
  title: string;
  message: string;
  anchor: Anchor;
  related: { path: string; anchor: Anchor }[];
  evidence: string[];
  source: string | null;
  suggestion: { path: string; line_start: number; line_end: number; text: string } | null;
  /** Findings of one cause in one place share it; a list shows them as one row. */
  group?: string | null;
  /** A judge's stored finding shown with the findings now: the revision it was judged at. */
  judged_at?: string | null;
  /** What people decided about it; absent while undecided. */
  decision?: FindingDecision | null;
}

export interface FindingDecision {
  decision: Decision;
  /** Why, in the person's words; may be empty. */
  reason: string;
  by?: string | null;
  at?: string | null;
  /** `repository`: committed in `.spec-quality/`, so only a commit takes it back. */
  from: 'repository' | 'service';
}

/** One document's findings, as one spec_finding node. */
export interface DocumentFindings {
  path: string | null;
  detector: string;
  findings: Finding[];
}

export interface SpecGraphProject {
  project_id: string;
  registered: boolean;
  project: {
    name?: string;
    scope?: string;
    repository?: { ref: string };
    /** The trace mode the project's last check ran in. */
    trace?: { mode: 'strict' | 'mixed' | 'none'; asked: string; share: number | null; why: string } | null;
  } | null;
  /** The repository the graph reads, as the provider names it (`owner/name`); null when unknown. */
  repository?: string | null;
  /** The scope a setup with none takes: the chosen ones of `folders`, else `docs`. */
  proposed_scope?: string;
  /** The folders of documents found in the repository, as last synced. */
  folders?: DocumentFolder[];
}

/** A folder of a repository's documents. */
export interface DocumentFolder {
  path: string;
  /** The Markdown files in it. */
  documents: number;
  /** The PRDs, designs, features and decisions among them. */
  specs: number;
  /** It is proposed. */
  chosen: boolean;
}

/** A project's profile: how its repository maps onto the model. */
export interface Profile {
  preset: string;
  /** The dotted keys each layer set: `repository` (.spec-quality.json), `service` (the project's). */
  sources: { repository?: string[]; service?: string[] };
  [key: string]: unknown;
}

export interface ProfileView {
  profile: Profile;
  overrides: Record<string, unknown>;
  errors: string[];
}

export interface ProfileEvidence {
  key: string;
  says: string;
  /** This line is part of the proposal. */
  proposed: boolean;
}

export interface ProfileInference extends ProfileView {
  proposed: Record<string, unknown>;
  /** The project's overrides with the proposal accepted: what to keep. */
  accept: Record<string, unknown>;
  evidence: ProfileEvidence[];
  effect?: {
    before: { findings: number; blocking: number };
    after: { findings: number; blocking: number };
    /** `rule|gate` -> [before, after], the ones that change. */
    changes: Record<string, [number, number]>;
    /** The new findings by the language of the file they stand in (`other` for the rest). */
    by_language?: Record<string, Record<string, number>>;
  };
}

export interface SpecGraphCheck {
  revision: string;
  count: number;
  blocking: number;
  dismissed: number;
  documents: DocumentFindings[];
  /** The dismissed findings, each with its `decision`. */
  dismissed_documents?: DocumentFindings[];
  /** The judges' stored findings whose passages have changed since: not among `documents`. */
  outdated_documents?: DocumentFindings[];
  /** The findings an index has not put in the graph yet, by id. */
  not_in_graph?: string[];
  /** The judges' stored findings: how many still hold and are shown, how many are stale. */
  judged?: { shown: number; stale: number; revision?: string[] } | null;
}

export interface SpecGraphFindingList {
  items: DocumentFindings[];
  total: number;
  /** How many are dismissed: left out of `items`, unless those were asked for. */
  dismissed: number;
}

export type Decision = 'confirmed' | 'dismissed';

/** An open pull request of the project, as Studio's sync keeps it. */
export interface OpenPullRequest {
  id: string;
  repo: string | null;
  number: number;
  title: string;
  url: string | null;
  /** The branch it would merge. */
  source_branch?: string | null;
}

/** A review thread to post on the pull request's head. */
export interface ReviewThread {
  path: string;
  line: number;
  start_line?: number;
  rule: string;
  gate: 'block' | 'advise';
  fingerprints: string[];
  /** Markdown, as CI posts it. */
  body: string;
}

/** What a pull request brings, and the threads to post. */
export interface Review {
  base: string;
  head: string;
  count: number;
  blocking: number;
  dismissed: number;
  threads: ReviewThread[];
  outside_diff: Finding[];
  fingerprints: string[];
  /** The same findings in full; a thread names its own by fingerprint. */
  documents?: DocumentFindings[];
}

/** What the realization judge said of one requirement. */
export interface RealizationAnswer {
  requirement: string;
  title?: string | null;
  realized: boolean;
  /** Not confirmed by an earlier run. */
  new: boolean;
  elements: string[];
  quote?: string | null;
  path: string;
  line?: string | null;
}

/** What a running step last reported: `facts` 40 of 85, `embeddings`, `judging`. */
export interface RunProgress {
  stage: string;
  done?: number | null;
  total?: number | null;
}

export interface Run {
  id: string;
  job: string;
  state: 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled' | 'interrupted';
  error: string | null;
  created?: string;
  started?: string | null;
  finished?: string | null;
  revision?: string;
  /** The model asked, `provider/model`. */
  model?: string;
  params?: { base?: string; head?: string; head_rev?: string; facts?: boolean } | null;
  progress?: RunProgress | null;
  result: (Partial<Review> & {
    confirmed?: number;
    judged?: number;
    /** A contradictions run: the pairs that could disagree, of which it judged `judged`. */
    pairs?: number;
    /** An index: the facts a model extracted; absent without one. */
    facts?: number;
    /** An index run: the findings of the rules. */
    findings?: number;
    /** A realization run's answers, the confirmed first. */
    answers?: RealizationAnswer[];
    /** False: the deployment has no embedding model, and facts were paired by exact names only. */
    embeddings?: boolean;
  }) | null;
}

/** The latest review of a pull request branch: the deterministic one kept, or the latest model run. */
export interface ReviewRecord {
  kind: 'review' | 'model';
  base: string;
  head: string;
  head_rev?: string;
  at?: string;
  result?: Review;
  run?: Run;
}

/** A node as the graph pictures show it. */
export interface PictureNode {
  key: string;
  type: string;
  name?: string | null;
  path?: string;
  line?: number;
  /** What sizes the node instead of its links (the ontology: how many nodes of the type). */
  weight?: number;
}

export interface PictureEdge {
  from: string;
  to: string;
  type: string;
  kind: 'static' | 'analysis';
}

/** The graph around one node (`subgraph`) or the whole graph (`graph`). */
export interface Picture {
  key?: string;
  depth?: number;
  types?: string[];
  counts?: Record<string, number>;
  nodes: PictureNode[];
  edges: PictureEdge[];
  truncated?: boolean;
}

/** The spec graph's ontology, with the project's count of each node type. */
export interface Ontology {
  nodes: Record<string, string>;
  edges: Record<string, { description: string; from: string[]; to: string[]; kind: string }>;
  keys?: string;
  counts?: Record<string, number>;
  /** What the `phantom_node`s stand for: what the documents and the code name and nothing read defines. */
  undefined?: Record<'markers' | 'ids' | 'headings' | 'files', number>;
}

/** A node of the project's spec graph (`graph/node`). */
export interface GraphNode {
  key: string;
  name?: string | null;
  type?: string | null;
  payload?: {
    path?: string;
    line?: number;
    quote?: string;
    text?: string;
    kind?: string;
    gear?: string;
    title?: string;
    /** A fact's. */
    aspect?: string;
    value?: string;
    line_start?: number;
  } | null;
}

/** A judge's conclusion on an edge: an analysis edge with its provenance. */
export interface JudgedEdge {
  edge: string;
  from?: string;
  to?: string;
  path?: string;
  lines?: string;
  quote?: string;
  realized?: string;
  by?: { method?: string; model?: string; at?: string };
}

/** The edges at a node, by type and direction (`graph/neighbors`). */
export interface Neighbors {
  key: string;
  in: Record<string, string[]>;
  out: Record<string, string[]>;
  judged: JudgedEdge[];
  truncated?: boolean;
}

/** What the documents state about a concept, or what a section states (`graph/facts`). */
export interface Facts {
  key: string;
  name?: string | null;
  facts: Stated[];
  /** The sections whose headings name the concept. */
  named_in: PictureNode[];
  truncated?: boolean;
}

/** A fact as it is drawn, with its links (`graph/fact-map`). */
export type FactDot = Pick<Stated, 'key' | 'concept' | 'subject' | 'aspect' | 'value' | 'status' | 'path' | 'line' | 'section'>;

/** A concept that several documents state something of (`graph/shared-concepts`). */
export interface SharedConcept {
  key: string;
  name?: string | null;
  facts: number;
  /** The documents' paths. */
  documents: string[];
}

export interface Stated {
  key: string;
  /** The concept's key. */
  concept: string;
  subject: string;
  aspect: string;
  value: string;
  /** `active`, or why it is not in force: `proposed`, `deferred`, `superseded`, `evidence`. */
  status: string;
  quote: string;
  path: string;
  line?: number | null;
  line_end?: number | null;
  section?: string | null;
}

export interface SearchHit {
  key: string;
  name?: string | null;
  type?: string | null;
  path?: string;
  line?: number;
  score?: number;
}

/** A person's label on one finding, for its rule's calibration. */
export type Verdict = 'real' | 'not' | 'unsure';

/** The project's spec quality in numbers (`metrics`). */
export interface Metrics {
  /** Without the dismissed ones, which `dismissed` counts. */
  findings: {
    total: number;
    dismissed?: number;
    block: number;
    advise: number;
    by_rule: Record<string, number>;
    checked_by_reading?: number;
  };
  requirements_p1?: {
    count: number;
    realized_in_markup: number;
    realized_with_judge: number;
    share_in_markup: number;
    share_with_judge: number;
  };
  conflicting_pairs?: { pairs: number; passages_not_linked: number; same_document: number };
}

/** Each rule's precision from people's labels, and whether it has earned the right to block. */
/** A project's rule override. */
export interface RuleOverride {
  rule: string;
  gate?: 'block' | 'advise';
  enabled?: boolean;
}

export interface Calibration {
  rules: Record<
    string,
    {
      real: number;
      not: number;
      unsure: number;
      decided: number;
      precision: number | null;
      precision_lower_95: number | null;
      precision_upper_95?: number | null;
      may_block: boolean;
      /** The rule's gate now, and who set it when not as built. */
      gate?: 'block' | 'advise';
      overridden_by?: string | null;
      /** Where the labels say the gate is wrong. */
      suggest?: { gate: 'block' | 'advise'; why: string };
    }
  >;
  threshold: { min_labels: number; min_precision_lower: number; max_precision_upper?: number };
  overrides?: RuleOverride[];
}

