/**
 * Admin › Organizations — the prototype's `OrganizationsTable`
 * (`org-admin.tsx`) and `OrganizationsView` (`App.tsx`) carried over
 * (ADR-0069): every organization the caller sees, with what tells two of the
 * same name apart (id, workspaces, owners, members); the organization the path
 * bar has picked — rename, logo, managed or self-managed (a dual-consent
 * conversion), delete; the access map of the caller's scope; the conversions
 * waiting on the caller's consent; and a new organization. The organizations'
 * Git spaces are Admin's own tab (`GitSpacesSection`, ADR-0087 Amendment 1).
 *
 * The organization below is the path bar's, as the prototype's admin header
 * picked it, until a row's name is clicked, which shows that one instead; a
 * row's Open switches the shell to it. The list is `OrganizationsGrid`.
 * Whether each organization is a vendor (ADR-0073 Amendment 4) is shown on
 * its row and its card; a platform administrator sets it there, and when
 * creating one. With a first owner's address, the organization is made for a
 * company (#1311): on role-based access, its first owner invited by e-mail,
 * the one-time token shown here to hand over.
 */

import React, { useCallback, useEffect, useRef, useState } from 'react';
import { apiRegistry, useQueryCache } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, Checkbox, Input, Switch } from '@gears-frontx/ui-kit';
import {
  AccountsApiService,
  TENANT_TYPES,
  TenantRemovalApiService,
  invalidateOrganizationVendor,
  isNotFound,
  useOrganization,
  type Tenant,
} from '@constructor-studio/mfe-shared';
import { AdminApiService, type OnboardedOrganization } from '../../api/AdminApiService';
import type { Conversion } from '../../api/types';
import { PLATFORM_ROOT_TENANT_ID } from '../../model/members';
import { ErrorLine, Header, errText, useAdmin, useConfirm } from './common';
import { OrganizationsGrid } from './OrganizationsGrid';
import styles from './Admin.module.css';

/** A logo is a small mark: what the backend keeps at most. */
const MAX_LOGO_BYTES = 256 * 1024;
const LOGO_TYPES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif'];

interface Scope {
  home: Tenant | null;
  homeId: string;
  /** A platform administrator: homed in the platform root, or a member of
   *  it (studio-user's rule). Organizations live directly under the root,
   *  and only a platform administrator creates one there. */
  platform: boolean;
  orgs: Tenant[];
  /** Each organization's workspaces; a self-managed one's are not asked for. */
  workspaces: Record<string, Tenant[]>;
  /** Whether each organization is a vendor; one not read is left out. */
  vendors: Record<string, boolean>;
}

const isOrganization = (t: Tenant) => t.tenant_type === TENANT_TYPES.organization;

/** What the caller administers: the platform root's organizations for a
 *  platform administrator, the ones they belong to otherwise (as the shell's
 *  switcher lists them). */
async function readScope(): Promise<Scope> {
  const accounts = apiRegistry.getService(AccountsApiService);
  const admin = apiRegistry.getService(AdminApiService);
  const me = await accounts.getMe.fetch({ staleTime: 0 });
  const homeId = me?.subject_tenant_id ?? '';
  const home = homeId
    ? await accounts
        .getTenant({ tenantId: homeId })
        .fetch({ staleTime: 0 })
        .catch((e: unknown) => (isNotFound(e) ? null : Promise.reject(e)))
    : null;
  const held = (await admin.myMemberships.fetch({ staleTime: 0 }).catch(() => ({ items: [] }))).items ?? [];
  const platform =
    homeId === PLATFORM_ROOT_TENANT_ID ||
    held.some((m) => m.org_id === PLATFORM_ROOT_TENANT_ID && m.status === 'active');
  let orgs: Tenant[];
  if (platform) {
    orgs = (
      (await accounts.getOrganizations({ tenantId: PLATFORM_ROOT_TENANT_ID }).fetch({ staleTime: 0 }))?.items ?? []
    ).filter(isOrganization);
  } else {
    const resolved = await Promise.all(
      held.map((m) =>
        accounts
          .getTenant({ tenantId: m.org_id })
          .fetch({ staleTime: 0 })
          .catch(() => null)
      )
    );
    orgs = resolved.filter((t): t is Tenant => !!t && isOrganization(t));
    if (home && isOrganization(home) && !orgs.some((o) => o.id === home.id)) orgs.unshift(home);
  }
  const pairs = await Promise.all(
    orgs.map(async (org): Promise<[string, Tenant[]]> => {
      // A self-managed organization raises the barrier by design: don't even ask.
      if (org.self_managed) return [org.id, []];
      try {
        return [org.id, (await accounts.getWorkspaces({ organizationId: org.id }).fetch({ staleTime: 0 }))?.items ?? []];
      } catch {
        return [org.id, []];
      }
    })
  );
  const vendors = await Promise.all(
    orgs.map(async (org): Promise<[string, boolean] | null> => {
      try {
        return [org.id, (await admin.vendor({ orgId: org.id }).fetch({ staleTime: 0 })).vendor === true];
      } catch {
        // Not readable here: shown as unknown rather than as no vendor.
        return null;
      }
    })
  );
  return {
    home,
    homeId,
    platform,
    orgs,
    workspaces: Object.fromEntries(pairs),
    vendors: Object.fromEntries(vendors.filter((v): v is [string, boolean] => v !== null)),
  };
}

