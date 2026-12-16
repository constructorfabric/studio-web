import { describe, expect, it } from 'vitest';
import type { BuildPart, BuildSetupView } from '../api/types';
import {
  byRepository,
  counts,
  imageReference,
  openFor,
  placeOf,
  placeValue,
  recipeKey,
  sourceLine,
  withArg,
  withDockerfile,
  withHealthPath,
  withIncluded,
  withPlace,
} from './build-plan';

function part(over: Partial<BuildPart>): BuildPart {
  return {
    id: 'acme/storefront:apps/shop',
    repository: 'acme/storefront',
    dir: 'apps/shop',
    recipe: 'static-web',
    supported: true,
    confidence: 'high',
    included: true,
    evidence: [],
    questions: [],
    notes: [],
    toolchain: [],
    steps: [],
    output: { kind: 'static-bundle-image', image: 'shop' },
    consumers: [],
    build_args: {},
    ...over,
  };
}

describe('build plan', () => {
  it('groups parts by repository in order', () => {
    const g = byRepository([
      part({ id: 'a' }),
      part({ id: 'b', repository: 'acme/orders' }),
      part({ id: 'c' }),
    ]);
    expect(g.map((x) => [x.repository, x.parts.map((p) => p.id)])).toEqual([
      ['acme/storefront', ['a', 'c']],
      ['acme/orders', ['b']],
    ]);
  });

  it('names the recipe and where a part is built from', () => {
    expect(recipeKey(part({}))).toBe('build_plan_recipe_static_web');
    expect(recipeKey(part({ recipe: 'dockerfile', target: 'api' }))).toBe('build_plan_recipe_target');
    expect(recipeKey(part({ recipe: 'dockerfile' }))).toBe('build_plan_recipe_dockerfile');
    expect(recipeKey(part({ recipe: 'go-service' }))).toBe('build_plan_recipe_go_service');
    const generated = part({ filter: '@acme/shop', generated: { recipe: 'static-web', dockerfile: 'FROM x', edited: false } });
    expect(sourceLine(generated, 'generated')).toBe('apps/shop · --filter @acme/shop · generated');
    expect(sourceLine(part({ dir: '.', recipe: 'dockerfile', dockerfile: 'Dockerfile', target: 'api' }), 'g')).toBe('/ · Dockerfile → api');
    expect(imageReference('{registry}/{project}/{image}:sha-{commit12}', 'shop')).toBe('{registry}/{project}/shop:sha-{commit12}');
    expect(imageReference('x', null)).toBe('');
  });

  it('keeps the configuration apart from the plan, one override per part', () => {
    let c = withIncluded({}, 'a', false);
    expect(c.parts).toEqual([{ id: 'a', exclude: true }]);
    c = withArg(c, 'a', 'VITE_API_URL', 'https://api.acme.example');
    expect(c.parts).toEqual([{ id: 'a', exclude: true, build_args: { VITE_API_URL: 'https://api.acme.example' } }]);
    c = withIncluded(c, 'a', true);
    c = withArg(c, 'a', 'VITE_API_URL', '');
    // An override that changes nothing is dropped.
    expect(c.parts).toEqual([]);
    c = withHealthPath(c, 'b', ' /health ');
    expect(c.parts).toEqual([{ id: 'b', health_path: '/health' }]);
    c = withDockerfile(c, 'b', 'FROM edited', 'FROM generated');
    expect(c.parts?.[0]?.dockerfile).toBe('FROM edited');
    c = withDockerfile(c, 'b', 'FROM generated', 'FROM generated');
    expect(c.parts?.[0]?.dockerfile).toBeNull();
  });

  it('chooses where builds run and publish, or leaves them open', () => {
    expect(placeValue(null)).toBe('');
    expect(placeValue({ kind: 'ci' })).toBe('ci');
    expect(placeValue({ kind: 'environment', environment_id: 'e1' })).toBe('environment:e1');
    expect(placeOf('environment:e1')).toEqual({ kind: 'environment', environment_id: 'e1' });
    expect(placeOf('ci')).toEqual({ kind: 'ci' });
    expect(placeOf('')).toBeNull();
    expect(withPlace({}, 'publish_to', placeOf('environment:e2'))).toEqual({ publish_to: { kind: 'environment', environment_id: 'e2' } });
  });

  it('counts parts and their open questions', () => {
    const view: BuildSetupView = {
      parts: [part({ id: 'a' }), part({ id: 'b', included: false }), part({ id: 'c', supported: false, included: false })],
      configuration: {},
      stale_parts: [],
      open_questions: [{ part: 'a', key: 'health_path' }],
      image_reference: '',
      notes: [],
    };
    expect(counts(view.parts)).toEqual({ included: 1, supported: 2, found: 3 });
    expect(openFor(view, 'a')).toEqual(['health_path']);
    expect(openFor(view, 'b')).toEqual([]);
  });
});
