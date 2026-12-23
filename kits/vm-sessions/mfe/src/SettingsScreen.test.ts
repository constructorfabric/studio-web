import { expect, it } from 'vitest';
import { updateOf } from './SettingsScreen';

it('omits unchanged credentials and fields of the other provider', () => {
  const form = new FormData();
  form.set('sizes', '{"standard":{"vcpus":2}}');
  form.set('default_size', 'standard');
  form.set('driver', 'kubevirt');
  form.set('project', 'previous');
  form.set('namespace', 'sessions');
  const saved = updateOf(form);
  expect(saved.settings.provider.namespace).toBe('sessions');
  expect(saved.settings.provider.project).toBeUndefined();
  expect(saved.application_credential_secret).toBeUndefined();
  form.set('default_size', 'missing');
  expect(() => updateOf(form)).toThrow();
});
