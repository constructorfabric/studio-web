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

it('sends the OpenStack root volume size, and the volume type only when one is named', () => {
  const form = new FormData();
  form.set('sizes', '{"standard":{"vcpus":2}}');
  form.set('default_size', 'standard');
  form.set('driver', 'openstack');
  form.set('boot_gib', '60');
  form.set('volume_type', ' standard ');
  expect(updateOf(form).settings.provider).toMatchObject({ boot_gib: 60, volume_type: 'standard' });
  form.set('volume_type', '');
  form.set('boot_gib', '');
  const plain = updateOf(form).settings.provider;
  expect(plain.boot_gib).toBe(40);
  expect(plain.volume_type).toBeUndefined();
  form.set('driver', 'kubevirt');
  expect(updateOf(form).settings.provider.boot_gib).toBeUndefined();
});