export function OrganizationsSection() {
  const { t } = useAdmin();
  const { org: picked } = useOrganization();
  const [scope, setScope] = useState<Scope | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  const [creating, setCreating] = useState(false);
  /** The organization a row's name was clicked for, over the path bar's. */
  const [chosen, setChosen] = useState<string | null>(null);
  const refresh = useCallback(() => setTick((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    readScope().then(
      (s) => live && setScope(s),
      (e: unknown) => {
        if (!live) return;
        setError(errText(e));
        setScope({ home: null, homeId: '', platform: false, orgs: [], workspaces: {}, vendors: {} });
      }
    );
    return () => {
      live = false;
    };
  }, [tick]);

  const platform = scope?.platform ?? false;
  const selected =
    scope?.orgs.find((o) => o.id === chosen) ??
    scope?.orgs.find((o) => o.id === picked?.id) ??
    (scope?.home && isOrganization(scope.home) ? scope.home : scope?.orgs[0]) ??
    null;

  return (
    <>
      <Header
        title={t('org_title')}
        info={<p>{t('org_about')}</p>}
        action={
          // Only a platform administrator creates an organization (under the
          // root); anybody else would be offered a create that can only fail.
          platform ? (
            <Button onClick={() => setCreating((c) => !c)} data-org-new>
              {t('org_new')}
            </Button>
          ) : undefined
        }
      />
      {scope && !platform && (
        <p className={styles.muted} data-org-new-platform-only>
          {t('org_new_platform_only')}
        </p>
      )}
      {error && <ErrorLine>{error}</ErrorLine>}
      {creating && platform && (
        <CreateOrganization
          parentId={PLATFORM_ROOT_TENANT_ID}
          onCreated={refresh}
          onDone={() => {
            setCreating(false);
            refresh();
          }}
        />
      )}
      {!scope ? (
        <p className={styles.muted}>{t('reading')}</p>
      ) : (
        <>
          {(platform || scope.orgs.length > 1) && (
            <OrganizationsGrid
              orgs={scope.orgs}
              workspaces={scope.workspaces}
              vendors={scope.vendors}
              selectedId={selected?.id ?? null}
              onSelect={setChosen}
            />
          )}
          {selected && (
            <OrganizationCard
              key={selected.id}
              org={selected}
              workspaces={scope.workspaces[selected.id] ?? []}
              isHome={selected.id === scope.home?.id}
              vendor={scope.vendors[selected.id]}
              platform={platform}
              onChanged={refresh}
            />
          )}
          {scope.home && <AccessMap scope={scope} />}
          {scope.homeId && <InboundConversions parentId={scope.homeId} tick={tick} onChanged={refresh} />}
        </>
      )}
    </>
  );
}

/** The organization a failed onboarding reports it created and left
 *  unfinished: its refusal says to repeat with `organization_id=<id>`. */
export function unfinishedOrganization(said: string): string | null {
  return /organization_id=([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})/i.exec(said)?.[1] ?? null;
}

function CreateOrganization({
  parentId,
  onCreated,
  onDone,
}: {
  parentId: string;
  /** The organization exists, but something after it failed: the list shows it. */
  onCreated: () => void;
  onDone: () => void;
}) {
  const { t } = useAdmin();
  const cache = useQueryCache();
  const [name, setName] = useState('');
  const [owner, setOwner] = useState('');
  const [vendor, setVendor] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The company's organization just made, its invitation shown once. */
  const [onboarded, setOnboarded] = useState<OnboardedOrganization | null>(null);
  /** The organization a failed onboarding created: the next attempt finishes
   *  it instead of creating another. */
  const [unfinished, setUnfinished] = useState<string | null>(null);

  const markVendor = async (api: AdminApiService, id: string) => {
    await api.setVendor(id).fetch({ vendor: true });
    // The shell's tabs read the flag too (Shared with): read it again.
    invalidateOrganizationVendor(cache, id);
  };

  const onboard = async (api: AdminApiService, firstOwner: string) => {
    let made: OnboardedOrganization;
    try {
      // Through studio-organizations: the tenant, role-based access and the
      // first owner's invitation, audited, whatever self-service says.
      made = await api.onboardOrganization.fetch({
        name: name.trim(),
        first_owner_email: firstOwner,
        ...(unfinished ? { organization_id: unfinished } : {}),
      });
    } catch (err) {
      const said = errText(err);
      const id = unfinishedOrganization(said) ?? unfinished;
      if (id) {
        // Created, not finished: the list shows it, and Create finishes it.
        setUnfinished(id);
        setError(t('org_onboard_unfinished', { error: said }));
        onCreated();
      } else {
        setError(said);
      }
      return;
    }
    // The token comes back once: keep it before anything else can fail, and
    // keep the card open until it is copied.
    setUnfinished(null);
    setName('');
    setOwner('');
    setOnboarded(made);
    onCreated();
    if (vendor) {
      try {
        await markVendor(api, made.organization.id);
      } catch (err) {
        setError(t('org_onboarded_vendor_failed', { error: errText(err) }));
      }
    }
    setVendor(false);
  };

  const create = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    const api = apiRegistry.getService(AdminApiService);
    const firstOwner = owner.trim();
    try {
      if (firstOwner) {
        await onboard(api, firstOwner);
        return;
      }
      let created: { id: string } | null = null;
      try {
        created = await api.createTenant.fetch({
          name: name.trim(),
          parent_id: parentId,
          tenant_type: TENANT_TYPES.organization,
        });
        if (vendor) await markVendor(api, created.id);
        setName('');
        setVendor(false);
        onDone();
      } catch (err) {
        if (created) {
          // Created, not marked: say so, and let the list show it.
          setName('');
          setError(t('org_create_vendor_failed', { error: errText(err) }));
          onCreated();
        } else {
          setError(errText(err));
        }
      }
    } finally {
      setBusy(false);
    }
  };

  if (onboarded) {
    return (
      <Card data-org-onboarded={onboarded.organization.id}>
        <CardContent className={styles.cardBody}>
          <h3 className={styles.subtitle}>{t('org_onboarded_title', { name: onboarded.organization.name })}</h3>
          <p className={styles.muted}>{t('org_onboarded_about', { email: onboarded.invitation.email })}</p>
          <ul className={styles.rows}>
            <li>
              <div className={styles.grow}>
                <div className={styles.sub}>{t('org_onboarded_token')}</div>
                <code className={styles.mono} data-org-onboarded-token>
                  {onboarded.invitation.token}
                </code>
              </div>
              <Button
                size="sm"
                variant="ghost"
                onClick={() => void navigator.clipboard?.writeText(onboarded.invitation.token)}
              >
                {t('copy')}
              </Button>
            </li>
          </ul>
          <div className={styles.inline}>
            <Button
              onClick={() => {
                setOnboarded(null);
                setError(null);
                onDone();
              }}
            >
              {t('org_onboarded_done')}
            </Button>
          </div>
          {error && <ErrorLine>{error}</ErrorLine>}
        </CardContent>
      </Card>
    );
  }

  return (
    <Card data-org-create>
      <CardContent className={styles.cardBody}>
        <h3 className={styles.subtitle}>{t('org_create_title')}</h3>
        <p className={styles.muted}>{t('org_create_about')}</p>
        <form className={styles.inline} onSubmit={(e) => void create(e)}>
          <Input
            className={styles.search}
            autoFocus
            aria-label={t('org_create_name')}
            placeholder={t('org_create_placeholder')}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          <Input
            className={styles.search}
            type="email"
            aria-label={t('org_create_owner')}
            placeholder={t('org_create_owner_placeholder')}
            value={owner}
            onChange={(e) => setOwner(e.target.value)}
            data-org-create-owner
          />
          <label className={styles.check}>
            <Checkbox checked={vendor} onCheckedChange={(v) => setVendor(v === true)} data-org-create-vendor />
            {t('org_create_vendor')}
          </label>
          <Button type="submit" disabled={busy || !name.trim() || (unfinished !== null && !owner.trim())}>
            {t('org_create')}
          </Button>
        </form>
        <p className={styles.muted}>{t('org_create_hint')}</p>
        <p className={styles.muted}>{t('org_create_owner_hint')}</p>
        {error && <ErrorLine>{error}</ErrorLine>}
      </CardContent>
    </Card>
  );
}

