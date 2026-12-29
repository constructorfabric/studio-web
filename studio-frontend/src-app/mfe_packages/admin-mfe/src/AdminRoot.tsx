/**
 * The Admin level's sections, in one entry (ADR-0068 §1: people, rights and
 * settings are the shell's). The shell names the section; the organization is
 * the one the path bar has picked, as the prototype's admin header did.
 */

import React from 'react';
import { useSharedProperty, type ChildMfeBridge } from '@gears-frontx/react';
import {
  OrganizationProvider,
  STUDIO_SHARED_PROPERTY_CONTEXT_SECTION,
  useHostChrome,
} from '@constructor-studio/mfe-shared';
import { Skeleton } from '@gears-frontx/ui-kit';
import { PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { useAdminTranslations } from './i18n';
import { AdminContext } from './screens/admin/common';
import { OrganizationsSection } from './screens/admin/OrganizationsSection';
import { PeopleSection } from './screens/admin/PeopleSection';
import { AccessSection } from './screens/admin/AccessSection';
import { IntegrationsSection, PlatformIntegrationsSection } from './screens/admin/integrations/IntegrationsSection';
import { SecretsSection } from './screens/admin/SecretsSection';
import { DomainModelSection } from './screens/admin/domain-model/DomainModelSection';
import { ObjectsSection } from './screens/admin/ObjectsSection';
import { ViewsSection } from './screens/admin/views/ViewsSection';
import { IdentitiesSection } from './screens/admin/IdentitiesSection';
import { TenantsSection } from './screens/admin/TenantsSection';
import { GitSpacesSection } from './screens/admin/GitSpacesSection';
import { PlatformAdminsSection } from './screens/admin/PlatformAdminsSection';
import { ModelScreen, modelLevelOf } from './screens/model/ModelScreen';

/** The section of a level's Attributes tab (the generic screens, ADR-0066). */
export const MODEL_ATTRIBUTES = 'attributes';
import { SystemSection } from './screens/admin/SystemSection';
import { ProfileSection } from './screens/admin/ProfileSection';
import styles from './screens/admin/Admin.module.css';

/**
 * Platform administration's sections: the platform administrator's alone (the
 * shell offers the Admin level to nobody else, and its address names no
 * organization). Each is the platform's by its gears' guard: the platform root
 * or `PLATFORM_ADMIN_REQUIRED`.
 */
export const ADMIN_SECTIONS = [
  'organizations',
  'integrations',
  'identities',
  // Who administers the installation, granted and revoked here (ADR-0018 Amendment 1).
  'platform-admins',
  'tenants',
  // Every organization's Git space in the installation Git (ADR-0087 Amendment 1).
  'git-spaces',
  // The prototype's System: who is here, a test notification, the platform's raw state.
  'system',
] as const;

/**
 * The organization's own administration, once Admin's: an owner needs it, and
 * Admin is the platform administrator's alone. On the organization level
 * under `/manage/…`, out of the tabs; Settings leads to each, and so do Team
 * (Access) and the model screens (Studio domain model).
 */
export const MANAGE_SECTIONS = [
  'people',
  'access',
  'secrets',
  // The Studio domain model before Objects, where the prototype's Admin had it.
  'domain-model',
  'objects',
  // Saved views of the model's objects, after Objects, as the prototype's Admin had them.
  'views',
] as const;

/**
 * What this entry answers on the organization level: Connections, the
 * organization's own (platform administration's are the platform root's,
 * the same screen on another tenant); Profile is a hidden screen the user menu
 * opens (`/profile`).
 */
export const ORGANIZATION_SECTIONS = ['connections', 'profile'] as const;

export type AdminSection =
  | (typeof ADMIN_SECTIONS)[number]
  | (typeof MANAGE_SECTIONS)[number]
  | (typeof ORGANIZATION_SECTIONS)[number];

const KNOWN_SECTIONS: readonly unknown[] = [...ADMIN_SECTIONS, ...MANAGE_SECTIONS, ...ORGANIZATION_SECTIONS];

function sectionOf(value: unknown): AdminSection {
  return KNOWN_SECTIONS.includes(value) ? (value as AdminSection) : 'people';
}

export interface AdminRootProps {
  bridge: ChildMfeBridge;
}

export const AdminRoot: React.FC<AdminRootProps> = ({ bridge }) => {
  const published = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_SECTION);
  // The generic screens of a level (Attributes, the model's tabs): the
  // extension the shell mounted says which level.
  const modelLevel = modelLevelOf(bridge.extensionId);
  // People is where the prototype's Admin opened, and what an unknown section falls back to.
  const section = sectionOf(published);
  const { containerRef, dataTheme, language } = useHostChrome();
  const { t, loading } = useAdminTranslations();
  return (
    <div
      ref={containerRef}
      // A model tab (Attributes, a type's objects) draws itself in the shared
      // page frame, which pads its own body.
      className={modelLevel ? `${styles.screen} ${styles.framed}` : styles.screen}
      data-theme={dataTheme}
      data-admin-section={modelLevel ? (typeof published === 'string' ? published : MODEL_ATTRIBUTES) : section}
    >
      {loading ? (
        modelLevel ? (
          <ProjectPage title={null} busy>
            <PageLoading />
          </ProjectPage>
        ) : (
          <Skeleton className={styles.skeleton} />
        )
      ) : (
        <AdminContext.Provider value={{ t, language, container: containerRef, bridge }}>
          <OrganizationProvider>
            {modelLevel ? (
              <ModelScreen level={modelLevel} section={typeof published === 'string' ? published : null} />
            ) : (
              <Section section={section} />
            )}
          </OrganizationProvider>
        </AdminContext.Provider>
      )}
    </div>
  );
};

AdminRoot.displayName = 'AdminRoot';

function Section({ section }: { section: AdminSection }) {
  switch (section) {
    case 'organizations':
      return <OrganizationsSection />;
    case 'access':
      return <AccessSection />;
    // Platform administration's Connections: the platform root's, shared with every organization.
    case 'integrations':
      return <PlatformIntegrationsSection />;
    // Organization settings › Connections: the organization's own.
    case 'connections':
      return <IntegrationsSection />;
    case 'secrets':
      return <SecretsSection />;
    case 'domain-model':
      return <DomainModelSection />;
    case 'objects':
      return <ObjectsSection />;
    case 'views':
      return <ViewsSection />;
    case 'identities':
      return <IdentitiesSection />;
    case 'platform-admins':
      return <PlatformAdminsSection />;
    case 'tenants':
      return <TenantsSection />;
    case 'git-spaces':
      return <GitSpacesSection />;
    case 'system':
      return <SystemSection />;
    case 'profile':
      return <ProfileSection />;
    default:
      return <PeopleSection />;
  }
}
