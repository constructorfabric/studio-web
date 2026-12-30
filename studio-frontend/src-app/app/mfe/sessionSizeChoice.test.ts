// @vitest-environment node
import { expect, it } from 'vitest';
import { cancelSizeChoice, chooseSize, sizeChoice } from './sessionSizeChoice';

it('discards a choice from an abandoned project', async () => {
  const sizes = [{ id: 'large', memory_gib: 16, vcpus: 8, gpus: 0, default: true }];
  const abandoned = chooseSize(sizes);
  const previous = sizeChoice.current();
  cancelSizeChoice();
  const active = chooseSize(sizes);
  previous?.select('small');
  sizeChoice.current()?.select('large');
  expect(await abandoned).toBeUndefined();
  expect(await active).toBe('large');
  expect(sizeChoice.current()).toBeNull();
});