function OrganizationCard({
  org,
  workspaces,
  isHome,
  vendor,
  platform,
  onChanged,
}: {
  org: Tenant;
  workspaces: Tenant[];
  isHome: boolean;
  /** Whether it is a vendor; undefined when it could not be read. */
  vendor: boolean | undefined;
  /** The caller is a platform administrator, who alone marks a vendor. */
  platform: boolean;
  onChanged: () => void;
}) {
  const { t } = useAdmin();
  const api = apiRegistry.getService(AdminApiService);
  const removal = apiRegistry.getService(TenantRemovalApiService);
  const [ask, confirmDialog] = useConfirm();
  const [renaming, setRenaming] = useState(false);
  const [renameTo, setRenameTo] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [requested, setRequested] = useState(false);
  const [markingVendor, setMarkingVendor] = useState(false);
  const cache = useQueryCache();

  const markVendor = async (next: boolean) => {
    setMarkingVendor(true);
    setError(null);
    try {
      await api.setVendor(org.id).fetch({ vendor: next });
      // The shell's tabs read the flag too (Shared with): read it again.
      invalidateOrganizationVendor(cache, org.id);
      onChanged();
    } catch (e) {
      setError(errText(e));
    } finally {
      setMarkingVendor(false);
    }
  };

  const saveRename = async () => {
    const next = renameTo.trim();
    if (!next || next === org.name) {
      setRenaming(false);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.renameTenant(org.id).fetch({ name: next });
      setRenaming(false);
      onChanged();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const request = async () => {
    setError(null);
    try {
      await api
        .requestConversion(org.id)
        .fetch({ target_mode: org.self_managed ? 'managed' : 'self_managed', comment: 'Requested from the Studio portal' });
      setRequested(true);
      onChanged();
    } catch (e) {
      setError(errText(e));
    }
  };

  const requestMode = () => {
    // The barrier is easy to raise and deliberately hard to lower — make sure
    // nobody locks themselves out by accident.
    if (org.self_managed) {
      void request();
      return;
    }
    ask(
      { title: t('org_self_managed_confirm_title', { name: org.name }), body: t('org_self_managed_confirm'), confirmLabel: t('org_to_self_managed') },
      request
    );
  };

  return (
    <>
      <Card data-org-card={org.id}>
        <CardContent className={styles.cardBody}>
          <div className={styles.inline}>
            {renaming ? (
              <>
                <Input
                  className={styles.search}
                  autoFocus
                  aria-label={t('org_rename')}
                  value={renameTo}
                  onChange={(e) => setRenameTo(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') void saveRename();
                    if (e.key === 'Escape') setRenaming(false);
                  }}
                />
                <Button size="sm" disabled={busy || !renameTo.trim()} onClick={() => void saveRename()}>
                  {t('save')}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setRenaming(false)}>
                  {t('cancel')}
                </Button>
              </>
            ) : (
              <>
                <h3 className={styles.subtitle}>{org.name}</h3>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    setRenameTo(org.name);
                    setRenaming(true);
                  }}
                  data-org-rename
                >
                  {t('org_rename')}
                </Button>
              </>
            )}
          </div>
          <ul className={styles.rows}>
            <li>
              <div className={styles.grow}>
                <div className={styles.sub}>{t('org_id')}</div>
                <code className={styles.mono}>{org.id}</code>
              </div>
              <Button size="sm" variant="ghost" onClick={() => void navigator.clipboard?.writeText(org.id)}>
                {t('copy')}
              </Button>
            </li>
            <li>
              <LogoControl orgId={org.id} />
            </li>
            <li>
              <div className={styles.grow}>
                <div className={styles.sub}>{t('org_mode')}</div>
                <div className={styles.inline}>
                  <Badge variant="secondary">{t('org_type_organization')}</Badge>
                  <Badge variant={org.self_managed ? 'warning' : 'info'}>
                    {org.self_managed ? t('org_self_managed') : t('org_managed')}
                  </Badge>
                  {requested && <Badge variant="info">{t('org_conversion_requested')}</Badge>}
                </div>
              </div>
              {org.self_managed && !isHome ? (
                <span className={styles.sub} title={t('org_requested_inside_hint')}>
                  {t('org_requested_inside')}
                </span>
              ) : (
                <Button size="sm" variant="outline" title={t('org_mode_hint')} onClick={requestMode} data-org-mode>
                  {org.self_managed ? t('org_to_managed') : t('org_to_self_managed')}
                </Button>
              )}
            </li>
            <li data-org-vendor-row>
              <div className={styles.grow}>
                <div className={styles.sub}>{t('org_vendor')}</div>
                <div>
                  {vendor === undefined ? '—' : vendor ? t('org_vendor_is') : t('org_vendor_is_not')}
                </div>
                <div className={styles.sub}>{t('org_vendor_about')}</div>
              </div>
              {platform && vendor !== undefined && (
                <Switch
                  size="sm"
                  checked={vendor}
                  disabled={markingVendor}
                  onCheckedChange={(on) => void markVendor(on)}
                  aria-label={t('org_vendor')}
                  data-org-vendor={org.id}
                />
              )}
            </li>
            <li>
              <div className={styles.grow}>
                <div className={styles.sub}>{t('org_workspaces')}</div>
                <div>{t.count('org_workspace_count', workspaces.length)}</div>
              </div>
            </li>
          </ul>
          {error && <ErrorLine>{error}</ErrorLine>}
        </CardContent>
      </Card>

      {!isHome && (
        <Card className={styles.danger} data-org-danger>
          <CardContent className={styles.cardBody}>
            <h3 className={styles.subtitle}>{t('danger_zone')}</h3>
            <ul className={styles.rows}>
              <li>
                <div className={styles.grow}>
                  <div className={styles.name}>{t('org_delete')}</div>
                  <div className={styles.sub}>{t('org_delete_about')}</div>
                </div>
                <Button
                  variant="destructive"
                  onClick={() =>
                    ask(
                      {
                        title: t('org_delete_confirm', { name: org.name }),
                        body: t('org_delete_confirm_body', { workspaces: workspaces.length }),
                        confirmLabel: t('org_delete'),
                      },
                      // Through studio-organizations: the memberships end, and
                      // its workspaces and projects go first (cascade).
                      async () => {
                        await removal.deleteOrganization(org.id, true).fetch(undefined);
                        onChanged();
                      }
                    )
                  }
                  data-org-delete
                >
                  {t('org_delete')}
                </Button>
              </li>
            </ul>
          </CardContent>
        </Card>
      )}
      {confirmDialog}
    </>
  );
}

