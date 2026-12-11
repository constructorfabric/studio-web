/**
 * FrontX's MFE lifecycle with our shadow styles on top. When the warm cache
 * holds every sheet a shadow root needs, the mount adopts constructed sheets
 * instead of cloning `<link>`s that load after it, so the first paint is
 * styled; otherwise it takes FrontX's path and warms the cache for the next
 * mount. Both paths rank the same sheets in the same order: the host's,
 * FrontX's own base resets, the MFE's CSS, `additionalStyles` (the kit theme on
 * `:host`), then a transparent host.
 */
import {
  FRONTX_SHARED_PROPERTY_LANGUAGE,
  FRONTX_SHARED_PROPERTY_THEME,
  SUPPORTED_LANGUAGES,
  ThemeAwareReactLifecycle,
  type Language,
  type ChildMfeBridge,
  type FrontXApp,
  type MfeMountContext,
} from '@gears-frontx/react';
import { RTL_LANGUAGES, toKitTheme } from '../host/useHostChrome';
import { KIT_THEME_HOST_ATTR } from './anchorKitThemeOnShadowHost';
import {
  ADOPTED_HOST_STYLE_ATTR,
  constructedSheetsSupported,
  prewarmShadowStyles,
  remoteStylesheetHrefs,
  sheetFromText,
  supersedeLink,
  warmShadowStyles,
} from './shadowStyles';

const STUDIO_STYLES_ATTR = 'data-studio-mfe-styles';

/** FrontX's resets paint `:host` with `--background`, over the page the shell paints itself. */
const TRANSPARENT_HOST = ':host { background-color: transparent; }';
/** An empty dictionary registered on each language change: see followPortalLanguage. */
const REALM_LANGUAGE_NAMESPACE = 'studio.realm.language';

/** The id FrontX gives its base resets `<style>` (`BASE_RESETS_STYLE_ID`, not exported). */
const BASE_RESETS_STYLE_ID = '__frontx-base-resets__';

/** One `<style>` per `name`, reused across mounts and kept last. */
function appendStyle(container: ShadowRoot, name: string, css: string): void {
  const style =
    container.querySelector<HTMLStyleElement>(`style[${STUDIO_STYLES_ATTR}="${name}"]`) ?? document.createElement('style');
  style.setAttribute(STUDIO_STYLES_ATTR, name);
  style.textContent = css;
  container.appendChild(style);
}

export abstract class StudioMfeLifecycle extends ThemeAwareReactLifecycle {
  /**
   * Shadow roots whose last mount adopted constructed sheets, `additionalStyles`
   * among them, with how many of those sheets are the host's.
   */
  private readonly adopted = new WeakMap<ShadowRoot, number>();

  /** Per mounted shadow root, what stops its host following the portal theme. */
  private readonly themeFollowers = new WeakMap<ShadowRoot, () => void>();

  /** Per mounted shadow root, what stops it following the portal language. */
  private readonly languageFollowers = new WeakMap<ShadowRoot, () => void>();

  constructor(
    private readonly frontx: FrontXApp,
    private readonly additionalStyles: string
  ) {
    super(frontx);
  }

  /**
   * The shadow host carries the portal's palette (`data-kit-theme`), kept in
   * step with the theme property, so the kit theme's palette blocks reach every
   * node of the MFE (see `anchorKitThemeOnShadowHost`). Before #1075 a screen
   * took the dark palette only when its own root carried `data-theme`, and a
   * root that did not (the organization's Overview, Workspaces, Inbox) stayed
   * light on a dark page.
   */
  override mount(container: Element | ShadowRoot, bridge: ChildMfeBridge, mountContext?: MfeMountContext): void {
    if (container instanceof ShadowRoot) {
      this.followPortalTheme(container, bridge);
      this.followPortalLanguage(container, bridge);
    }
    super.mount(container, bridge, mountContext);
  }

  override async unmount(container: Element | ShadowRoot): Promise<void> {
    if (container instanceof ShadowRoot) {
      this.themeFollowers.get(container)?.();
      this.themeFollowers.delete(container);
      this.languageFollowers.get(container)?.();
      this.languageFollowers.delete(container);
    }
    await super.unmount(container);
  }

