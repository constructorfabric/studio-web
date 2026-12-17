import React, { useEffect, useMemo, useRef, useState } from 'react';
import type { ChildMfeBridge } from '@gears-frontx/react';
import {
  apiRegistry,
  useApiQuery,
  useSharedProperty,
  FRONTX_SHARED_PROPERTY_THEME,
  FRONTX_SHARED_PROPERTY_LANGUAGE,
} from '@gears-frontx/react';
import { Badge, Button } from '@gears-frontx/ui-kit';
import {
  STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE,
  TAB_LEVELS,
  isAvailableScreens,
  kitAvailable,
  loadScreenPreviews,
  modelOf,
  modelTabs,
  refusalText,
  shellTabsOf,
  type ModelTab,
} from '@constructor-studio/mfe-shared';

import {
  KitPageApiService,
  KitsApiService,
  type CatalogKit,
  type InstalledKits,
  type KitDetail,
  type KitEdition,
  type ScreenPreview,
} from '../../api/KitsApiService';
import { KitDetailView, contentsSummary, type KitPageContext } from './KitDetailView';
import { AddFromRepository } from './AddFromRepository';
import { IdeKits } from './IdeKits';
import { KitsGrid, kitRows, statusOf, type KitCells } from './KitsGrid';
import { useHomeTranslations } from '../../i18n';
import { installWithRequired } from '../../model/requires';
import { PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import styles from './HomeScreen.module.css';

/** The kit whose catalogue keeps the pictures a build took of screens (studio-components-catalog). */
const PREVIEWS_KIT = 'components';


const RTL_LANGUAGES = ['ar', 'he', 'fa', 'ur'];

/**
 * A host theme is a full palette, not a light/dark bit, so it bridges to the
 * kit's two scopes by explicit enumeration. `dracula` therefore lands in the
 * kit's dark greys, not Dracula's purples — a stated residual limitation.
 * The screen root always carries data-theme so the kit's
 * prefers-color-scheme fallback cannot leak through.
 */
const DARK_HOST_THEMES = ['dark', 'dracula', 'dracula-large'];

function toKitTheme(hostTheme: string): 'dark' | 'light' {
  return DARK_HOST_THEMES.includes(hostTheme) ? 'dark' : 'light';
}

function readBridgeProperty(bridge: ChildMfeBridge, property: string, fallback: string): string {
  const current = bridge.getProperty(property);
  return current && typeof current.value === 'string' ? current.value : fallback;
}

/**
 * Props for the HomeScreen component.
 */
interface HomeScreenProps {
  bridge: ChildMfeBridge;
}

/**
 * Platform › Kits: the kit library and the installer (ADR-0068 §4–5,
 * ADR-0069 §4). Every kit of the catalogue, and for each whether it is a base
 * kit (the platform's, for every organization) and whether the organization in
 * view installed it for itself. A platform administrator makes a kit a base
 * kit or takes it back; an organization administrator installs one for the
 * organization. The gear refuses what the person may not do, and the card
 * says why.
 */
/**
 * Which level the screen was opened on: each level installs from its own
 * context (ADR-0069 §4) — the platform its base kits, an organization kits for
 * itself, a project kits for itself. One entry, three extensions in mfe.json;
 * the extension the shell mounted says which.
 */
export type KitScope = 'platform' | 'organization' | 'project';

export function scopeOf(extensionId: string | undefined): KitScope {
  if (extensionId?.endsWith('.screens.organization.v1')) return 'organization';
  if (extensionId?.endsWith('.screens.project.v1')) return 'project';
  return 'platform';
}

export const HomeScreen: React.FC<HomeScreenProps> = ({ bridge }) => {
  const scope = scopeOf(bridge.extensionId);
  const containerRef = useRef<HTMLDivElement>(null);
  // Initial value read directly from the bridge's lazy useState initializer (runs once,
  // synchronously, during the first render) instead of via setState in a mount effect —
  // this avoids an extra render and the set-state-in-effect anti-pattern. The effect
  // below only subscribes for subsequent property changes.
  const [theme, setTheme] = useState<string>(() =>
    readBridgeProperty(bridge, FRONTX_SHARED_PROPERTY_THEME, 'default')
  );
  const [language, setLanguage] = useState<string>(() =>
    readBridgeProperty(bridge, FRONTX_SHARED_PROPERTY_LANGUAGE, 'en')
  );
  // The lazy initializers above run only on mount; if the host swaps the bridge
  // instance, re-read its current properties during render ("adjusting state
  // during render") — the subscription effect only delivers future changes.
  const [prevBridge, setPrevBridge] = useState(bridge);
  if (prevBridge !== bridge) {
    setPrevBridge(bridge);
    setTheme(readBridgeProperty(bridge, FRONTX_SHARED_PROPERTY_THEME, 'default'));
    setLanguage(readBridgeProperty(bridge, FRONTX_SHARED_PROPERTY_LANGUAGE, 'en'));
  }

  const { t, loading } = useHomeTranslations();
  // One instance for the screen's life: the effects below read it as a dependency.
  const [api] = useState(() => apiRegistry.getService(KitsApiService));
  const catalog = useApiQuery(api.catalog);
  /** The organization's own kits (its shelf), each with where it came from. */
  const [shelf, setShelf] = useState<KitDetail[]>([]);
  const [adding, setAdding] = useState(false);
  const library: CatalogKit[] = useMemo(() => catalog.data?.items ?? [], [catalog.data]);
  // One array while nothing changed: the grid reloads on every new one.
  const kits: CatalogKit[] = useMemo(
    () => [...library, ...shelf.map((d) => d.kit).filter((k) => !library.some((l) => l.slug === k.slug))],
    [library, shelf]
  );
  const organization = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION, { bridge }) as
    | { id: string; name: string }
    | null
    | undefined;
  const orgId = organization?.id ?? null;
  const publishedProject = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT, { bridge });
  const projectId = scope === 'project' && typeof publishedProject === 'string' && publishedProject ? publishedProject : null;
  const [installed, setInstalled] = useState<InstalledKits | null>(null);
  /** The deployment's edition (#1222): each built-in kit's level in it, by slug. */
  const [edition, setEdition] = useState<KitEdition | null>(null);
  const [tick, setTick] = useState(0);
  const [busy, setBusy] = useState<string | null>(null);
  const [problem, setProblem] = useState<{ slug: string; text: string } | null>(null);
  /** What is inside each kit, answered with the catalogue (`include=contents`):
   *  null = the catalogue said nothing about it. */
  const details: Record<string, KitDetail | null> = useMemo(() => {
    const known = new Map((catalog.data?.details ?? []).map((d) => [d.kit.slug, d]));
    return Object.fromEntries(library.map((k) => [k.slug, known.get(k.slug) ?? null]));
  }, [catalog.data, library]);
  const [selected, setSelected] = useState<string | null>(null);
  const detailOf = (slug: string): KitDetail | null =>
    shelf.find((d) => d.kit.slug === slug) ?? details[slug] ?? null;
  const onShelf = (slug: string) => shelf.some((d) => d.kit.slug === slug);

  // Platform › Kits reads what is installed without an organization too: a
  // platform administrator who belongs to none still manages the base kits
  // and the platform shelf.
  useEffect(() => {
    if (!orgId && scope !== 'platform') return;
    let alive = true;
    api
      .installed(projectId ? { projectId } : orgId ? { organizationId: orgId } : {})
      .fetch({ staleTime: 0 })
      .then(
        (r) => alive && setInstalled(r),
        () => alive && setInstalled(null)
      );
    return () => {
      alive = false;
    };
  }, [api, orgId, projectId, scope, tick]);

  // The edition is the deployment's: read once.
  useEffect(() => {
    let alive = true;
    api.edition
      .fetch({})
      .then(
        (r) => alive && setEdition(r ?? null),
        () => alive && setEdition(null)
      );
    return () => {
      alive = false;
    };
  }, [api]);

  // The shelf this level manages: the organization's own kits on an
  // organization's or a project's Kits tab, the platform's (#1156) on
  // Platform › Kits.
  useEffect(() => {
    if (scope !== 'platform' && !orgId) return;
    let alive = true;
    (scope === 'platform' ? api.platformShelf : api.shelf({ organizationId: orgId as string }))
      .fetch({ staleTime: 0 })
      .then(
        (r) => alive && setShelf(r.items ?? []),
        () => alive && setShelf([])
      );
    return () => {
      alive = false;
    };
  }, [api, orgId, scope, tick]);

  const act = async (slug: string, run: () => Promise<unknown>) => {
    setBusy(slug);
    setProblem(null);
    try {
      await run();
    } catch (e) {
      // The gear's own sentence (a failed precondition says why), not a bare status.
      setProblem({ slug, text: refusalText(e) ?? (e instanceof Error ? e.message : String(e)) });
    } finally {
      setBusy(null);
      setTick((n) => n + 1);
    }
  };

  useEffect(() => {
    const themeUnsubscribe = bridge.subscribeToProperty(
      FRONTX_SHARED_PROPERTY_THEME,
      (property) => {
        if (typeof property.value === 'string') {
          setTheme(property.value);
        }
      }
    );

    const languageUnsubscribe = bridge.subscribeToProperty(
      FRONTX_SHARED_PROPERTY_LANGUAGE,
      (property) => {
        if (typeof property.value === 'string') {
          setLanguage(property.value);
        }
      }
    );

    return () => {
      themeUnsubscribe();
      languageUnsubscribe();
    };
  }, [bridge]);

  // Keep the Shadow DOM host's text direction in sync with the active language.
  // An effect keyed by `language` (rather than logic inside the subscription
  // callback) also covers the initial language, which never fires a callback.
  useEffect(() => {
    const rootNode = containerRef.current?.getRootNode();
    if (rootNode && 'host' in rootNode) {
      (rootNode.host as HTMLElement).dir = RTL_LANGUAGES.includes(language) ? 'rtl' : 'ltr';
    }
  }, [language]);

  // Whose shelf this level manages: the platform's (null) or the
  // organization's; undefined where neither is known yet.
  const shelfOwner: string | null | undefined = scope === 'platform' ? null : orgId ?? undefined;

  const controlsFor = (kit: CatalogKit) => (
    <KitControls
      scope={scope}
      kit={kit}
      edition={edition}
      installed={installed}
      organization={organization ?? null}
      busy={busy === kit.slug}
      problem={problem?.slug === kit.slug ? problem.text : null}
      t={t}
      onMakeBase={() => void act(kit.slug, () => installWithRequired(kit.slug, (s) => api.installBase(s).fetch({})))}
      onRemoveBase={() => void act(kit.slug, () => api.removeBase(kit.slug).fetch(undefined))}
      onInstall={(org) => void act(kit.slug, () => installWithRequired(kit.slug, (s) => api.installForOrganization(s, org).fetch({})))}
      onRemove={(org) => void act(kit.slug, () => api.removeFromOrganization(kit.slug, org).fetch(undefined))}
      onInstallProject={() =>
        projectId && void act(kit.slug, () => installWithRequired(kit.slug, (s) => api.installForProject(s, projectId).fetch({})))
      }
      onRemoveProject={() =>
        projectId && void act(kit.slug, () => api.removeFromProject(kit.slug, projectId).fetch(undefined))
      }
      shelfKit={onShelf(kit.slug)}
      // The catalogue lists a shelf kit too: read it again, so the grid shows
      // the refreshed kit, or no longer the removed one.
      onRefreshShelf={() =>
        (shelfOwner !== undefined) &&
        void act(kit.slug, async () => {
          await api.refreshShelfKit(kit.slug, shelfOwner).fetch({});
          await catalog.refetch();
        })
      }
      onRemoveShelf={() =>
        (shelfOwner !== undefined) &&
        void act(kit.slug, async () => {
          await api.removeShelfKit(kit.slug, shelfOwner).fetch(undefined);
          await catalog.refetch();
        })
      }
    />
  );
  const open = selected ? kits.find((k) => k.slug === selected) : undefined;

  // A project lists only what may be installed in a project.
  const rows = useMemo(
    () =>
      kitRows(scope === 'project' ? kits.filter((k) => !k.levels || k.levels.includes('project')) : kits, installed),
    [kits, scope, installed]
  );
  const cells: KitCells = {
    t,
    open: setSelected,
    controls: controlsFor,
    summary: (slug) => {
      const detail = detailOf(slug);
      return detail ? contentsSummary(detail.contents, t) || t('sum_nothing') : null;
    },
  };

  // Show skeleton while translations are loading
  if (loading) {
    return (
      <div ref={containerRef} className={styles.screen} data-theme={toKitTheme(theme)}>
        <ProjectPage title={null} busy>
          <PageLoading />
        </ProjectPage>
      </div>
    );
  }

  return (
    <div ref={containerRef} className={styles.screen} data-theme={toKitTheme(theme)}>
      <ProjectPage title={t('title')} help={t(`description_${scope}`)} helpLabel={t('help_label')}>
        {(scope === 'platform' || (scope === 'organization' && orgId)) && !open && (
          adding ? (
            <AddFromRepository
              organizationId={scope === 'platform' ? null : (orgId as string)}
              t={t}
              onCancel={() => setAdding(false)}
              onAdded={(kit) => {
                setAdding(false);
                setSelected(kit.kit.slug);
                setTick((n) => n + 1);
              }}
            />
          ) : (
            <div className={styles.actions}>
              <Button size="sm" variant="outline" data-add-kit onClick={() => setAdding(true)}>
                {t('add_open')}
              </Button>
            </div>
          )
        )}
        {scope === 'project' && projectId && !open && (
          <details key={projectId} className={styles.ideDisclosure} data-kit-ide-disclosure>
            <summary>{t('ide_manage')}</summary>
            <IdeKits projectId={projectId} shelf={shelf} t={t} />
          </details>
        )}
        {catalog.isLoading ? (
          <PageLoading label={t('loading')} />
        ) : catalog.isError ? (
          <p role="alert" className={styles.error}>
            {t('loading_failed', { error: String(catalog.error) })}
          </p>
        ) : open ? (
          <KitPage
            bridge={bridge}
            organizationId={orgId}
            kit={open}
            detail={detailOf(open.slug)}
            failed={!onShelf(open.slug) && open.slug in details && details[open.slug] === null}
            controls={controlsFor(open)}
            onBack={() => setSelected(null)}
            t={t}
            status={statusOf(open, installed)}
          />
        ) : (
          <KitsGrid rows={rows} cells={cells} bridge={bridge} />
        )}
      </ProjectPage>
    </div>
  );
};

