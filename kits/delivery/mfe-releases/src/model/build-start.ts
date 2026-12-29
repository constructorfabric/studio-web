/**
 * The build dialog's rules (#1052): what the plan says a build needs, what
 * of it is missing and so asked for, whether the build may start from the
 * dialog, and how long it may take from the project's history. Pure: the
 * dialog reads `POST …/builds/plan` and the screen's builds.
 */

import type { IdeBuild } from '@constructor-studio/project-git-shared';
import type { BuildConfiguration, BuildPlanInput, BuildPlanSecret, BuildPlanView, StudioBuildRequest } from '../api/types';
import { withArg, withHealthPath } from './build-plan';

/** The refusal the dialog itself clears by asking for the secrets. */
export const SECRET_REFUSAL = 'BUILD_SECRET_NOT_SET';

/** How many of the newest passed builds the estimate reads. */
export const ESTIMATE_FROM = 5;

/** The build secrets the environment does not set: the only ones asked for. */
export function missingSecrets(plan: BuildPlanView): BuildPlanSecret[] {
  return (plan.build_secrets ?? []).filter((s) => !s.set);
}

/** The build setup's questions not answered: the only ones asked for. */
export function missingInputs(plan: BuildPlanView): BuildPlanInput[] {
  return (plan.inputs ?? []).filter((i) => !i.set);
}

/** The field an answer is kept under. */
export const secretField = (s: Pick<BuildPlanSecret, 'key'>): string => `secret:${s.key}`;
export const inputField = (i: Pick<BuildPlanInput, 'part' | 'key'>): string => `input:${i.part}:${i.key}`;

/** A refusal the dialog cannot clear: anything but a missing build secret. */
export function blockingRefusal(plan: BuildPlanView): { code: string; message: string } | null {
  const r = plan.refusal;
  if (!r) return null;
  return r.code === SECRET_REFUSAL ? null : r;
}

/** Whether every missing secret and input has an answer and nothing else refuses the build. */
export function canStart(plan: BuildPlanView, answers: Record<string, string>): boolean {
  if (blockingRefusal(plan)) return false;
  const filled = (field: string) => (answers[field] ?? '').trim() !== '';
  return missingSecrets(plan).every((s) => filled(secretField(s))) && missingInputs(plan).every((i) => filled(inputField(i)));
}

/** `configuration` with the answers to the missing inputs laid on it. */
export function withAnswers(configuration: BuildConfiguration, plan: BuildPlanView, answers: Record<string, string>): BuildConfiguration {
  return missingInputs(plan).reduce((c, i) => {
    const value = answers[inputField(i)] ?? '';
    return i.kind === 'health_path' ? withHealthPath(c, i.part, value) : withArg(c, i.part, i.key, value);
  }, configuration);
}

/**
 * How long a build in `environmentId` takes, from the newest passed builds
 * Studio ran there (else anywhere): their median, in ms. `null` without
 * such history -- the dialog then says nothing of time.
 */
export function estimateMs(builds: readonly IdeBuild[], environmentId: string): number | null {
  const timed = builds.filter((b) => b.where === 'studio' && b.status === 'passed' && (b.durationMs ?? 0) > 0);
  const here = timed.filter((b) => b.place?.environmentId === environmentId);
  const from = (here.length > 0 ? here : timed).slice(0, ESTIMATE_FROM).map((b) => b.durationMs as number);
  if (from.length === 0) return null;
  const sorted = [...from].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[mid] : Math.round((sorted[mid - 1] + sorted[mid]) / 2);
}

/** An estimate in whole minutes, at least one. */
export function estimateMinutes(ms: number): number {
  return Math.max(1, Math.round(ms / 60000));
}

/** What the plan and the build are both asked with: the environment, and the ref when one is chosen. */
export function buildRequest(environmentId: string, gitRef?: string): StudioBuildRequest {
  return { environment_id: environmentId, ...(gitRef ? { ref: gitRef } : {}) };
}

/** The plan once the secret `key` was set: no longer missing, and no longer refusing the build. */
export function withSecretSet(plan: BuildPlanView, key: string): BuildPlanView {
  const build_secrets = (plan.build_secrets ?? []).map((s) => (s.key === key ? { ...s, set: true } : s));
  const stillMissing = build_secrets.some((s) => !s.set);
  const refusal = plan.refusal?.code === SECRET_REFUSAL && !stillMissing ? null : plan.refusal;
  return { ...plan, build_secrets, refusal };
}

/** `answers` without `field`. */
export function withoutField(answers: Record<string, string>, field: string): Record<string, string> {
  return Object.fromEntries(Object.entries(answers).filter(([k]) => k !== field));
}
