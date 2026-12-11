/**
 * Project › Team's section of the Overview's sidebar (the
 * `project.overview.side` slot), as a repository's home page shows its
 * contributors: the team's faces (initials), the first few, how many more,
 * and a link to Team. Under tenant access everyone in the organization works
 * everywhere: the section says so instead of listing anyone. A failed read
 * draws nothing — Team says what is wrong.
 */

import React, { useEffect, useState } from 'react';
import { useMfeBridge, useSharedProperty } from '@gears-frontx/react';
import { Avatar, AvatarFallback, AvatarGroup, AvatarGroupCount } from '@gears-frontx/ui-kit';
import {
  anchorKitThemeOnShadowHost,
  grantsForProject,
  holderName,
  openScreen,
  OrganizationProvider,
  OverviewSideNote,
  OverviewSideSection,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  StudioMfeLifecycle,
  useOrganization,
  type OrganizationRef,
} from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { useTeamTranslations } from './i18n';
import { mfeApp } from './init';
import { readTeam } from './screens/team/readTeam';

const TEAM_ROUTE = '/projects/team';
/** The faces shown before "+N". */
const SHOWN = 8;

/** "Ada Lovelace" → "AL"; one word → its first two letters. */
export function initialsOf(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return '?';
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
  return (words[0][0] + words[words.length - 1][0]).toUpperCase();
}

type Team = { kind: 'everyone' } | { kind: 'people'; names: string[] };

export function OverviewTeam({ org, projectId }: { org: OrganizationRef; projectId: string }) {
  const bridge = useMfeBridge();
  const { t, loading } = useTeamTranslations();
  const [team, setTeam] = useState<Team | null>(null);
  useEffect(() => {
    let live = true;
    readTeam(org.id, projectId).then(
      ({ members, cfg }) => {
        if (!live) return;
        if (cfg.model !== 'roles') {
          setTeam({ kind: 'everyone' });
          return;
        }
        // One face a person, whatever the number of grants they hold.
        const names = new Map<string, string>();
        for (const grant of grantsForProject(cfg, projectId)) names.set(grant.subjectId, holderName(grant, members));
        setTeam({ kind: 'people', names: [...names.values()] });
      },
      () => undefined
    );
    return () => {
      live = false;
    };
  }, [org.id, projectId]);
  if (loading || team === null) return null;
  return (
    <OverviewSideSection
      title={t('overview_team_title')}
      link={{ label: t('overview_team_open'), onOpen: () => openScreen(bridge, TEAM_ROUTE) }}
      data-overview-team
    >
      {team.kind === 'everyone' ? (
        <OverviewSideNote data-team-everyone>{t('overview_team_everyone', { org: org.name })}</OverviewSideNote>
      ) : team.names.length === 0 ? (
        <OverviewSideNote data-team-empty>{t('overview_team_none')}</OverviewSideNote>
      ) : (
        <AvatarGroup aria-label={team.names.join(', ')} data-team-faces={team.names.length}>
          {team.names.slice(0, SHOWN).map((name, i) => (
            <Avatar key={`${name}-${i}`} size="sm" title={name} data-team-member={name}>
              <AvatarFallback>{initialsOf(name)}</AvatarFallback>
            </Avatar>
          ))}
          {team.names.length > SHOWN && (
            <AvatarGroupCount data-team-more>{t('overview_team_more', { count: team.names.length - SHOWN })}</AvatarGroupCount>
          )}
        </AvatarGroup>
      )}
    </OverviewSideSection>
  );
}

function InOrganization({ projectId }: { projectId: string }) {
  const { org } = useOrganization();
  return org ? <OverviewTeam key={`${org.id}:${projectId}`} org={org} projectId={projectId} /> : null;
}

function ProjectOverviewTeam() {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  if (typeof project !== 'string' || !project) return null;
  return (
    <OrganizationProvider>
      <InOrganization projectId={project} />
    </OrganizationProvider>
  );
}

class OverviewTeamLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, anchorKitThemeOnShadowHost(kitTheme));
  }

  protected renderContent(): React.ReactNode {
    return <ProjectOverviewTeam />;
  }
}

export default new OverviewTeamLifecycle();
