/**
 * Where a project's builds run (ADR-0089 `build_on`, ADR-0090 §4), as
 * Project › Settings shows it (the `project.settings.build` contribution):
 * the organization's CI decides the default, and a project may choose
 * otherwise in its build configuration.
 */

import type { BuildConfiguration } from '../api/types';

/** What a project chose: nothing (the organization's default), its repository's CI, or an environment's cluster. */
export type BuildOnChoice = 'default' | 'ci' | 'environment';

export function buildOnChoice(configuration: BuildConfiguration): BuildOnChoice {
  const kind = configuration.build_on?.kind;
  return kind === 'ci' || kind === 'environment' ? kind : 'default';
}

/**
 * `configuration` with `choice` as its `build_on`, everything else as read: the
 * whole configuration is sent back (`build_setup_configure`). `default` leaves
 * `build_on` out, which is "not chosen". An environment is chosen on the
 * Build tab, where the environments are listed; here it is only kept.
 */
export function withBuildOn(configuration: BuildConfiguration, choice: Exclude<BuildOnChoice, 'environment'>): BuildConfiguration {
  const { build_on: _dropped, ...rest } = configuration;
  return choice === 'ci' ? { ...rest, build_on: { kind: 'ci' } } : rest;
}

/** The `build_on` kind in force: the project's own, or the default the organization's CI gives. */
export function buildOnInForce(configuration: BuildConfiguration, fallback: string | null | undefined): string | null {
  return configuration.build_on?.kind ?? fallback ?? null;
}
