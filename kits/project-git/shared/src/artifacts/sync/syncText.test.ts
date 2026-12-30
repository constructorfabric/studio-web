// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { screenText } from '@constructor-studio/mfe-shared';
import { syncReasonText } from './syncText';
import en from './i18n/en.json';
import ru from './i18n/ru.json';
import ar from './i18n/ar.json';
import syncEffects from './syncEffects.ts?raw';
import syncRequest from './syncRequest.ts?raw';

describe("the sync engine's words", () => {
  it('says a key the engine gives in its own dictionary, and what a provider said as it said it', () => {
    const t = screenText((key) => (en as Record<string, string>)[key] ?? key, 'en');
    expect(syncReasonText(t, { kind: 'i18n', key: 'artifacts_reason_task_lost' })).toBe(
      'the gear stopped answering for this task'
    );
    expect(syncReasonText(t, { kind: 'provider', text: 'rate limited' })).toBe('rate limited');
  });

  it.each([
    ['ru', ru],
    ['ar', ar],
  ])('has every reason in %s too', (_language, dictionary) => {
    expect(Object.keys(dictionary).sort()).toEqual(Object.keys(en).sort());
  });

  // Read from the sources' text: a key assembled from parts is not seen, and a mention in a comment counts.
  it("has a word for every literal `artifacts_reason_*` in the engine's sources, and for no other", () => {
    const given = new Set(`${syncEffects}\n${syncRequest}`.match(/artifacts_reason_[a-z_]+/g));
    expect([...given].sort()).toEqual(Object.keys(en).sort());
  });
});
