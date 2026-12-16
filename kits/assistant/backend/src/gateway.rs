//! A model gateway: an installation's own LLM endpoint in front of the
//! providers (Glasshouse OP-2) -- any gateway that speaks Anthropic's or
//! OpenAI's API. An OpenAI-compatible gateway with models of its own is a
//! provider of its own instead ([`super::gateways`]).
//!
//! A gateway is an AI connection of provider [`PROVIDER`], not a third kind of
//! call. The connection says which API it speaks ([`OPTION_FLAVOUR`]), and the
//! proxy's `anthropic` or `openai` provider then goes out to it for a caller
//! whose key comes from that connection: Claude Code and Codex keep their
//! session's `ANTHROPIC_BASE_URL` / `OPENAI_BASE_URL`, and which upstream a
//! call reaches is the key's business ([`Route`]).
//!
//! What a member cannot choose:
//!
//! - **where it is.** The gateway's hosts are the installation's
//!   (`STUDIO_LLM_GATEWAY_HOSTS`, or the plugin's `hosts`), and the driver
//!   pins a connection's address to them as Anthropic's pins it to
//!   `anthropic.com`. With none configured the driver is not offered at all.
//! - **the platform's models.** A connection may carry a model allow-list
//!   ([`OPTION_MODELS`]); a call for a model outside it is refused here,
//!   before it leaves.
//!
//! A gateway the platform's root holds as an organization connection answers
//! for every organization that keeps none of its own
//! (`ConnectorService::model_key_for`, step 4).

use std::collections::BTreeMap;

use super::providers::KeyHeader;

/// The connector provider id of a gateway connection.
pub const PROVIDER: &str = "llm-gateway";
/// Which API the gateway speaks: `anthropic` | `openai`.
pub const OPTION_FLAVOUR: &str = "flavour";
/// The models a call may ask for, comma separated; empty is every model the
/// gateway lists.
pub const OPTION_MODELS: &str = "models";
/// How the gateway takes its key: `bearer` | `x-api-key`; empty is the
/// flavour's own (`x-api-key` for Anthropic's API, a bearer for OpenAI's).
pub const OPTION_AUTH_HEADER: &str = "auth_header";
/// The hosts a gateway connection may point at, comma separated: the
/// installation's, never a member's.
pub const HOSTS_ENV: &str = "STUDIO_LLM_GATEWAY_HOSTS";

/// The API a gateway speaks, which is the proxy provider it stands in for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavour {
    Anthropic,
    OpenAi,
}

impl Flavour {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "anthropic" => Some(Self::Anthropic),
            "openai" => Some(Self::OpenAi),
            _ => None,
        }
    }

    /// The proxy provider (and its configuration) a call in this flavour is.
    pub fn provider(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
        }
    }

    fn default_key_header(self) -> KeyHeader {
        match self {
            Self::Anthropic => KeyHeader::XApiKey,
            Self::OpenAi => KeyHeader::Bearer,
        }
    }

    /// Whether the proxy's base for this flavour carries `/v1`: Anthropic's
    /// paths do (`v1/messages`), Codex appends `/responses` to OpenAI's base.
    fn base_with_v1(self) -> bool {
        self == Self::OpenAi
    }
}

/// A connection's flavour, when it names one.
pub fn flavour_of(options: &BTreeMap<String, String>) -> Option<Flavour> {
    Flavour::parse(options.get(OPTION_FLAVOUR)?)
}

/// Whether a connection of `connection_provider` with `options` holds a key
/// for the proxy's `provider`: its own provider's connection, or a gateway
/// speaking that provider's API.
pub fn accepts(
    provider: &str,
    connection_provider: &str,
    options: &BTreeMap<String, String>,
) -> bool {
    connection_provider == provider
        || (connection_provider == PROVIDER
            && flavour_of(options).is_some_and(|f| f.provider() == provider))
}

/// Where a call on a gateway connection's key goes, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    /// The gateway in the proxy's form for the flavour (see [`proxy_base`]).
    pub base_url: String,
    pub key_header: KeyHeader,
    /// The allow-list; empty is every model.
    pub models: Vec<String>,
}

