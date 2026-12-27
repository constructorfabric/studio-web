# studio-llm-proxy

An OpenAI-compatible endpoint under the Studio gateway, so the AI inside an IDE
session works without ever holding a provider key.

The design — why the key stays on the server, the OpenAI-compatible half for
Theia AI and the provider half for the agents, what is forwarded and what is
not, the REST surface — is
[`docs/design/studio-llm-proxy.md`](../../../docs/design/studio-llm-proxy.md).
This README is what you need to work in the directory.

## In the assembly

- Gear `studio-llm-proxy`, capabilities `[rest]`, deps `credstore`.
- Linked into **every build**, the release included — not behind the `llm`
  feature (ADR-0039).
- Studio's one way out to a model provider. Another gear that needs a provider
  takes `port::ModelProviders` from the ClientHub (today: the Anthropic and
  OpenAI connector drivers' key test, and the component registry's
  suggestions through `complete`, on the caller's key); do not add a provider HTTP client
  anywhere else.
- No Studio key and no server upstream. Every call goes out on the caller's
  key (`keys.rs`): their private profile key (`anthropic-key`, `openai-key`;
  a shared value under the same reference is ignored), else their personal AI
  connection, else the workspace's (workspace routes only), else the
  organization's — the last three from the connector gear's
  `ConnectorService::model_key_for` via `connectors::sdk`.
- Workspace routes (`/studio-llm/v1/workspaces/{workspace_id}/…`) check
  membership first (`studio_session::sdk::TenantMembership`, account-management
  resolved per use): a stranger gets 404 and no key is looked for.
- Config section `gears.studio-llm-proxy`: `providers` only — base URL,
  profile-key reference, `key_header`, `models_path` and `request_headers`
  for Studio's own calls, and `chat_model` / `chat_path` /
  `developer_message_settings` for the IDE's chat (defaults: Anthropic
  `claude-sonnet-5-5`, then OpenAI `gpt-4.1-mini`).
- Same shape as [`kits/project-specs/backend`](../../project-specs/backend) (studio-spec-quality): bytes in, bytes out,
  upstream status preserved, credential server-side.
- Every successful `POST` is metered on its way back (`usage_tap.rs`) and
  recorded with the platform's `usage-collector` through the metering port (`crate::metering`)
  (issue #781). `accept-encoding` is therefore not forwarded, and a streamed
  chat is asked for `stream_options.include_usage`. Whose money a call was
  comes with the key (`keys.rs`, `ProviderKey::payer`).

## A model gateway (`llm-gateway`)

An installation can put its own LLM endpoint in front of the providers
(Glasshouse OP-2) -- any gateway that speaks Anthropic's or OpenAI's API. It
is an AI connection of provider `llm-gateway`
(`gateway.rs`, driver `LlmGatewayDriver` in `connector_drivers.rs`, plugin gear
`llm-gateway-connector-plugin` in `plugins/llm_gateway`), not a third proxy
provider:

- **Hosts are the installation's.** `STUDIO_LLM_GATEWAY_HOSTS` (comma
  separated; Helm `backend.llmGateway.hosts`) or the plugin's `hosts`. A
  connection's address must be on one of them (`HostRule::OneOf`), HTTPS, and
  the guard's other rules apply. With no host the driver is not registered,
  so the portal does not offer it. A gateway on a private network also goes
  into studio-connector's `private_hosts`.
- **Flavour on the connection** (`flavour`: `anthropic` | `openai`). A gateway
  connection speaking Anthropic's API answers the proxy's `anthropic`, so the
  session's Claude Code (`ANTHROPIC_BASE_URL` = `…/providers/anthropic`, as
  today) goes to the gateway on that connection's key; one speaking OpenAI's
  answers `openai`, so Codex does. The session's environment does not change:
  where a call goes is the key's (`ProviderKey::route`). The base takes the
  flavour's form (`gateway::proxy_base`): no `/v1` for Anthropic, `/v1` for
  OpenAI.
- **Key header** (`auth_header`): the flavour's own (`x-api-key` for
  Anthropic's API, a bearer for OpenAI's) unless the connection says
  `bearer` or `x-api-key`.
- **Model allow-list** (`models`, comma separated). Empty is every model the
  gateway lists. A `POST` whose JSON `model` is not on it is refused with 403
  before anything leaves (the body is read first, up to 64 MiB); the IDE chat
  uses the provider's chat model when allowed, else the first allowed one.
  The key test lists `{gateway}/v1/models` and reports the allowed models it
  does and does not list.
- **Platform tier.** An organization connection of `llm-gateway` held by the
  platform's root answers for every organization that has no nearer key
  (`ConnectorService::model_key_for`, step 4): read as studio-connector, since
  a member does not reach the root's catalogue. The operator sets it once;
  an organization's own Anthropic, OpenAI or gateway connection, a
  workspace's, a person's and a profile key all come first. Its calls are
  metered as the organization's.

