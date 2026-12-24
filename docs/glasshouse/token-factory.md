# Token Factory as Glasshouse's LLM provider

Glasshouse's assistant (Claude Code and Codex in the session, the IDE chat,
Studio's own completions) reaches models through `studio-llm-proxy`
(ADR-0039). For Glasshouse the provider is Constructor's Token Factory, an LLM
gateway (OP-2 in [`../glasshouse-plan.md`](../glasshouse-plan.md), WP1).

> **2026-12-23:** only OpenCode runs inside Glasshouse, and outside agents get
> answers without the vendor's code ([opencode-only.md](opencode-only.md),
> ADR-0094 D11). Where this page has Claude Code or Codex in a session, read
> it as history: the Glasshouse image no longer carries them.

Studio already has a provider that does not depend on Token Factory's details:
a **model gateway** connection (`llm-gateway`). How it works is in
[`kits/assistant/backend/README.md`](../../kits/assistant/backend/README.md#a-model-gateway-llm-gateway).
In short:

- the installation names the gateway's hosts (`STUDIO_LLM_GATEWAY_HOSTS`, Helm
  `backend.llmGateway.hosts`); a connection cannot point anywhere else;
- the connection says which API the gateway speaks (`anthropic` or `openai`),
  how it takes its key, and which models may be asked for;
- the operator makes it once as an organization connection of the platform's
  root, and every organization uses it unless it connects its own.

The second, simpler path is the installation's **OpenAI-compatible gateway**:
Token Factory is one entry of Helm `backend.llmGateways` (rendered to
`STUDIO_LLM_GATEWAYS`), and Studio's code names no vendor. Glasshouse's TEST
values ([`deploy/helm/editions/glasshouse-test.yaml`](../../deploy/helm/editions/glasshouse-test.yaml)):

```yaml
backend:
  llmGateways:
    - id: token-factory          # provider id; connections and the profile key token-factory-key keep it
      displayName: Token Factory
      baseUrl: ""                # set at deploy time, see below
      model: deepseek-v4.1-flash-1017
      insecureTls: true          # staging certificate; only that address, only /models and /chat/completions
```

That makes a **Token Factory** connection (`token-factory`), pinned to the
configured host, holding only the key and optionally a model. An organization
owner adds it once (Connections › Add connection › AI › Token Factory), and the
organization's background pipeline (domain model, mapping) then runs on Token
Factory's OpenAI-compatible chat with that model. See
[`kits/assistant/backend/README.md`](../../kits/assistant/backend/README.md#the-installations-openai-compatible-gateways-studio_llm_gateways).
The old `backend.tokenFactory` values (`STUDIO_TOKEN_FACTORY_*`) still work as
that one entry, and are deprecated.

The gateway's address is not kept in the repository. The TEST deploy takes it
from the Test Environment's variable `STUDIO_TOKEN_FACTORY_URL` (the
OpenAI-compatible root, ending in `/v1`) and sets it as
`backend.llmGatewayBaseUrls.token-factory`, which the chart puts in place of
that entry's `baseUrl`
([`deploy/helm/deploy-time-values.sh`](../../deploy/helm/deploy-time-values.sh),
[`../deploy/editions.md`](../deploy/editions.md#registry-and-secrets)). Without
the variable the deploy stops before it renders anything; a hand render without
it leaves the gateway out.

## Model names in the session

Claude Code and Codex in an IDE session ask for their own default model names
(`claude-sonnet-…`, `gpt-…-codex`), which Token Factory may name otherwise or
the connection's allow-list refuses. So when a session is launched, Studio
resolves whose key its model calls go out on, in the proxy's own order, as the
person launching it, on the session's workspace. When that key is a gateway
connection's with an allow-list (`models`), the session's environment gets the
gateway's names; only names, never a key:

| Flavour | Variable | Value |
|---|---|---|
| `anthropic` | `ANTHROPIC_MODEL` | the allow-list's first model |
| | `ANTHROPIC_SMALL_FAST_MODEL`, `ANTHROPIC_DEFAULT_HAIKU_MODEL` | the first whose name has `haiku`, `mini`, `nano`, `small`, `lite` or `flash`; else the first |
| | `ANTHROPIC_DEFAULT_SONNET_MODEL`, `ANTHROPIC_DEFAULT_OPUS_MODEL` | the first with `sonnet` / `opus` in its name; else the first |
| `openai` | `STUDIO_CODEX_MODEL` | the first; the entrypoint writes it into Codex's `config.toml` unless the person set a model there |

So the operator orders the allow-list default first: `models =
tf-claude-sonnet-4-5, tf-claude-haiku-4-5` gives Claude Code
`tf-claude-sonnet-4-5` and `tf-claude-haiku-4-5` for its quick calls. An empty
allow-list sets nothing (every name passes). A provider reached directly (a
person's own key, an Anthropic connection) sets nothing either.

The names are decided once per launch, for the launcher: the session is
shared, but a gateway is set for an organization or the whole installation, so
it is the same for everyone in it. Changing the allow-list takes effect at the
next session launch. Code: `llm_proxy/gateway.rs` `session_model_env`,
`studio_session/service.rs` `agent_model_env`.

## What we need from the Token Factory team

| # | Question | Why we need it | Where it goes |
|---|---|---|---|
| 1 | **Base URL** per environment (and whether it is reachable from our cluster without the VPN) | the host goes into `STUDIO_LLM_GATEWAY_HOSTS`; the URL is the connection's address | Helm values, the connection |
| 2 | **API flavour**: is there an Anthropic Messages endpoint (`POST /v1/messages`, streaming SSE, `anthropic-version`, tool use, `count_tokens`)? An OpenAI one (`/v1/chat/completions`, `/v1/responses` for Codex)? Both, under which paths? | Claude Code speaks only Anthropic's API; Codex needs `/v1/responses`; the IDE chat needs `/v1/chat/completions` | the connection's `flavour`; two connections if both |
| 3 | **Auth header**: `Authorization: Bearer`, `x-api-key`, or another? One key per installation, per organization, or per person? | the connection's `auth_header`; who holds the connection | the connection |
| 4 | **Model names** and `GET /v1/models` (is it there, does it list per key?) | the key test lists models; the allow-list and the session's `ANTHROPIC_MODEL` / `ANTHROPIC_SMALL_FAST_MODEL` must use the gateway's names | the connection's `models`; the session's environment |
| 5 | **Rate limits and quotas**: per key, per model, tokens or requests; which headers report them (`x-ratelimit-*`, `anthropic-ratelimit-*`, `retry-after`)? | the proxy passes those headers back to the agents; budgets per organization (WP9) | — |
| 6 | **Usage in the answer**: does a response (and the last SSE event) carry token counts in Anthropic's or OpenAI's shape? | every call is metered from the answer (issue #781); without it a company's AI usage reads zero | — |
| 7 | **Data handling**: retention and logging of prompts, the region the models run in | Glasshouse's promise to the vendor and its partner companies | the installation's terms |

## If Token Factory speaks only OpenAI's API

Claude Code then needs a translator: a LiteLLM proxy in front of Token Factory
serves Anthropic's `/v1/messages` and calls the gateway's OpenAI API
(gears-matcher already talks to Constructor's LiteLLM gateway as an
OpenAI-compatible endpoint). The LiteLLM host is connected with
`flavour: anthropic`, Token Factory itself with `flavour: openai`. Documented,
not built: we build it only once the answer to question 2 says we must.
