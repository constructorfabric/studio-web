/**
 * A project's status as the server answers it (`ProjectStatusDto`,
 * studio-backend `organizations/rest.rs`), and what the Overview needs to draw
 * it in this portal: the prototype's tones as Badge variants. The rules — the
 * verdict, the signals, the path — are the server's, and so are the tabs a
 * step or signal opens, which the Overview finds among the shell's project
 * tabs (mfe-shared `projectTabRoute`).
 */

export type Verdict = 'blocked' | 'at_risk' | 'on_track';
export type SignalLevel = 'blocked' | 'risk' | 'info';
export type StepState = 'done' | 'current' | 'todo' | 'unknown';

export interface ProjectSignal {
  /** `refused`, `product`, `build`, `deploy`, `findings`, `specs`, `stuck`, `nobody`, `threads`, `quiet`. */
  key: string;
  level: SignalLevel;
  phrase: string;
  detail?: string | null;
  /** `target`: a project tab (`sources`, `specs`, `model`, `components`, `releases`, `activity`), `pulls` or `ide`. */
  action: { label: string; target: string };
  /**
   * The kit the signal is read for and whose tab its action opens
   * (`project-git`, `project-specs`, `project-domain-model`, `project-product`,
   * `delivery`, ADR-0071 §6); null for the shell's own. The server leaves out a
   * signal of a kit not installed for the project (ADR-0070 §7).
   */
  kit?: string | null;
}

export interface ProjectPathStep {
  /** `repos`, `types`, `model`, `findings`, `kind`, `product` or `build`. */
  step: string;
  title: string;
  state: StepState;
  /** As the strip draws it: `failed`, `warn`, `later` (unknown), else the state. */
  flow: string;
  status: string;
  tab: string;
  action: string;
  /** The kit whose tab that is; null for Sources. A step of a kit not installed is not on the path. */
  kit?: string | null;
}

export interface ProjectStatus {
  project_id: string;
  verdict: Verdict;
  label: string;
  reason: string;
  more: number;
  signals: ProjectSignal[];
  path: ProjectPathStep[];
  /**
   * The project's ONE path, sources to running product (`project_path.rs`),
   * as every tab draws it (`PathStage` in mfe-shared/path). Absent from a
   * server before it, and from a status kept before it until recomputed.
   */
  stages?: unknown;
  next?: string | null;
  unread: string[];
  /** The kits installed for the project the status was computed for; null when they could not be read. */
  kits?: string[] | null;
  /** When the server computed this status (it keeps it and recomputes it in the background). */
  computed_at?: string | null;
}

export type BadgeVariant = 'danger' | 'warning' | 'success' | 'info' | 'secondary';

export const VERDICT_VARIANT: Record<Verdict, BadgeVariant> = {
  blocked: 'danger',
  at_risk: 'warning',
  on_track: 'success',
};

export const LEVEL_TONE: Record<SignalLevel, 'danger' | 'warn' | 'info'> = {
  blocked: 'danger',
  risk: 'warn',
  info: 'info',
};

/** The step the server names as next, or null when the path is done or unknown. */
export function nextStep(status: ProjectStatus): ProjectPathStep | null {
  return status.next ? (status.path.find((s) => s.step === status.next) ?? null) : null;
}