Claude Code asks for its own model names (its default and a small, fast one).
A gateway that names models otherwise, or an allow-list without them, needs
the session to set `ANTHROPIC_MODEL` / `ANTHROPIC_SMALL_FAST_MODEL`. A launch
does, from the allow-list of the gateway the launcher's calls resolve to
(`gateway::session_model_env`, called by studio-session): the first model is
the default, the first named `haiku`/`mini`/`nano`/`small`/`lite`/`flash` the
small one, and Claude Code's `opus`/`sonnet`/`haiku` aliases go to the first
model of that family. A gateway speaking OpenAI's API sets
`STUDIO_CODEX_MODEL` (Codex's `config.toml`) to the first. No allow-list, no
names.

If the gateway speaks only OpenAI's API, Claude Code needs a translator in
front of it: a LiteLLM proxy (the gateway gears-matcher talks to is one)
whose model list names the gateway's models
(`model: openai/<name>`, `api_base: <gateway>/v1`) serves Anthropic's
`/v1/messages` and translates. Connect *that* host with `flavour: anthropic`
for Claude Code, and the gateway itself with `flavour: openai` for Codex and
the chat. Not built here. What one installation needs from its gateway's
team: [`docs/glasshouse/token-factory.md`](../../../docs/glasshouse/token-factory.md).

## The installation's OpenAI-compatible gateways (`STUDIO_LLM_GATEWAYS`)

An installation that runs or rents an OpenAI-compatible endpoint with models
of its own (a LiteLLM, a vLLM, a hosted model service) configures it as data,
any number of them (`gateways.rs`, issue #1145). `STUDIO_LLM_GATEWAYS` is a
JSON list (Helm `backend.llmGateways`, rendered to that variable):

```json
[{ "id": "acme-llm", "displayName": "ACME LLM",
   "baseUrl": "https://llm.acme.example/v1", "model": "acme-chat-1",
   "keyEntry": "acme-llm-key", "insecureTls": false }]
```

| field | meaning |
|---|---|
| `id` | the provider id: `/studio-llm/v1/providers/<id>/…`, and the connector provider of its AI connections. Lower-case letters, digits, `-`; not `anthropic`, `openai`, `llm-gateway` |
| `displayName` | what the connection picker and a "no key" refusal call it; default: the id in words |
| `baseUrl` | the OpenAI-compatible root (`<baseUrl>/models`, `<baseUrl>/chat/completions`) |
| `model` | asked for when a connection names none; unset, only a connection naming one makes it answer |
| `keyEntry` | the private profile entry a member keeps their key under; default `<id>-key` |
| `insecureTls` | accept an invalid certificate at exactly `baseUrl`, for its model list and chat completions only (a staging certificate) |

Each gateway is a proxy provider after Anthropic and OpenAI, in the
configured order (`providers::with_gateways`), speaking OpenAI's chat
completions with the key as a bearer. The plugin gear
`openai-gateway-connector-plugin` (`plugins/openai_gateway`, driver
`OpenAiGatewayDriver`, one instance id for all of them) offers each as an AI
connection of provider `<id>`: an owner adds it under Connections › Add
connection › AI › `<displayName>` with the key, and optionally a `model`.
Without any gateway configured the plugin offers nothing. A connection's
address is pinned to the configured host, and its key goes where a member's
profile key `<keyEntry>` goes -- the configured address, with the certificate
exception when that is on; the key test lists models there the same way.
Connections are found in the usual order (personal, workspace, organization,
then the platform root's organization connection,
`keys::platform_providers`). The chat and Studio's own completions -- the
organization's background spec pipeline among them -- take a gateway after
Anthropic and OpenAI, on the model the connection names, else the configured
`model` (`providers::chat_model_for`); with neither, the gateway is not asked.
Anthropic's and OpenAI's keys keep their own chat models; an OpenAI connection
may name a `model` for Studio's own completions, not for the chat
(`providers::completion_model_for`). A pipeline that
finds no key says so in the organization's terms, naming the providers this
installation offers (`documents::pipeline::stopped_reason`).

An IDE session gets OpenCode (and Codex, when the member has no OpenAI key)
on the first configured gateway the member has a key for:
`STUDIO_OPENCODE_PROVIDER`/`_MODEL` and `STUDIO_CODEX_PROVIDER`/`_MODEL`
(`session_models.rs`), which the session's entrypoint and the IDE's
OpenCode relay point at `/providers/<id>`.

**Deprecated:** `STUDIO_TOKEN_FACTORY_BASE_URL`, `STUDIO_TOKEN_FACTORY_MODEL`
and `STUDIO_TOKEN_FACTORY_STAGING_TLS` are still read, as one gateway of id
`token-factory` (profile entry `token-factory-key`, `insecureTls` from the
last), after those `STUDIO_LLM_GATEWAYS` lists and only when it has no
`token-factory` of its own -- so connections of provider `token-factory` and
profile keys `token-factory-key` keep working. Move them to
`STUDIO_LLM_GATEWAYS`; they will be removed.