impl Route {
    /// Whether a call may ask for `model`.
    pub fn allows(&self, model: &str) -> bool {
        self.models.is_empty() || self.models.iter().any(|m| m == model)
    }
}

/// The route of a gateway connection at `base_url` with `options`, or `None`
/// when they name no flavour.
pub fn route(base_url: &str, options: &BTreeMap<String, String>) -> Option<Route> {
    let flavour = flavour_of(options)?;
    let key_header = match options.get(OPTION_AUTH_HEADER).map(|h| h.trim()) {
        Some("bearer") => KeyHeader::Bearer,
        Some("x-api-key") => KeyHeader::XApiKey,
        _ => flavour.default_key_header(),
    };
    Some(Route {
        base_url: proxy_base(base_url, flavour.base_with_v1()),
        key_header,
        models: models_of(options),
    })
}

/// A connection's address as the proxy's provider table writes it.
///
/// A connection stores the installation root (`https://api.openai.com`), and
/// some were saved with the API version on (`https://api.anthropic.com/v1`).
/// The proxy's Anthropic base has no `/v1` (its paths carry it), its OpenAI
/// base does (Codex appends `/responses` to it).
pub fn proxy_base(root: &str, with_v1: bool) -> String {
    let bare = root.trim_end_matches('/').trim_end_matches("/v1");
    if with_v1 {
        format!("{bare}/v1")
    } else {
        bare.to_owned()
    }
}

/// The allow-list a connection's options carry.
pub fn models_of(options: &BTreeMap<String, String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for model in options
        .get(OPTION_MODELS)
        .map(String::as_str)
        .unwrap_or_default()
        .split([',', '\n', ' '])
        .map(str::trim)
        .filter(|m| !m.is_empty())
    {
        if !out.iter().any(|seen| seen == model) {
            out.push(model.to_owned());
        }
    }
    out
}

/// A gateway connection's options as they are stored, or why they are
/// refused: a flavour is required, the key header is one of two, the
/// allow-list is kept normalised, and nothing else is taken.
pub fn check_options(
    options: &BTreeMap<String, String>,
) -> anyhow::Result<BTreeMap<String, String>> {
    if let Some(other) = options
        .keys()
        .find(|k| ![OPTION_FLAVOUR, OPTION_MODELS, OPTION_AUTH_HEADER].contains(&k.as_str()))
    {
        anyhow::bail!("a model gateway connection takes no option `{other}`");
    }
    let flavour = flavour_of(options).ok_or_else(|| {
        anyhow::anyhow!(
            "say which API the gateway speaks: `{OPTION_FLAVOUR}` is anthropic or openai"
        )
    })?;
    let mut out = BTreeMap::from([(OPTION_FLAVOUR.to_owned(), flavour.provider().to_owned())]);
    match options.get(OPTION_AUTH_HEADER).map(|h| h.trim()) {
        None | Some("") => {}
        Some(h @ ("bearer" | "x-api-key")) => {
            out.insert(OPTION_AUTH_HEADER.to_owned(), h.to_owned());
        }
        Some(other) => {
            anyhow::bail!("`{OPTION_AUTH_HEADER}` is bearer or x-api-key, not `{other}`")
        }
    }
    let models = models_of(options);
    if !models.is_empty() {
        out.insert(OPTION_MODELS.to_owned(), models.join(","));
    }
    Ok(out)
}

/// Words in a model's name that mark it the small, fast one of a list.
const SMALL_MARKS: &[&str] = &["haiku", "mini", "nano", "small", "lite", "flash"];

