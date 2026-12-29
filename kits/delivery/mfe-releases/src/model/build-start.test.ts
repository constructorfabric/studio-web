import { describe, expect, it } from 'vitest';
import type { IdeBuild } from '@constructor-studio/project-git-shared';
import type { BuildPlanView } from '../api/types';
import {
  blockingRefusal,
  buildRequest,
  canStart,
  estimateMinutes,
  estimateMs,
  inputField,
  missingInputs,
  missingSecrets,
  secretField,
  withAnswers,
  withSecretSet,
  withoutField,
} from './build-start';

const plan = (patch: Partial<BuildPlanView> = {}): BuildPlanView => ({
  environment_id: 'e-dev',
  environment: 'dev',
  profile: 'prod',
  namespace: 'shop-dev',
  build_namespace: 'shop-dev',
  registry_prefix: 'reg/shop',
  image_repositories: [],
  sources: [],
  warnings: [],
  refusal: null,
  ...patch,
});

const npmrc = { key: 'NPMRC', used_by: ['web.npmrc'], set: false };
const nuget = { key: 'NUGET_CONFIG', used_by: ['api.nuget.config'], set: true };
const health = { part: 'p:api', key: 'health_path', kind: 'health_path', prompt: '', set: false };
const arg = { part: 'p:web', key: 'APP', kind: 'build_arg', prompt: '', set: false };

const build = (patch: Partial<IdeBuild>): IdeBuild =>
  ({ where: 'studio', status: 'passed', durationMs: 60000, place: undefined, ...patch }) as IdeBuild;

describe('build-start', () => {
  it('asks only for what is not set', () => {
    const p = plan({ build_secrets: [npmrc, nuget], inputs: [health, { ...arg, set: true }] });
    expect(missingSecrets(p).map((s) => s.key)).toEqual(['NPMRC']);
    expect(missingInputs(p).map((i) => i.key)).toEqual(['health_path']);
    expect(missingSecrets(plan())).toEqual([]);
  });

  it('starts once every missing answer is given, and not past a refusal it cannot clear', () => {
    const p = plan({ build_secrets: [npmrc], refusal: { code: 'BUILD_SECRET_NOT_SET', message: '' } });
    expect(blockingRefusal(p)).toBeNull();
    expect(canStart(p, {})).toBe(false);
    expect(canStart(p, { [secretField(npmrc)]: '   ' })).toBe(false);
    expect(canStart(p, { [secretField(npmrc)]: 'token' })).toBe(true);
    const other = plan({ refusal: { code: 'ENVIRONMENT_HAS_NO_REGISTRY', message: 'x' } });
    expect(blockingRefusal(other)?.code).toBe('ENVIRONMENT_HAS_NO_REGISTRY');
    expect(canStart(other, {})).toBe(false);
    expect(canStart(plan({ inputs: [health] }), { [inputField(health)]: '/ready' })).toBe(true);
  });

  it('lays the answers on the build configuration', () => {
    const p = plan({ inputs: [health, arg] });
    expect(withAnswers({ build_on: { kind: 'ci' } }, p, { [inputField(health)]: '/ready', [inputField(arg)]: 'shop' })).toEqual({
      build_on: { kind: 'ci' },
      parts: [
        { id: 'p:api', health_path: '/ready' },
        { id: 'p:web', build_args: { APP: 'shop' } },
      ],
    });
  });

  it('marks a secret set and drops the refusal once none is missing', () => {
    const p = plan({ build_secrets: [npmrc, nuget], refusal: { code: 'BUILD_SECRET_NOT_SET', message: '' } });
    const after = withSecretSet(p, 'NPMRC');
    expect(missingSecrets(after)).toEqual([]);
    expect(after.refusal).toBeNull();
    expect(withoutField({ a: '1', b: '2' }, 'a')).toEqual({ b: '2' });
  });

  it('estimates from the passed builds Studio made there, else anywhere, else not at all', () => {
    expect(estimateMs([], 'e-dev')).toBeNull();
    expect(estimateMs([build({ where: 'desktop' }), build({ status: 'failed' }), build({ durationMs: null })], 'e-dev')).toBeNull();
    const here = (ms: number) => build({ durationMs: ms, place: { environmentId: 'e-dev' } as IdeBuild['place'] });
    expect(estimateMs([here(60000), here(180000), here(120000), build({ durationMs: 900000 })], 'e-dev')).toBe(120000);
    expect(estimateMs([build({ durationMs: 300000 })], 'e-dev')).toBe(300000);
    expect(estimateMinutes(20000)).toBe(1);
    expect(estimateMinutes(150000)).toBe(3);
  });

  it('asks the plan and the build alike', () => {
    expect(buildRequest('e-dev')).toEqual({ environment_id: 'e-dev' });
    expect(buildRequest('e-dev', 'main')).toEqual({ environment_id: 'e-dev', ref: 'main' });
  });
});
