/**
 * The vocabulary of a connection as this screen shows it.
 */

// @cpt-dod:cpt-studiofrontend-dod-connection-list-glyph:p1
import {
  Bot,
  Coffee,
  GitBranch,
  Github,
  Gitlab,
  MessageCircle,
  MessageSquare,
  Plug,
  Slack,
  Sparkles,
  Webhook,
  type LucideIcon,
} from 'lucide-react';

/**
 * The single place that knows which provider looks like what. Open on
 * purpose: the providers are whatever drivers the deployment has (`GET
 * /providers`), so a provider this map does not name draws the generic plug
 * rather than being refused.
 */
const ICONS: Readonly<Record<string, LucideIcon>> = {
  github: Github,
  gitlab: Gitlab,
  // lucide has no Bitbucket mark; a repository glyph is the honest stand-in.
  bitbucket: GitBranch,
  // Nor a Gitea one; its mark is a cup of tea.
  gitea: Coffee,
  anthropic: Sparkles,
  openai: Bot,
  // A model gateway (Token Factory) is an AI provider too.
  'llm-gateway': Sparkles,
  // The installation's Token Factory (`STUDIO_TOKEN_FACTORY_BASE_URL`).
  'token-factory': Sparkles,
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