/// The model names an IDE session's agents ask for when their calls go out on
/// a gateway with an allow-list, as `NAME=value` environment entries.
///
/// Claude Code and Codex ask for their own default names, which a gateway
/// either names otherwise or the allow-list refuses. The rule, from the
/// allow-list alone:
///
/// - the **default** model is the list's first;
/// - the **small, fast** one is the first whose name says so (`haiku`,
///   `mini`, `nano`, `small`, `lite`, `flash`), else the default;
/// - Claude Code's aliases (`opus`, `sonnet`, `haiku`) go to the first model
///   of that family, else the default (the small one for `haiku`).
///
/// Anthropic's flavour sets Claude Code's variables (`ANTHROPIC_MODEL`,
/// `ANTHROPIC_SMALL_FAST_MODEL` and the `ANTHROPIC_DEFAULT_*_MODEL` aliases);
/// OpenAI's sets `STUDIO_CODEX_MODEL`, the model the session's entrypoint
/// writes into Codex's `config.toml`. An empty allow-list sets nothing: every
/// name the agents ask for is let through.
pub fn session_model_env(flavour: Flavour, models: &[String]) -> Vec<String> {
    let Some(default) = models.first() else {
        return Vec::new();
    };
    let named = |word: &str| {
        models
            .iter()
            .find(|m| m.to_ascii_lowercase().contains(word))
    };
    let small = SMALL_MARKS
        .iter()
        .copied()
        .find_map(&named)
        .unwrap_or(default);
    match flavour {
        Flavour::Anthropic => vec![
            format!("ANTHROPIC_MODEL={default}"),
            format!("ANTHROPIC_SMALL_FAST_MODEL={small}"),
            format!(
                "ANTHROPIC_DEFAULT_OPUS_MODEL={}",
                named("opus").unwrap_or(default)
            ),
            format!(
                "ANTHROPIC_DEFAULT_SONNET_MODEL={}",
                named("sonnet").unwrap_or(default)
            ),
            format!("ANTHROPIC_DEFAULT_HAIKU_MODEL={small}"),
        ],
        Flavour::OpenAi => vec![format!("STUDIO_CODEX_MODEL={default}")],
    }
}

