/**
 * UserMenu Component
 *
 * The signed-in identity, now in the top bar's right-hand cluster rather than at
 * the foot of the menu: the menu became a drawer that is closed most of the
 * time, and sign-out cannot live behind a hidden panel.
 *
 * A platform administrator also finds the organization requests here
 * (ADR-0051 §5): the menu is the one control that stays when they have no
 * organization in scope, or none at all.
 *
 * Profile — the person, their identities and their own connections — opens from
 * here, as the prototype's account button did: a screen no tab lists
 * (`/profile`, admin-mfe), asked for the way a tab click asks.
 *
 * About this Studio — which build of every part runs here, for a bug report —
 * opens from here too, for everybody (`AboutStudio.tsx`).
 */

// @cpt-dod:cpt-studiofrontend-dod-shell-levels-chain:p1
import React, { useCallback, useState } from 'react';
import {
  useFrontX,
  useAppDispatch,
  useAppSelector,
  clearUser,
  eventBus,
  useDomainExtensions,
  FRONTX_SCREEN_DOMAIN,
  type HeaderState,
} from '@gears-frontx/react';
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from '@gears-frontx/ui-kit/dropdown-menu';
import { Avatar, AvatarImage, AvatarFallback } from '@gears-frontx/ui-kit/avatar';
import { Skeleton } from '@gears-frontx/ui-kit/skeleton';
import { Building2, ChevronsUpDown, CircleUserRound, Inbox, Info, Languages, LogOut, Moon, PanelLeft, PanelTop, Shield, Server, Sun } from 'lucide-react';
import { useThemeChoice } from '@/app/preferences/theme';
import { LANGUAGE_CHOICES, languageEntry, useLanguageChoice, type LanguageChoice } from '@/app/preferences/language';
import { toast } from '@gears-frontx/ui-kit/toast';
import { useShellLayout, type ShellLayout } from '@/app/preferences/shellLayout';
import { cn } from '@/app/lib/utils';
import { type StudioScreenExtension } from '@/app/mfe/screenLevels';
import { useAdminLevels } from './usePlatformAdmin';
import { useShellText } from '@/app/i18n/shellTranslations';
import { OrganizationRequestsDialog, useDecidesRequests } from './OrganizationRequests';
import { AboutStudioDialog } from './AboutStudio';
import { env } from '@/app/config/env';

/** The route of the Profile screen the menu opens. */
export const PROFILE_ROUTE = '/profile';

