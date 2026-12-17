//! What a service's `service.gdl` may declare (ADR-0064), as studio-environments
//! checks and places a product's infra services by it: the Components kit's
//! rules (`components_catalog::service_gdl`), as this kit's crate needs them
//! (a kit names the ports and external crates only). The same rules, in the
//! same words, so a passport the catalogue takes is one this gear places.

/// One name a `provides` template refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateRef {
    /// `{host}`: the Service's name in the namespace.
    Host,
    /// `{namespace}`: the namespace it runs in.
    Namespace,
    /// `{public_url}`: where people reach it, as the project says; a deploy
    /// of a service without one is refused (`INFRA_PUBLIC_URL_MISSING`),
    /// never filled with the cluster's own address.
    PublicUrl,
    /// `{port.<name>}`.
    Port(String),
    /// `{config.<KEY>}`.
    Config(String),
    /// `{secret.<KEY>}`.
    Secret(String),
}

impl std::fmt::Display for TemplateRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Host => write!(f, "{{host}}"),
            Self::Namespace => write!(f, "{{namespace}}"),
            Self::PublicUrl => write!(f, "{{public_url}}"),
            Self::Port(p) => write!(f, "{{port.{p}}}"),
            Self::Config(k) => write!(f, "{{config.{k}}}"),
            Self::Secret(k) => write!(f, "{{secret.{k}}}"),
        }
    }
}

/// The names `template` refers to, in order; `Err` names the first one this
/// does not know, or a brace left open.
pub fn template_refs(template: &str) -> Result<Vec<TemplateRef>, String> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        if rest[..open].contains('}') {
            return Err(format!("closes a `}}` it never opened in \"{template}\""));
        }
        let after = &rest[open + 1..];
        let close = after
            .find('}')
            .ok_or_else(|| format!("leaves `{{` open in \"{template}\""))?;
        let name = &after[..close];
        out.push(match name.split_once('.') {
            None if name == "host" => TemplateRef::Host,
            None if name == "namespace" => TemplateRef::Namespace,
            None if name == "public_url" => TemplateRef::PublicUrl,
            Some(("port", p)) if kebab(p).is_ok() => TemplateRef::Port(p.to_owned()),
            Some(("config", k)) if env_name(k).is_ok() => TemplateRef::Config(k.to_owned()),
            Some(("secret", k)) if env_name(k).is_ok() => TemplateRef::Secret(k.to_owned()),
            _ => {
                return Err(format!(
                    "refers to `{{{name}}}`; a template knows {{host}}, {{namespace}}, \
                     {{public_url}}, {{port.<name>}}, {{config.<KEY>}} and {{secret.<KEY>}}"
                ));
            }
        });
        rest = &after[close + 1..];
    }
    if rest.contains('}') {
        return Err(format!("closes a `}}` it never opened in \"{template}\""));
    }
    Ok(out)
}

/// The variable a gear's configuration reads a capability as:
/// `oidc.issuer` -> `OIDC_ISSUER`.
pub fn variable(key: &str) -> String {
    key.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// A capability key: `oidc.issuer`, `database.url`, `postgres`.
pub fn capability(s: &str) -> Result<(), String> {
    let ok = s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        && !s.ends_with('.');
    if ok {
        Ok(())
    } else {
        Err("is not a capability key (lowercase, dotted: oidc.issuer)".into())
    }
}

/// A volume size: `10Gi`, `512Mi`.
pub fn volume_size(s: &str) -> Result<(), String> {
    let digits = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = &s[digits.len()..];
    if !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && ["Mi", "Gi", "Ti"].contains(&unit)
    {
        Ok(())
    } else {
        Err("is not a volume size (10Gi, 512Mi)".into())
    }
}

/// An environment variable name: `STUDIO_API_URL`.
pub fn env_name(s: &str) -> Result<(), String> {
    let valid = s.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if valid {
        Ok(())
    } else {
        Err("is not a variable name (uppercase letters, digits and `_`)".into())
    }
}

/// An id: lowercase letters, digits and single hyphens, starting with a
/// letter (the GDL literal rule a port name follows).
fn kebab(s: &str) -> Result<(), String> {
    let ok = s.starts_with(|c: char| c.is_ascii_lowercase())
        && !s.ends_with('-')
        && !s.contains("--")
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(
            "is not an id (lowercase letters, digits and single hyphens, starting with a letter)"
                .into(),
        )
    }
}