  private followPortalTheme(shadowRoot: ShadowRoot, bridge: ChildMfeBridge): void {
    this.themeFollowers.get(shadowRoot)?.();
    const host = shadowRoot.host;
    const paint = (value: unknown) => {
      host.setAttribute(KIT_THEME_HOST_ATTR, toKitTheme(typeof value === 'string' ? value : 'default'));
    };
    paint(bridge.getProperty(FRONTX_SHARED_PROPERTY_THEME)?.value);
    this.themeFollowers.set(
      shadowRoot,
      bridge.subscribeToProperty(FRONTX_SHARED_PROPERTY_THEME, (property) => paint(property.value))
    );
  }

  /**
   * The realm's own i18n registry follows the portal language, and the shadow
   * host its text direction. Each MFE runs in a realm of its own whose registry
   * starts in English; before this only roots that called `useHostChrome`
   * switched it, so the organization's screens, Issues, Tests, Kits, the
   * Spec graph and the Overview cards stayed English with complete dictionaries.
   */
  private followPortalLanguage(shadowRoot: ShadowRoot, bridge: ChildMfeBridge): void {
    this.languageFollowers.get(shadowRoot)?.();
    const host = shadowRoot.host as HTMLElement;
    const apply = (value: unknown) => {
      if (typeof value !== 'string') return;
      host.dir = RTL_LANGUAGES.includes(value) ? 'rtl' : 'ltr';
      host.lang = value;
      const registry = this.frontx.i18nRegistry;
      if (!registry || !SUPPORTED_LANGUAGES.some((entry) => entry.code === value)) return;
      if (registry.getLanguage() === value) return;
      // setLanguage tells subscribers only when it registers a namespace, and it
      // skips screen dictionaries (they load lazily): a realm with nothing but
      // screens would switch silently. Registering an empty one wakes every
      // screen, which then loads its own dictionary for the new language.
      void registry.setLanguage(value as Language).then(() => registry.register(REALM_LANGUAGE_NAMESPACE, value as Language, {}));
    };
    apply(bridge.getProperty(FRONTX_SHARED_PROPERTY_LANGUAGE)?.value);
    this.languageFollowers.set(
      shadowRoot,
      bridge.subscribeToProperty(FRONTX_SHARED_PROPERTY_LANGUAGE, (property) => apply(property.value))
    );
  }

  protected override adoptHostStylesIntoShadowRoot(shadowRoot: ShadowRoot): void {
    const warm = constructedSheetsSupported() ? warmShadowStyles(shadowRoot) : null;
    if (!warm) {
      if (this.adopted.delete(shadowRoot)) shadowRoot.adoptedStyleSheets = [];
      const hrefs = remoteStylesheetHrefs(shadowRoot);
      super.adoptHostStylesIntoShadowRoot(shadowRoot);
      prewarmShadowStyles(hrefs);
      return;
    }
    shadowRoot.adoptedStyleSheets = [...warm.sheets, sheetFromText(this.additionalStyles), sheetFromText(TRANSPARENT_HOST)];
    for (const link of warm.supersededLinks) supersedeLink(link);
    for (const stale of shadowRoot.querySelectorAll(`[${ADOPTED_HOST_STYLE_ATTR}]`)) stale.remove();
    // Never adopted (cross-origin, `@font-face` only), so cloned in as FrontX does.
    for (const link of warm.crossOriginLinks) {
      const clone = link.cloneNode(true) as HTMLLinkElement;
      clone.setAttribute(ADOPTED_HOST_STYLE_ATTR, '');
      shadowRoot.insertBefore(clone, shadowRoot.firstChild);
    }
    this.adopted.set(shadowRoot, warm.hostSheets);
  }

  protected override initializeStyles(container: Element | ShadowRoot): void {
    if (!(container instanceof ShadowRoot)) return;
    const hostSheets = this.adopted.get(container);
    if (hostSheets === undefined) {
      appendStyle(container, 'kit', this.additionalStyles);
      appendStyle(container, 'host', TRANSPARENT_HOST);
      return;
    }
    // Adopted sheets rank after every `<style>`, so the resets FrontX has just
    // placed would lose to the host's preflight here, while on the cold path
    // they follow the host's copies. A copy is adopted where the cold path has
    // them; the `<style>` itself ranks below everything and changes nothing.
    const resets = container.querySelector(`style[id="${BASE_RESETS_STYLE_ID}"]`)?.textContent;
    if (!resets) return;
    const sheets = container.adoptedStyleSheets;
    container.adoptedStyleSheets = [...sheets.slice(0, hostSheets), sheetFromText(resets), ...sheets.slice(hostSheets)];
  }
}
