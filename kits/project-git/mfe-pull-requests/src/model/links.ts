import type { Check } from '../api/PullApi';
export function pullLink(source?: string, number?: number) {
  const query = window.location.search.split('&')[0];
  return source && number ? `${query}&source=${encodeURIComponent(source)}&number=${number}` : query;
}
export function safeLink(url?: string | null) {
  return url && /^https?:\/\//i.test(url) ? url : undefined;
}
export function outcome(checks: Check[] | null) {
  if (!checks?.length) return 'unknown';
  if (checks.some((c) => ['failure', 'failed', 'error', 'cancelled', 'canceled', 'timed_out'].includes(c.state)))
    return 'failed';
  return checks.every((c) => ['success', 'passed', 'skipped', 'neutral'].includes(c.state)) ? 'passed' : 'pending';
}
