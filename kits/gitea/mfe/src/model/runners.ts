/**
 * The runner settings' form and the runners' list, with no IO: what the
 * section shows of the stored settings, what it sends when they are saved,
 * what it says is wrong before the gear does, and which organizations have a
 * runner to show (ADR-0090 §5).
 *
 * The gear checks the same rules on save and is the authority; these checks
 * only say it sooner, in the reader's language.
 */

import type { GitSpaceRequestDto } from '@constructor-studio/mfe-shared';
import type { RunnerSettings, RunnerSettingsBody, RunnerStatus } from '../api/GiteaApiService';

/** The form as typed: every field a string, the token empty unless it is being replaced. */
export interface RunnerSettingsForm {
  cluster_url: string;
  cluster_ca: string;
  cluster_token: string;
  runner_image: string;
  job_image: string;
}

/** The form over what is stored: the token never comes back, so its field starts empty. */
export function formOf(settings: RunnerSettings | null): RunnerSettingsForm {
  return {
    cluster_url: settings?.cluster_url ?? '',
    cluster_ca: settings?.cluster_ca ?? '',
    cluster_token: '',
    runner_image: settings?.runner_image ?? '',
    job_image: settings?.job_image ?? '',
  };
}

/** What is saved: trimmed, the CA's own line breaks kept, the token only when one was typed. */
export function bodyOf(form: RunnerSettingsForm): RunnerSettingsBody {
  const body: RunnerSettingsBody = {
    cluster_url: form.cluster_url.trim(),
    cluster_ca: form.cluster_ca.trim(),
    runner_image: form.runner_image.trim(),
    job_image: form.job_image.trim(),
  };
  const token = form.cluster_token.trim();
  if (token) body.cluster_token = token;
  return body;
}

/** Something the gear would refuse, by the key of the words that say it. */
export type RunnerSettingsProblem = 'problem_url' | 'problem_ca' | 'problem_runner_image' | 'problem_job_image' | 'problem_token';

const PEM_BEGIN = '-----BEGIN CERTIFICATE-----';
const PEM_END = '-----END CERTIFICATE-----';

/** An image pinned by digest, as the runner's label takes it: `…@sha256:` and 64 hex digits, no space or comma. */
export function pinned(image: string): boolean {
  return /^[^\s,]+@sha256:[0-9a-f]{64}$/.test(image.trim());
}

/** A cluster address the gear takes: `https://` and a host. */
export function httpsAddress(url: string): boolean {
  return /^https:\/\/[^\s/?#@]+(\/[^\s]*)?$/i.test(url.trim());
}

/** A PEM bundle with at least one whole certificate. */
export function pemCertificate(ca: string): boolean {
  const text = ca.trim();
  const begin = text.indexOf(PEM_BEGIN);
  return begin >= 0 && text.indexOf(PEM_END, begin + PEM_BEGIN.length) > begin;
}

/**
 * What is wrong with the form before it is sent, in the order the form shows
 * the fields. A token is needed only while none is kept.
 */
export function problemsOf(form: RunnerSettingsForm, tokenSet: boolean): RunnerSettingsProblem[] {
  const problems: RunnerSettingsProblem[] = [];
  if (!httpsAddress(form.cluster_url)) problems.push('problem_url');
  if (!pemCertificate(form.cluster_ca)) problems.push('problem_ca');
  if (!tokenSet && !form.cluster_token.trim()) problems.push('problem_token');
  if (!pinned(form.runner_image)) problems.push('problem_runner_image');
  if (!pinned(form.job_image)) problems.push('problem_job_image');
  return problems;
}

/** Whether the form says anything other than what is stored (a typed token always does). */
export function changed(form: RunnerSettingsForm, settings: RunnerSettings | null): boolean {
  const stored = formOf(settings);
  return (
    form.cluster_token.trim() !== '' ||
    (['cluster_url', 'cluster_ca', 'runner_image', 'job_image'] as const).some((k) => form[k].trim() !== stored[k].trim())
  );
}

/** The words that say where provisioning reads its settings now. */
export function sourceKey(settings: RunnerSettings): 'source_stored' | 'source_environment' | 'source_none' {
  return `source_${settings.source}` as const;
}

/** An organization whose Git space is ready: one a runner can be provisioned for. */
export interface RunnerRow {
  organizationId: string;
  name: string;
  /** Its Gitea organization, when the space recorded it. */
  giteaOrg: string | null;
}

/** The organizations with a ready Git space, by name. */
export function runnerRows(requests: readonly GitSpaceRequestDto[]): RunnerRow[] {
  return requests
    .filter((r) => r.status === 'ready')
    .map((r) => ({ organizationId: r.organization_id, name: r.organization_name, giteaOrg: r.progress.gitea_org ?? null }))
    .sort((a, b) => a.name.localeCompare(b.name) || a.organizationId.localeCompare(b.organizationId));
}

/** A runner's state: running, registered and not running yet, or none. */
export type RunnerState = 'ready' | 'starting' | 'absent';

export function runnerState(status: RunnerStatus): RunnerState {
  if (status.registered === 0) return 'absent';
  return status.ready ? 'ready' : 'starting';
}
