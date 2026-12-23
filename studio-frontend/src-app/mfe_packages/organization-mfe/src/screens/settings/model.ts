/**
 * Organization › Settings' rules, apart from the markup. The prototype kept
 * an organization's own settings in Admin › Organizations (`org-admin.tsx`'s
 * card for the organization picked in the header); these are its rules.
 */

/** A logo is a small mark: what the backend keeps at most. */
export const MAX_LOGO_BYTES = 256 * 1024;
export const LOGO_TYPES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif'] as const;

export type LogoProblem =
  | { kind: 'type' }
  | { kind: 'size'; sizeKb: number; maxKb: number };

/** Why a picked file cannot be a logo, or null when it can be sent. */
export function logoProblem(file: { type: string; size: number }): LogoProblem | null {
  if (!(LOGO_TYPES as readonly string[]).includes(file.type)) return { kind: 'type' };
  if (file.size > MAX_LOGO_BYTES) {
    return { kind: 'size', sizeKb: Math.ceil(file.size / 1024), maxKb: MAX_LOGO_BYTES / 1024 };
  }
  return null;
}

/** The bytes as base64, in chunks a call's argument list can hold. */
export function base64Of(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(binary);
}

export const logoSrc = (logo: { content_type: string; data: string }): string =>
  `data:${logo.content_type};base64,${logo.data}`;

/**
 * What the management row offers. The barrier is easy to raise and hard to
 * lower: a self-managed organization that is not the caller's home is asked
 * from inside it, so it offers nothing here; raising it is asked first.
 */
export type ModeAction =
  | { kind: 'request'; target: 'managed' | 'self_managed'; confirm: boolean }
  | { kind: 'inside' };

export function modeAction(selfManaged: boolean, isHome: boolean): ModeAction {
  if (selfManaged && !isHome) return { kind: 'inside' };
  return selfManaged
    ? { kind: 'request', target: 'managed', confirm: false }
    : { kind: 'request', target: 'self_managed', confirm: true };
}

/**
 * What an organization holds, for the confirmation before deleting it: its
 * workspaces, and its projects — the workspaces' children, and whatever else
 * hangs straight under the organization (the New project wizard may put a
 * project there). Null while either count is unknown.
 */
export function heldBy(
  orgChildCount: number | undefined,
  workspaces: readonly { child_count: number }[] | undefined
): { workspaces: number; projects: number } | null {
  if (orgChildCount === undefined || workspaces === undefined) return null;
  const inWorkspaces = workspaces.reduce((sum, w) => sum + (w.child_count ?? 0), 0);
  const direct = Math.max(0, orgChildCount - workspaces.length);
  return { workspaces: workspaces.length, projects: inWorkspaces + direct };
}

/**
 * The screens that hold the rest of an organization's settings, as the
 * prototype's "Admin settings" led there. They are the organization's own
 * (`/manage/…`, not in the tabs): Admin is the platform administrator's alone,
 * so an owner reaches members, access, secrets and the model from here.
 */
export const ADMIN_LINKS = [
  { key: 'people', route: '/manage/people' },
  { key: 'access', route: '/manage/access' },
  { key: 'secrets', route: '/manage/secrets' },
  { key: 'connections', route: '/connections' },
  { key: 'domain_model', route: '/manage/domain-model' },
  { key: 'objects', route: '/manage/objects' },
  { key: 'views', route: '/manage/views' },
] as const;

/** Studio's own CI, the one value this screen names; every other comes with a kit. */
export const STUDIO_CI = 'studio';

/**
 * A CI's name: Studio's own in this screen's words (`studioName`), another by
 * the label the server sends with its option (its kit's), and a value with no
 * label (a server from before labels, a choice whose kit went away) as it is
 * spelled.
 */
export function ciName(
  ci: string,
  options: readonly { ci: string; label?: string | null }[],
  studioName: string
): string {
  if (ci === STUDIO_CI) return studioName;
  return options.find((o) => o.ci === ci)?.label || ci;
}

export interface CiRow {
  /** What is in force. */
  effective: string;
  /** The stored choice, when it is not in force (its kit went away). */
  keptChoice: string | null;
  /** What the switch offers: every option but the one chosen (so a kept choice can be taken back). */
  offers: { ci: string; available: boolean; requiresKit: string | null }[];
  /** Whether there is a choice to make here at all: some CI besides Studio's own can be chosen, or was. */
  switchable: boolean;
}

/**
 * The CI row of Organization › Settings (ADR-0090 §3). The switch is offered
 * only where a kit brings another CI to this organization or one was chosen
 * before; otherwise the row only says that builds run on Studio's own CI.
 */
export function ciRow(view: {
  ci: string;
  effective_ci: string;
  options: { ci: string; requires_kit?: string | null; available: boolean }[];
}): CiRow {
  const offers = view.options
    .filter((o) => o.ci !== view.ci)
    .map((o) => ({ ci: o.ci, available: o.available, requiresKit: o.requires_kit ?? null }));
  return {
    effective: view.effective_ci,
    keptChoice: view.ci !== view.effective_ci ? view.ci : null,
    offers,
    switchable: view.options.some((o) => o.ci !== STUDIO_CI && o.available) || view.ci !== STUDIO_CI,
  };
}