HomeScreen.displayName = 'HomeScreen';

/**
 * What a kit's page reads beside the kit's contents (#1099): the shell's
 * registered tabs, the tabs the organization's model adds to each level, and
 * the pictures builds took of the screens. Read only while a page is open.
 */
function useKitPageContext(bridge: ChildMfeBridge, orgId: string | null): KitPageContext {
  const [pageApi] = useState(() => apiRegistry.getService(KitPageApiService));
  const available = useSharedProperty(STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE, { bridge });
  // By content: the bridge hands a new object on every publish.
  const availableKey = isAvailableScreens(available) ? JSON.stringify(available) : '';
  const [levelModelTabs, setLevelModelTabs] = useState<{ orgId: string; tabs: Record<string, ModelTab[]> } | null>(
    null
  );
  useEffect(() => {
    if (!orgId) return;
    let alive = true;
    // Through a promise, so a backend or a test without the service is an absent answer, not a throw.
    Promise.resolve()
      .then(() => pageApi.modelTypes({ organizationId: orgId }).fetch())
      .then(
        (res) => {
          const model = modelOf(res);
          const tabs = Object.fromEntries(TAB_LEVELS.map((level) => [level, modelTabs(model, level)]));
          if (alive) setLevelModelTabs({ orgId, tabs });
        },
        () => alive && setLevelModelTabs(null)
      );
    return () => {
      alive = false;
    };
  }, [pageApi, orgId]);
  return useMemo<KitPageContext>(() => {
    const value = availableKey ? JSON.parse(availableKey) : null;
    return {
      shellTabs: shellTabsOf(value),
      routes: value?.routes ?? null,
      modelTabs: levelModelTabs && levelModelTabs.orgId === orgId ? levelModelTabs.tabs : null,
      // The catalogue's pictures, else the ones the portal's build took of its own screens. The
      // catalogue is the components kit's: where it is not installed only the portal's are asked.
      loadPreviews: (component: string) =>
        loadScreenPreviews(component, () =>
          kitAvailable(value, PREVIEWS_KIT)
            ? Promise.resolve()
                .then(() => pageApi.screenPreviews({ component, organizationId: orgId }).fetch())
                .then((r): ScreenPreview[] => r?.items ?? [])
            : Promise.resolve([])
        ),
    };
  }, [availableKey, levelModelTabs, orgId, pageApi]);
}