/** Set or remove the organization's logo. The backend says who may; anybody else is told so. */
function LogoControl({ orgId }: { orgId: string }) {
  const { t } = useAdmin();
  const api = apiRegistry.getService(AdminApiService);
  const input = useRef<HTMLInputElement | null>(null);
  const [logo, setLogo] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    api
      .logo({ orgId })
      .fetch({ staleTime: 0 })
      .then(
        (l) => live && setLogo(`data:${l.content_type};base64,${l.data}`),
        // None (404), or not readable here: the initial is shown either way.
        () => live && setLogo(null)
      );
    return () => {
      live = false;
    };
  }, [api, orgId]);

  const pick = async (file: File | undefined) => {
    if (!file) return;
    if (!LOGO_TYPES.includes(file.type)) {
      setError(t('logo_bad_type'));
      return;
    }
    if (file.size > MAX_LOGO_BYTES) {
      setError(t('logo_too_big', { size: Math.ceil(file.size / 1024), max: MAX_LOGO_BYTES / 1024 }));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      let binary = '';
      for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
      const kept = await api.setLogo(orgId).fetch({ content_type: file.type, data: btoa(binary) });
      setLogo(`data:${kept.content_type};base64,${kept.data}`);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
      if (input.current) input.current.value = '';
    }
  };

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.deleteLogo(orgId).fetch(undefined);
      setLogo(null);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      {logo ? <img className={styles.logo} src={logo} alt="" /> : <span className={styles.logo} />}
      <div className={styles.grow}>
        <div className={styles.sub}>{t('logo')}</div>
        <div className={styles.sub}>{t('logo_about')}</div>
        {error && <ErrorLine>{error}</ErrorLine>}
      </div>
      <input
        ref={input}
        type="file"
        accept={LOGO_TYPES.join(',')}
        hidden
        onChange={(e) => void pick(e.target.files?.[0])}
      />
      <Button size="sm" variant="ghost" disabled={busy} onClick={() => input.current?.click()} data-org-logo>
        {busy ? t('saving') : logo ? t('logo_change') : t('logo_add')}
      </Button>
      {logo && (
        <Button size="sm" variant="ghost" disabled={busy} onClick={() => void remove()}>
          {t('logo_remove')}
        </Button>
      )}
    </>
  );
}

