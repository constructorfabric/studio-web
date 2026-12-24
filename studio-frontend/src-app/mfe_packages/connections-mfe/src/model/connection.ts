/**
 * The vocabulary of a connection as this screen shows it.
 */

// @cpt-dod:cpt-studiofrontend-dod-connection-list-glyph:p1
import {
  GitBranch,
  Github,
  Gitlab,
  MessageCircle,
  MessageSquare,
  Plug,
  Slack,
  Webhook,
  type LucideIcon,
} from 'lucide-react';

/**
 * The marks of the core's own providers. Open on purpose: the providers are
 * whatever drivers the deployment has (`GET /providers`). A kit's provider
 * brings its own mark (`ProviderDto.icon`, ADR-0079), so this map names no
 * kit's provider; one that brings none, and is not here, draws the generic
 * plug rather than being refused.
 */
const ICONS: Readonly<Record<string, LucideIcon>> = {
  github: Github,
  gitlab: Gitlab,
  // lucide has no Bitbucket mark; a repository glyph is the honest stand-in.
  bitbucket: GitBranch,
  slack: Slack,
  // No Zulip or Discord mark either, so a chat glyph each, distinct enough to
  // tell apart in a list.
  zulip: MessageSquare,
  discord: MessageCircle,
  // Every webhook variant draws as a webhook rather than as its platform: the
  // row already names the provider, and what a reader needs at a glance is
  // which of the two credentials this connection holds — one channel fixed in
  // a URL, or a bot that reaches many.
  slack_webhook: Webhook,
  zulip_webhook: Webhook,
  discord_webhook: Webhook,
};

export function iconFor(code: string): LucideIcon {
  return ICONS[code] ?? Plug;
}

/** Every connection this screen creates is inherited by the whole organization. */
export const CONNECTION_SCOPE = 'organization';

export type ConnectionHealth = 'healthy' | 'unusable';

export function healthTone(health: ConnectionHealth): 'success' | 'warning' {
  return health === 'healthy' ? 'success' : 'warning';
}