/** One kit's page, with what it reads beside the kit's contents. */
function KitPage({
  bridge,
  organizationId,
  ...props
}: Omit<React.ComponentProps<typeof KitDetailView>, 'context'> & {
  bridge: ChildMfeBridge;
  organizationId: string | null;
}) {
  const context = useKitPageContext(bridge, organizationId);
  return <KitDetailView {...props} context={context} organizationId={organizationId} />;
}

type Text = ReturnType<typeof useHomeTranslations>['t'];

/** What one kit is here, and what this level may do with it. */
function KitControls({
  scope,
  kit,
  edition,
  installed,
  organization,
  busy,
  problem,
  t,
  onMakeBase,
  onRemoveBase,
  onInstall,
  onRemove,
  onInstallProject,
  onRemoveProject,
  shelfKit,
  onRefreshShelf,
  onRemoveShelf,
}: {
  scope: KitScope;
  kit: CatalogKit;
  /** The deployment's edition, when read: the kit's level in it. */
  edition: KitEdition | null;
  installed: InstalledKits | null;
  organization: { id: string; name: string } | null;
  busy: boolean;
  problem: string | null;
  t: Text;
  onMakeBase: () => void;
  onRemoveBase: () => void;
  onInstall: (organizationId: string) => void;
  onRemove: (organizationId: string) => void;
  onInstallProject: () => void;
  onRemoveProject: () => void;
  /** The kit is on the shelf this level manages: the organization's own, or
   *  the platform's on Platform › Kits (#1156). */
  shelfKit: boolean;
  onRefreshShelf: () => void;
  onRemoveShelf: () => void;
}) {
  const base = installed?.base.find((k) => k.kit_slug === kit.slug);
  const own = installed?.organization.find((k) => k.kit_slug === kit.slug);
  // Installed where this level installs it: a base kit on the platform's
  // level, the organization's own installation on an organization's.
  const installedHere = scope === 'platform' ? base : own;
  const mine = installed?.project?.find((k) => k.kit_slug === kit.slug);
  const name = organization?.name ?? '';
  // A kit the deployment's composition switched off (ADR-0079 §5): its gears start nothing here,
  // so installing it would change nothing. Removing an installation stays possible.
  const offHere = kit.available_in_deployment === false;
  const notHere = offHere ? t('not_in_deployment_reason') : undefined;
  // Its level in the deployment's edition (#1222): a built-in kit the edition lists.
  const inEdition = edition?.kits.find((k) => k.slug === kit.slug && kit.shelf === 'builtin') ?? null;
  // A kit the deployment's edition cannot run without: it is not removed, and the server
  // refuses it anyway (`KIT_REQUIRED_BY_EDITION`).
  const requiredBy =
    kit.required_by_edition ??
    base?.required_by_edition ??
    (inEdition?.level === 'required' ? edition?.edition ?? null : null);
  const requiredWhy = requiredBy ? t('required_by_edition_reason', { edition: requiredBy }) : undefined;
  const levelWhy = inEdition
    ? inEdition.level === 'required'
      ? inEdition.reason || requiredWhy
      : t(`edition_level_${inEdition.level}_reason`, { edition: edition?.edition ?? '' })
    : undefined;
  return (
    <>
      <div className={styles.badges}>
        {kit.shelf && <Badge variant="secondary">{t('shelf_' + kit.shelf)}</Badge>}
        {offHere && (
          <Badge variant="warning" title={notHere} data-kit-not-in-deployment>
            {t('not_in_deployment')}
          </Badge>
        )}
        {inEdition ? (
          <Badge
            variant={inEdition.level === 'required' ? 'info' : 'outline'}
            title={levelWhy}
            data-kit-edition-level={inEdition.level}
          >
            {t(`edition_level_${inEdition.level}`)}
          </Badge>
        ) : (
          requiredBy && (
            <Badge variant="info" title={requiredWhy} data-kit-required-by-edition>
              {t('required_by_edition', { edition: requiredBy })}
            </Badge>
          )
        )}
        {base && (
          <Badge variant="success" dot>
            {scope === 'platform' ? t(base.by_default ? 'base_default' : 'base') : t('inherited_from_platform')}
          </Badge>
        )}
        {own && (
          <Badge variant="info" dot>
            {t(scope === 'project' ? 'inherited_from_organization' : 'installed_for', { organization: name })}
          </Badge>
        )}
        {mine && (
          <Badge variant="info" dot>
            {t('installed_project')}
          </Badge>
        )}
        {installed && !base && !own && !mine && <Badge variant="outline">{t('not_installed')}</Badge>}
      </div>
      {installed && (
        <div className={styles.actions}>
          {scope === 'platform' &&
            (base ? (
              <Button variant="ghost" size="sm" disabled={busy || !!requiredBy} title={requiredWhy} onClick={onRemoveBase}>
                {t('remove_base')}
              </Button>
            ) : (
              <Button size="sm" disabled={busy || offHere} title={notHere} onClick={onMakeBase}>
                {t('make_base')}
              </Button>
            ))}
          {scope === 'organization' &&
            organization &&
            (own || (base?.removable_by_organization && !requiredBy) ? (
              // Its own installation, or a base kit it may uninstall for itself (ADR-0074).
              // A kit the edition requires: never the base install. Its own installation
              // stays removable while the base install keeps the kit applying; as the only
              // one, the server refuses its removal (`check_required_by`): disabled, saying why.
              <Button
                variant="ghost"
                size="sm"
                disabled={busy || (!!requiredBy && !base)}
                title={requiredBy && !base ? requiredWhy : undefined}
                onClick={() => onRemove(organization.id)}
                data-kit-remove-organization
              >
                {t('remove_from', { organization: name })}
              </Button>
            ) : base ? (
              <span className={styles.note}>{t('from_platform')}</span>
            ) : (
              <Button size="sm" disabled={busy || offHere} title={notHere} onClick={() => onInstall(organization.id)}>
                {t('install_for', { organization: name })}
              </Button>
            ))}
          {scope !== 'project' && shelfKit && (
            <>
              <Button variant="ghost" size="sm" disabled={busy} data-shelf-refresh onClick={onRefreshShelf}>
                {t('shelf_refresh')}
              </Button>
              {/* Installed where this level installs it, it stays on the shelf: the
                  organization's own installation, or a base kit on the platform's. */}
              {!installedHere && (
                <Button variant="ghost" size="sm" disabled={busy} data-shelf-remove onClick={onRemoveShelf}>
                  {t('shelf_remove')}
                </Button>
              )}
            </>
          )}
          {scope === 'project' &&
            (mine ? (
              <Button variant="ghost" size="sm" disabled={busy} onClick={onRemoveProject}>
                {t('remove_project')}
              </Button>
            ) : base || own ? (
              <span className={styles.note}>{base ? t('from_platform') : t('from_organization')}</span>
            ) : (
              <Button size="sm" disabled={busy || offHere} title={notHere} onClick={onInstallProject}>
                {t('install_project')}
              </Button>
            ))}
        </div>
      )}
      {installed && offHere && <p className={styles.note}>{notHere}</p>}
      {problem && (
        <p role="alert" className={styles.error}>
          {problem}
        </p>
      )}
    </>
  );
}