/** The tenant hierarchy IS the privilege system: the caller's home anchors
 *  their scope (its subtree), and self-managed raises a visibility barrier. */
function AccessMap({ scope }: { scope: Scope }) {
  const { t } = useAdmin();
  const home = scope.home;
  if (!home) return null;
  const homeIsOrg = isOrganization(home);
  return (
    <Card data-org-access-map>
      <CardContent className={styles.cardBody}>
        <h3 className={styles.subtitle}>{t('org_access_map')}</h3>
        <p className={styles.muted}>{t('org_access_map_about')}</p>
        <ul className={styles.tree}>
          <li>
            <strong>{home.name}</strong> <Badge variant="info">{t('org_you_are_here')}</Badge>
            <ul>
              {homeIsOrg
                ? (scope.workspaces[home.id] ?? []).map((w) => <li key={w.id}>{w.name}</li>)
                : scope.orgs.map((o) => (
                    <li key={o.id} className={o.self_managed ? styles.dim : undefined}>
                      {o.name}{' '}
                      {o.self_managed && (
                        <Badge variant="warning" title={t('org_barrier_hint')}>
                          {t('org_subtree_hidden')}
                        </Badge>
                      )}
                      {!o.self_managed && (
                        <ul>
                          {(scope.workspaces[o.id] ?? []).map((w) => (
                            <li key={w.id}>{w.name}</li>
                          ))}
                        </ul>
                      )}
                    </li>
                  ))}
            </ul>
          </li>
        </ul>
        <p className={styles.muted}>{t('org_access_map_enforcement')}</p>
      </CardContent>
    </Card>
  );
}

