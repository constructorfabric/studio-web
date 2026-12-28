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

it('sends the egress allow-list only when one is given, and the KubeVirt policy name', () => {
  const form = new FormData();
  form.set('sizes', '{"standard":{"vcpus":2}}');
  form.set('default_size', 'standard');
  form.set('driver', 'kubevirt');
  expect(updateOf(form).settings.egress_allow).toBeUndefined();
  expect(updateOf(form).settings.provider.egress_policy).toBeUndefined();
  form.set('egress_allow', '[]');
  form.set('egress_policy', ' studio-session-egress ');
  expect(updateOf(form).settings.egress_allow).toEqual([]);
  expect(updateOf(form).settings.provider.egress_policy).toBe('studio-session-egress');
  form.set('egress_allow', '[{"cidr":"192.0.2.0/24","ports":[443]}]');
  expect(updateOf(form).settings.egress_allow).toEqual([{ cidr: '192.0.2.0/24', ports: [443] }]);
  form.set('driver', 'openstack');
  expect(updateOf(form).settings.provider.egress_policy).toBeUndefined();
  form.set('egress_allow', '{"cidr":"192.0.2.0/24"}');
  expect(() => updateOf(form)).toThrow();
});

it('sends the gateway URL only when one is given', () => {
  const form = new FormData();
  form.set('sizes', '{"standard":{"vcpus":2}}');
  form.set('default_size', 'standard');
  form.set('driver', 'openstack');
  expect(updateOf(form).settings.gateway_url).toBeUndefined();
  form.set('gateway_url', ' http://192.0.2.10:8091/cf ');
  expect(updateOf(form).settings.gateway_url).toBe('http://192.0.2.10:8091/cf');
});

it('sends where sessions run, pods unless vms or both is chosen', () => {
  const form = new FormData();
  form.set('sizes', '{"standard":{"vcpus":2}}');
  form.set('default_size', 'standard');
  form.set('driver', 'kubevirt');
  expect(updateOf(form).settings.runtime).toBe('pods');
  form.set('runtime', 'both');
  expect(updateOf(form).settings.runtime).toBe('both');
  form.set('runtime', 'vms');
  expect(updateOf(form).settings.runtime).toBe('vms');
  form.set('runtime', 'mars');
  expect(updateOf(form).settings.runtime).toBe('pods');
});
