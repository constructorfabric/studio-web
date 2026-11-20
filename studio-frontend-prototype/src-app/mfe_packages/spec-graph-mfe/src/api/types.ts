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
    repository?: { url: string; ref: string };
  } | null;
  service: { server?: { version?: string } } | null;
}

export interface SpecGraphCheck {
  revision: string;
  count: number;
  blocking: number;
  dismissed: number;
  documents: DocumentFindings[];
}

export interface SpecGraphFindingList {
  items: DocumentFindings[];
  total: number;
  dismissed: number;
}

export type Decision = 'confirmed' | 'dismissed';
