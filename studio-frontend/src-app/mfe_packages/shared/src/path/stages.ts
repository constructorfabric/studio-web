/**
 * A project's ONE path, from its sources to its running product, as the
 * server decides it (studio-backend `project_path.rs`): its stages, each
 * numbered by its place on the whole path, so Product is 5 on Overview,
 * Product and Releases alike.
 *
 *   `GET /studio-organizations/v1/project-status` → `stages`: the whole path.
 *   `GET /studio-environments/v1/project-path`    → `stages`: 5-9.
 *
 * Which stages there are, their numbers, the tab that holds each one's
 * evidence and the kit whose tab that is are the kits': each declares its
 * own (`ProjectKitParts`), the server sends them on every stage, and a kit
 * that draws a stage from its own reads names them (`StageShape`). This
 * module names no kit's stage or tab; the strip finds a tab among the
 * shell's project tabs (`projectTabRoute`). Where the delivery path answers
 * only its steps, `stagesFromDelivery` says them as stages, in the shapes
 * its caller names. The rules themselves are the server's.
 */

/** A stage's id, as the kit that brings it names it (`documents`, `build`). */
export type StageId = string;

/**
 * `stale`: was done, but holds code older than the tip of the project's
 * branch (Build, Images, Deploy) -- a new release starts there.
 */
export type StageState = 'done' | 'current' | 'blocked' | 'todo' | 'running' | 'failed' | 'unknown' | 'stale';

export interface StageAction {
  /** `open` (the stage's tab), `open_product`, `save_product`, `build`, `deploy`, and path.rs' own. */
  kind: string;
  /** The server's English label; the strip words it by `kind` where it can. */
  label: string;
  /** The commit a `build` takes: the tip of the branch, when it starts a new release. */
  commit?: string | null;
}

/** One stage, as the server answers it (`ProjectStageDto`). */
export interface PathStage {
  id: StageId;
  /** Its place on the whole path, from 1. */
  number: number;
  title?: string;
  state: StageState;
  /** Why it is where it is, in one line. */
  cause: string;
  /** The project tab that holds the evidence, by its name in the model (`ShellTab.modelTab`). */
  tab: string;
  /** The object there: a build id, a deploy or an environment id. */
  object?: string | null;
  action?: StageAction | null;
  /** The kit whose tab that is; null for Sources. */
  kit?: string | null;
  /** The stage to look at now. */
  focus: boolean;
}

/**
 * Where a stage sits on the whole path: its number, the project tab that
 * holds its evidence (by its name in the model: `specs`, `releases`) and
 * the kit whose tab that is (null for the core's own), as that kit declares
 * them. The server's stages carry the same; a kit that builds a stage
 * itself names its shape.
 */
export interface StageShape {
  number: number;
  tab: string;
  kit: string | null;
}

/** A stage in the shape its kit declares. */
export function stageOf(
  id: StageId,
  shape: StageShape,
  state: StageState,
  cause: string,
  more: Partial<PathStage> = {}
): PathStage {
  return { id, number: shape.number, state, cause, tab: shape.tab, kit: shape.kit, focus: false, ...more };
}

/**
 * The focus: the first stage neither done nor unknown, `current` when it is
 * merely to do (`project_path.rs` `focus`).
 */
export function withFocus(stages: readonly PathStage[]): PathStage[] {
  const out: PathStage[] = stages.map((s) => ({ ...s, focus: false, state: s.state === 'current' ? 'todo' : s.state }));
  const at = out.findIndex((s) => s.state !== 'done' && s.state !== 'unknown');
  if (at >= 0) out[at] = { ...out[at], focus: true, state: out[at].state === 'todo' ? 'current' : out[at].state };
  return out;
}

/** Lists of stages as one path: a later list's stage replaces an earlier one's, in path order, the focus marked. */
export function joinStages(...lists: ReadonlyArray<readonly PathStage[]>): PathStage[] {
  const byId = new Map<StageId, PathStage>();
  for (const list of lists) for (const s of list) byId.set(s.id, s);
  return withFocus([...byId.values()].sort((a, b) => a.number - b.number));
}

/** The server's stages, as sent: anything that is not a stage (no id, no number) is left out. */
export function stagesOf(value: unknown): PathStage[] | null {
  if (!Array.isArray(value) || value.length === 0) return null;
  const stages = value.filter(
    (s): s is PathStage =>
      !!s &&
      typeof (s as PathStage).id === 'string' &&
      (s as PathStage).id !== '' &&
      typeof (s as PathStage).number === 'number' &&
      typeof (s as PathStage).tab === 'string'
  );
  return stages.length > 0 ? stages : null;
}

/** A step of the delivery path as an older server answers it (`PathStepDto`). */
export interface DeliveryPathStep {
  id: string;
  state: string;
  reason: string;
  action?: { kind: string; label: string } | null;
  build_id?: string | null;
  environment_id?: string | null;
  deployment_id?: string | null;
}

/** The delivery path's step ids as the stages they are. */
const DELIVERY_STAGE: Record<string, StageId> = {
  product: 'product',
  build: 'build',
  image: 'images',
  environment: 'environment',
  running: 'deploy',
};

const DELIVERY_STATE: Record<string, StageState> = {
  done: 'done',
  active: 'running',
  failed: 'failed',
  blocked: 'blocked',
  next: 'todo',
  later: 'todo',
  stale: 'stale',
};

/**
 * The delivery path's steps as stages, in the shapes the caller names by
 * stage id: a step whose stage it names no shape for is left out.
 */
export function stagesFromDelivery(
  steps: readonly DeliveryPathStep[] | null | undefined,
  shapes: Readonly<Record<StageId, StageShape>>
): PathStage[] {
  return (steps ?? []).flatMap((s) => {
    const id = Object.prototype.hasOwnProperty.call(DELIVERY_STAGE, s.id) ? DELIVERY_STAGE[s.id] : undefined;
    const shape = id && Object.prototype.hasOwnProperty.call(shapes, id) ? shapes[id] : undefined;
    if (!id || !shape) return [];
    return [
      stageOf(id, shape, DELIVERY_STATE[s.state] ?? 'todo', s.reason, {
        object: s.deployment_id ?? s.build_id ?? s.environment_id ?? null,
        action: s.action ? { kind: s.action.kind, label: s.action.label } : null,
      }),
    ];
  });
}
