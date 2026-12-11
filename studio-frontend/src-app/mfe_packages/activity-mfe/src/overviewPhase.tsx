/**
 * A project's phase on its Overview -- the lifecycle's badge and the moves
 * it allows -- as Project lifecycle's contribution to the
 * `project.overview.lead` slot (the top of the main column). It was the
 * Overview's own (`PhaseChip`); a Studio without the kit has no phase to show (2026-12-01).
 */

import React, { useEffect, useState } from 'react';
import { apiRegistry, useSharedProperty } from '@gears-frontx/react';
import { Badge, Button, type BadgeProps } from '@gears-frontx/ui-kit';
import {
  anchorKitThemeOnShadowHost,
  errorMessage,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  StudioMfeLifecycle,
} from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { ProjectPhaseApiService, type ProjectPhase } from './api/ProjectPhaseApiService';
import { useActivityTranslations } from './i18n';
import { mfeApp } from './init';

/** The badge a phase wears, as the projects list draws it. */
const VARIANTS: Readonly<Record<string, NonNullable<BadgeProps['variant']>>> = {
  idea: 'secondary',
  discovery: 'info',
  build: 'accent',
  run: 'success',
};
const variantOf = (phase: string) => VARIANTS[phase] ?? 'outline';

export function OverviewPhase({ projectId }: { projectId: string }) {
  const { t, loading } = useActivityTranslations();
  const [phase, setPhase] = useState<ProjectPhase | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    apiRegistry
      .getService(ProjectPhaseApiService)
      .phase({ projectId })
      .fetch({ staleTime: 0 })
      .then(
        (p) => alive && setPhase(p),
        () => alive && setPhase(null)
      );
    return () => {
      alive = false;
    };
  }, [projectId]);

  if (loading || !phase || !phase.installed) return null;
  // A phase the dictionary does not know (a later lifecycle) by its own name.
  const name = (p: string) => {
    const key = `phase_${p}`;
    const said = t(key);
    return said === key ? p : said;
  };

  const move = async (to: string) => {
    setBusy(true);
    setProblem(null);
    try {
      setPhase(await apiRegistry.getService(ProjectPhaseApiService).setPhase(projectId).fetch({ phase: to }));
    } catch (e) {
      setProblem(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div data-project-phase={phase.phase ?? 'none'} style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: '0.375rem' }}>
      <span className="text-muted-foreground">{t('phase_label')}</span>
      <Badge variant={phase.phase ? variantOf(phase.phase) : 'outline'}>
        {phase.phase ? name(phase.phase) : t('phase_none')}
      </Badge>
      {phase.phase_since && (
        <span className="text-muted-foreground">{t('phase_since', { date: phase.phase_since.slice(0, 10) })}</span>
      )}
      {phase.next.map((m) => (
        <Button
          key={`${m.transition}:${m.to}`}
          variant="ghost"
          size="sm"
          disabled={busy}
          data-phase-move={m.to}
          onClick={() => void move(m.to)}
        >
          {t('phase_move', { phase: name(m.to) })}
        </Button>
      ))}
      {problem && (
        <p role="alert" className="text-destructive" style={{ flexBasis: '100%' }}>
          {problem}
        </p>
      )}
    </div>
  );
}

function ProjectOverviewPhase() {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  if (typeof project !== 'string' || !project) return null;
  return <OverviewPhase key={project} projectId={project} />;
}

class OverviewPhaseLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, anchorKitThemeOnShadowHost(kitTheme));
  }

  protected renderContent(): React.ReactNode {
    return <ProjectOverviewPhase />;
  }
}

export default new OverviewPhaseLifecycle();