/// The installation's gateway hosts: the environment's when it names any,
/// else the plugin's configuration. Lower case, without scheme, port or path,
/// each once.
pub fn hosts(configured: &[String], env: Option<&str>) -> Vec<String> {
    let from_env: Vec<&str> = env
        .unwrap_or_default()
        .split([',', ' ', '\n'])
        .filter(|h| !h.trim().is_empty())
        .collect();
    let raw: Vec<&str> = if from_env.is_empty() {
        configured.iter().map(String::as_str).collect()
    } else {
        from_env
    };
    let mut out: Vec<String> = Vec::new();
    for host in raw {
        let host = host.trim();
        let host = host.split_once("://").map_or(host, |(_, rest)| rest);
        let host = host.split(['/', ':']).next().unwrap_or_default();
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if !host.is_empty() && !out.contains(&host) {
            out.push(host);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    /// A gateway stands in for the provider whose API it speaks, and only
    /// that one.
    #[test]
    fn a_gateway_holds_a_key_for_its_flavours_provider() {
        let anthropic = opts(&[(OPTION_FLAVOUR, "anthropic")]);
        assert!(accepts("anthropic", PROVIDER, &anthropic));
        assert!(!accepts("openai", PROVIDER, &anthropic));
        assert!(accepts(
            "openai",
            PROVIDER,
            &opts(&[(OPTION_FLAVOUR, "OpenAI")])
        ));
        assert!(!accepts("anthropic", PROVIDER, &BTreeMap::new()));
        assert!(accepts("anthropic", "anthropic", &BTreeMap::new()));
        assert!(!accepts("anthropic", "openai", &anthropic));
    }

    /// The flavour decides the base's form and the default key header; the
    /// connection may say otherwise about the header.
    #[test]
    fn a_route_takes_the_flavours_form() {
        let r = route(
            "https://tf.example.com/anthropic/v1/",
            &opts(&[(OPTION_FLAVOUR, "anthropic")]),
        )
        .unwrap();
        assert_eq!(r.base_url, "https://tf.example.com/anthropic");
        assert_eq!(r.key_header, KeyHeader::XApiKey);
        assert!(r.allows("anything"));

        let r = route(
            "https://tf.example.com/openai",
            &opts(&[(OPTION_FLAVOUR, "openai"), (OPTION_MODELS, "gpt-a, gpt-b")]),
        )
        .unwrap();
        assert_eq!(r.base_url, "https://tf.example.com/openai/v1");
        assert_eq!(r.key_header, KeyHeader::Bearer);
        assert!(r.allows("gpt-b"));
        assert!(!r.allows("gpt-c"));

        let r = route(
            "https://tf.example.com",
            &opts(&[
                (OPTION_FLAVOUR, "anthropic"),
                (OPTION_AUTH_HEADER, "bearer"),
            ]),
        )
        .unwrap();
        assert_eq!(r.key_header, KeyHeader::Bearer);
        assert_eq!(route("https://tf.example.com", &BTreeMap::new()), None);
    }

    #[test]
    fn options_are_checked_and_normalised() {
        let stored = check_options(&opts(&[
            (OPTION_FLAVOUR, " Anthropic "),
            (OPTION_MODELS, "claude-a,\nclaude-b claude-a"),
            (OPTION_AUTH_HEADER, ""),
        ]))
        .unwrap();
        assert_eq!(
            stored,
            opts(&[
                (OPTION_FLAVOUR, "anthropic"),
                (OPTION_MODELS, "claude-a,claude-b")
            ])
        );
        for bad in [
            opts(&[]),
            opts(&[(OPTION_FLAVOUR, "gemini")]),
            opts(&[(OPTION_FLAVOUR, "openai"), (OPTION_AUTH_HEADER, "cookie")]),
            opts(&[(OPTION_FLAVOUR, "openai"), ("base", "x")]),
        ] {
            assert!(check_options(&bad).is_err(), "{bad:?}");
        }
    }

    /// The session's agents ask for the allow-list's names: the first is the
    /// default, the small one is the one whose name says so.
    #[test]
    fn a_sessions_model_names_come_from_the_allow_list() {
        let list = |s: &str| models_of(&opts(&[(OPTION_MODELS, s)]));
        assert_eq!(
            session_model_env(
                Flavour::Anthropic,
                &list("tf-claude-sonnet-4-5, tf-claude-opus-4-1, tf-claude-haiku-4-5")
            ),
            [
                "ANTHROPIC_MODEL=tf-claude-sonnet-4-5",
                "ANTHROPIC_SMALL_FAST_MODEL=tf-claude-haiku-4-5",
                "ANTHROPIC_DEFAULT_OPUS_MODEL=tf-claude-opus-4-1",
                "ANTHROPIC_DEFAULT_SONNET_MODEL=tf-claude-sonnet-4-5",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL=tf-claude-haiku-4-5",
            ]
        );
        // One model answers every name.
        assert_eq!(
            session_model_env(Flavour::Anthropic, &list("glm-4.6")),
            [
                "ANTHROPIC_MODEL=glm-4.6",
                "ANTHROPIC_SMALL_FAST_MODEL=glm-4.6",
                "ANTHROPIC_DEFAULT_OPUS_MODEL=glm-4.6",
                "ANTHROPIC_DEFAULT_SONNET_MODEL=glm-4.6",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL=glm-4.6",
            ]
        );
        assert_eq!(
            session_model_env(Flavour::OpenAi, &list("gpt-5.1-codex, gpt-5-mini")),
            ["STUDIO_CODEX_MODEL=gpt-5.1-codex"]
        );
        assert!(session_model_env(Flavour::Anthropic, &[]).is_empty());
        assert!(session_model_env(Flavour::OpenAi, &[]).is_empty());
    }

    /// The environment wins over the configuration; either is reduced to bare
    /// host names.
    #[test]
    fn the_hosts_are_the_installations() {
        let configured = vec!["tf.example.com".to_owned()];
        assert_eq!(hosts(&configured, None), ["tf.example.com"]);
        assert_eq!(hosts(&configured, Some("  ")), ["tf.example.com"]);
        assert_eq!(
            hosts(
                &configured,
                Some("https://TF.Constructor.Tech/v1, llm.corp.example:8443,tf.constructor.tech")
            ),
            ["tf.constructor.tech", "llm.corp.example"]
        );
        assert!(hosts(&[], None).is_empty());
    }
}