/** Mode conversions that need the caller's consent. Discovery is best-effort. */
function InboundConversions({ parentId, tick, onChanged }: { parentId: string; tick: number; onChanged: () => void }) {
  const { t } = useAdmin();
  const api = apiRegistry.getService(AdminApiService);
  const [inbound, setInbound] = useState<Conversion[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [mine, setMine] = useState(0);

  useEffect(() => {
    let live = true;
    api
      .inboundConversions({ parentId })
      .fetch({ staleTime: 0 })
      .then(
        (page) => live && setInbound((page.items ?? []).filter((c) => c.status === 'pending')),
        () => undefined
      );
    return () => {
      live = false;
    };
  }, [api, parentId, tick, mine]);

  const decide = async (c: Conversion, status: 'approved' | 'rejected') => {
    setError(null);
    try {
      await api.decideConversion(parentId, c.request_id ?? c.id ?? '').fetch({ status });
      setMine((n) => n + 1);
      onChanged(); // the self_managed flag may have flipped
    } catch (e) {
      setError(errText(e));
    }
  };

  if (inbound.length === 0 && !error) return null;
  return (
    <Card data-org-conversions>
      <CardContent className={styles.cardBody}>
        <h3 className={styles.subtitle}>{t('org_conversions')}</h3>
        {error && <ErrorLine>{error}</ErrorLine>}
        <ul className={styles.rows}>
          {inbound.map((c) => (
            <li key={c.request_id ?? c.id}>
              <div className={styles.grow}>
                <div className={styles.name}>
                  {c.child_tenant_name ?? c.tenant_id} → {c.target_mode}
                </div>
                <div className={styles.sub}>{t('org_conversion_expires', { at: c.expires_at ?? '—' })}</div>
              </div>
              <Button size="sm" onClick={() => void decide(c, 'approved')}>
                {t('approve')}
              </Button>
              <Button size="sm" variant="outline" onClick={() => void decide(c, 'rejected')}>
                {t('reject')}
              </Button>
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}