/** First letters of the first two words of the name, or of the email. */
function initialsOf(user: { displayName?: string; email?: string } | null | undefined): string {
  const name = user?.displayName?.trim() || user?.email || '';
  return (
    name
      .split(/\s+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((part) => part[0]!.toUpperCase())
      .join('') || '?'
  );
}

export interface UserMenuProps {
  /**
   * `avatar`: the top bar's round avatar. `sidebar`: the sidebar's foot —
   * the avatar beside the name, the menu opening upward; `rail` the same,
   * folded to the avatar alone.
   */
  variant?: 'avatar' | 'sidebar' | 'rail';
}

/** First Strong Isolate and Pop Directional Isolate: a name keeps its own direction beside another's. */
const ISOLATE = String.fromCharCode(0x2068);
const POP = String.fromCharCode(0x2069);

export const UserMenu: React.FC<UserMenuProps> = ({ variant = 'avatar' }) => {
  const t = useShellText();
  const { auth } = useFrontX();
  const dispatch = useAppDispatch();
  const headerState = useAppSelector((state) => state['layout/header'] as HeaderState | undefined);
  const user = headerState?.user;
  const loading = headerState?.loading ?? false;
  const decidesRequests = useDecidesRequests();
  // The platform and Admin are offered once some screen lives there (ADR-0069),
  // and only to the platform administrator.
  const screens = useDomainExtensions(FRONTX_SCREEN_DOMAIN) as StudioScreenExtension[];
  const { platform: hasPlatform, admin: hasAdmin } = useAdminLevels(screens);
  const profile = screens.find((screen) => screen.presentation?.route === PROFILE_ROUTE);
  // The person's theme: applied once their preferences answer, switched here.
  const [theme, chooseTheme] = useThemeChoice();
  // The person's language: remembered in their preferences, applied at sign-in.
  const [language, chooseLanguage] = useLanguageChoice();
  // A language chosen by mistake may be one the person cannot read: the toast
  // that follows offers the way back, named in the language they came from.
  const switchLanguage = (next: LanguageChoice) => {
    const previous = language;
    if (next === previous) return;
    chooseLanguage(next);
    const was = languageEntry(previous);
    const now = languageEntry(next);
    toast.add({
      // Each name isolated (U+2068…U+2069), so Arabic beside English keeps its order.
      title: now.label === now.english ? now.label : `${ISOLATE}${now.label}${POP} · ${ISOLATE}${now.english}${POP}`,
      timeout: 15_000,
      actionProps: {
        children: `↩ ${was.label}`,
        lang: was.value,
        dir: was.dir,
        'data-language-undo': previous,
        onClick: () => chooseLanguage(previous),
      } as React.ButtonHTMLAttributes<HTMLButtonElement>,
    });
  };
  // The shell's layout, the person's choice: switched here, live.
  const [layout, chooseLayout] = useShellLayout();
  const [requestsOpen, setRequestsOpen] = useState(false);
  const closeRequests = useCallback(() => setRequestsOpen(false), []);
  const [aboutOpen, setAboutOpen] = useState(false);

  const signOut = useCallback(async () => {
    dispatch(clearUser());
    // RP-initiated logout redirects to the IdP; static-token sessions end
    // locally and the AuthGate flips to the login screen via subscribe().
    const transition = await auth?.logout();
    if (transition?.type === 'redirect') window.location.href = transition.redirectUrl;
  }, [auth, dispatch]);

  if (loading) {
    return <Skeleton className={cn('size-8 rounded-full', variant === 'sidebar' && 'ml-1')} />;
  }

  const label = user?.displayName || user?.email || 'User';

  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger
          aria-label={label}
          title={variant === 'rail' ? label : undefined}
          className={cn(
            'outline-none focus-visible:ring-2 focus-visible:ring-ring',
            variant === 'sidebar'
              ? 'flex min-w-0 flex-1 items-center gap-2 rounded-md p-1 text-left hover:bg-[var(--sidebar-accent)]'
              : 'rounded-full'
          )}
        >
          <Avatar className={variant === 'avatar' ? undefined : 'size-7 shrink-0'}>
            {user?.avatarUrl && <AvatarImage src={user.avatarUrl} alt={label} />}
            <AvatarFallback>{initialsOf(user)}</AvatarFallback>
          </Avatar>
          {variant === 'sidebar' && (
            <>
              <span className="min-w-0 flex-1 truncate text-body font-medium text-[var(--sidebar-foreground)]">{label}</span>
              <ChevronsUpDown aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
            </>
          )}
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align={variant === 'avatar' ? 'end' : 'start'}
          side={variant === 'avatar' ? undefined : 'top'}
          sideOffset={6}
          className="min-w-56 rounded-lg"
        >
          <div className="px-2 py-1.5">
            <div className="truncate text-body font-medium text-foreground">{label}</div>
            {user?.displayName && user?.email && (
              <div className="truncate text-label text-muted-foreground">{user.email}</div>
            )}
          </div>
          <DropdownMenuSeparator />
          {profile && (
            <DropdownMenuItem
              onClick={() => eventBus.emit('app/context/screen/requested', { extensionId: profile.id })}
            >
              <CircleUserRound aria-hidden="true" />
              {t('user_menu_profile')}
            </DropdownMenuItem>
          )}
          <DropdownMenuItem
            onClick={() => eventBus.emit('app/context/level/requested', { level: 'organization' })}
          >
            <Building2 aria-hidden="true" />
            {t('user_menu_organization')}
          </DropdownMenuItem>
          {hasPlatform && (
            <DropdownMenuItem
              onClick={() => eventBus.emit('app/context/level/requested', { level: 'platform' })}
            >
              <Server aria-hidden="true" />
              {t('user_menu_platform')}
            </DropdownMenuItem>
          )}
          {hasAdmin && (
            <DropdownMenuItem
              onClick={() => eventBus.emit('app/context/level/requested', { level: 'admin' })}
            >
              <Shield aria-hidden="true" />
              {t('user_menu_admin')}
            </DropdownMenuItem>
          )}
          {decidesRequests && (
            <DropdownMenuItem onClick={() => setRequestsOpen(true)}>
              <Inbox aria-hidden="true" />
              {t('user_menu_organization_requests')}
            </DropdownMenuItem>
          )}
          <DropdownMenuItem
            onClick={() => chooseTheme(theme === 'dark' ? 'light' : 'dark')}
            data-theme-toggle
          >
            {theme === 'dark' ? <Sun aria-hidden="true" /> : <Moon aria-hidden="true" />}
            {theme === 'dark' ? t('user_menu_theme_light') : t('user_menu_theme_dark')}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          {/* The person's language: a submenu, so the list can grow past two. */}
          <DropdownMenuSub>
            <DropdownMenuSubTrigger data-language-menu>
              <Languages aria-hidden="true" />
              {/* Always also "Language" in English: the way back out of a language one cannot read. */}
              <span className="flex-1">
                {t('user_menu_language')}
                {language !== 'en' && <span className="text-muted-foreground" lang="en" dir="ltr"> · Language</span>}
              </span>
              <span className="text-muted-foreground">{languageEntry(language).label}</span>
            </DropdownMenuSubTrigger>
            <DropdownMenuSubContent>
              <DropdownMenuRadioGroup value={language} onValueChange={(value) => switchLanguage(value as LanguageChoice)}>
                {LANGUAGE_CHOICES.map((choice) => (
                  <DropdownMenuRadioItem
                    key={choice.value}
                    value={choice.value}
                    closeOnClick
                    data-language-choice={choice.value}
                  >
                    <span className="flex-1" lang={choice.value} dir={choice.dir} style={{ textAlign: 'start' }}>
                      {choice.label}
                    </span>
                    {choice.english !== choice.label && (
                      <span className="text-muted-foreground" lang="en" dir="ltr" style={{ marginInlineEnd: '1.25rem' }}>{choice.english}</span>
                    )}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuSubContent>
          </DropdownMenuSub>
          <DropdownMenuSeparator />
          {/* The shell's layout: the top bar, or the sidebar (the designer's). */}
          <DropdownMenuGroup>
            <DropdownMenuLabel className="text-label text-muted-foreground">{t('user_menu_layout')}</DropdownMenuLabel>
            <DropdownMenuRadioGroup value={layout} onValueChange={(value) => chooseLayout(value as ShellLayout)}>
              <DropdownMenuRadioItem value="top" closeOnClick data-layout-choice="top">
                <PanelTop aria-hidden="true" />
                {t('user_menu_layout_top')}
              </DropdownMenuRadioItem>
              <DropdownMenuRadioItem value="sidebar" closeOnClick data-layout-choice="sidebar">
                <PanelLeft aria-hidden="true" />
                {t('user_menu_layout_sidebar')}
              </DropdownMenuRadioItem>
            </DropdownMenuRadioGroup>
          </DropdownMenuGroup>
          <DropdownMenuSeparator />
          <DropdownMenuItem onClick={() => setAboutOpen(true)} data-about-studio>
            <Info aria-hidden="true" />
            {t('user_menu_about', { product: env.productName })}
          </DropdownMenuItem>
          <DropdownMenuItem onClick={() => void signOut()}>
            <LogOut aria-hidden="true" />
            {t('user_menu_sign_out')}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      {requestsOpen && <OrganizationRequestsDialog onClose={closeRequests} />}
      <AboutStudioDialog open={aboutOpen} onOpenChange={setAboutOpen} />
    </>
  );
};

UserMenu.displayName = 'UserMenu';
