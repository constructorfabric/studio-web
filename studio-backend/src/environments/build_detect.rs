//! An own build proposed from what the project's repository holds (ADR-0054
//! §7): its Dockerfiles, read and parsed, and its Helm chart if it has one.
//! Pure: the service lists and reads the server's checkout and hands the
//! texts here. Nothing is saved; the portal shows the proposal and asks only
//! what the Dockerfile cannot answer (a build arg it refuses to build
//! without).

use std::collections::{BTreeMap, BTreeSet};

use super::default_chart::WebApp;
use super::model::{OwnBuild, OwnImage, ValuesPaths};

/// At most this many Dockerfiles are read for one proposal.
pub const MAX_DOCKERFILES: usize = 8;

/// Where a Dockerfile usually is, read when the checkout's files cannot be
/// listed: the root first.
pub const PROBED_DOCKERFILES: &[&str] = &[
    "Dockerfile",
    "deploy/Dockerfile",
    "docker/Dockerfile",
    "app/Dockerfile",
    "web/Dockerfile",
    "site/Dockerfile",
    "server/Dockerfile",
    "backend/Dockerfile",
    "frontend/Dockerfile",
];

/// Where a Helm chart usually is, read when the checkout's files cannot be
/// listed.
pub const PROBED_CHARTS: &[&str] = &["chart", "charts", "helm", "deploy/chart", "deploy/helm"];

/// Build args BuildKit sets itself: never asked.
const PREDEFINED_ARGS: &[&str] = &[
    "TARGETPLATFORM",
    "TARGETOS",
    "TARGETARCH",
    "TARGETVARIANT",
    "BUILDPLATFORM",
    "BUILDOS",
    "BUILDARCH",
    "BUILDVARIANT",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "FTP_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "ftp_proxy",
    "no_proxy",
    "all_proxy",
    "BUILDKIT_INLINE_CACHE",
    "BUILDKIT_SYNTAX",
    "SOURCE_DATE_EPOCH",
];

/// A build arg the Dockerfile declares without a default and uses: the
/// build needs its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredArg {
    pub name: String,
    /// What the Dockerfile says of it: the text it fails with when the arg
    /// is missing, else a comment naming it, else the comment above `ARG`.
    pub comment: Option<String>,
    /// The Dockerfile refuses to build without it (`exit 1` or `${X:?}`).
    pub enforced: bool,
}

/// What one Dockerfile says about the image it builds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedDockerfile {
    /// The named stages, in order: what `--target` can take.
    pub stages: Vec<String>,
    /// The last stage's `EXPOSE`d port (or `ENV PORT`).
    pub port: Option<u32>,
    /// The last stage's `USER`, as written.
    pub user: Option<String>,
    /// [`Self::user`] as a numeric uid: written so, or declared with
    /// `adduser -u` / `useradd -u` in the same file. Never 0.
    pub run_as_user: Option<u32>,
    /// The path the last stage's `HEALTHCHECK` asks for.
    pub health_path: Option<String>,
    /// The last stage's `VOLUME`s.
    pub volumes: Vec<String>,
    pub required_args: Vec<RequiredArg>,
    /// The last stage's base image (`caddy:2-alpine`).
    pub base_image: Option<String>,
    /// Source paths of its `COPY`/`ADD`s from the context (not `--from`).
    pub copied: Vec<String>,
}

/// One instruction, its continuation lines joined, with the comment block
/// right above it.
#[derive(Debug, Clone)]
struct Instruction {
    keyword: String,
    args: String,
    comments: Vec<String>,
}

fn instructions(text: &str) -> (Vec<Instruction>, Vec<String>) {
    let mut out = Vec::new();
    let mut all_comments = Vec::new();
    let mut comments: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if let Some(c) = trimmed.strip_prefix('#') {
            // A comment inside a continuation is dropped, as Docker does.
            if current.is_none() {
                let c = c.trim().to_owned();
                all_comments.push(c.clone());
                comments.push(c);
            }
            continue;
        }
        if trimmed.is_empty() {
            if current.is_none() {
                comments.clear();
            }
            continue;
        }
        let (body, continues) = match trimmed.strip_suffix('\\') {
            Some(b) => (b.trim_end(), true),
            None => (trimmed, false),
        };
        let joined = match current.take() {
            Some(mut c) => {
                c.push(' ');
                c.push_str(body);
                c
            }
            None => body.to_owned(),
        };
        if continues {
            current = Some(joined);
            continue;
        }
        push_instruction(&mut out, &joined, std::mem::take(&mut comments));
    }
    if let Some(c) = current {
        push_instruction(&mut out, &c, std::mem::take(&mut comments));
    }
    (out, all_comments)
}

fn push_instruction(out: &mut Vec<Instruction>, line: &str, comments: Vec<String>) {
    let line = line.trim();
    let (keyword, args) = match line.split_once(char::is_whitespace) {
        Some((k, a)) => (k, a.trim()),
        None => (line, ""),
    };
    out.push(Instruction {
        keyword: keyword.to_ascii_uppercase(),
        args: args.to_owned(),
        comments,
    });
}

/// Read a Dockerfile.
pub fn parse_dockerfile(text: &str) -> ParsedDockerfile {
    let (all, all_comments) = instructions(text);
    let mut parsed = ParsedDockerfile::default();
    // The stages: each starts at a FROM. Instructions before the first FROM
    // (global ARGs) are stage "-1".
    let mut stage_starts = Vec::new();
    for (n, i) in all.iter().enumerate() {
        if i.keyword == "FROM" {
            stage_starts.push(n);
            let words: Vec<&str> = i
                .args
                .split_whitespace()
                .filter(|w| !w.starts_with("--"))
                .collect();
            if let [_, as_kw, name, ..] = words.as_slice()
                && as_kw.eq_ignore_ascii_case("as")
            {
                parsed.stages.push((*name).to_owned());
            }
        }
    }
    let last_from = stage_starts.last().copied();
    let last: &[Instruction] = match last_from {
        Some(n) => &all[n..],
        None => &all[..],
    };
    if let Some(from) = last.first().filter(|i| i.keyword == "FROM") {
        parsed.base_image = from
            .args
            .split_whitespace()
            .find(|w| !w.starts_with("--"))
            .map(str::to_owned);
    }

    // Variables the last stage knows, for `EXPOSE $PORT`.
    let mut vars: BTreeMap<String, String> = BTreeMap::new();
    for i in all.iter().take(stage_starts.first().copied().unwrap_or(0)) {
        if i.keyword == "ARG" {
            for (k, v) in assignments(&i.args) {
                if let Some(v) = v {
                    vars.insert(k, v);
                }
            }
        }
    }
    let mut users: BTreeMap<String, u32> = BTreeMap::new();
    for i in &all {
        if i.keyword == "RUN" {
            for (name, uid) in declared_users(&i.args) {
                users.insert(name, uid);
            }
        }
    }
    for i in last {
        match i.keyword.as_str() {
            "ARG" | "ENV" => {
                for (k, v) in assignments(&i.args) {
                    if let Some(v) = v {
                        vars.insert(k, v);
                    }
                }
            }
            "EXPOSE" => {
                if parsed.port.is_none() {
                    parsed.port = i
                        .args
                        .split_whitespace()
                        .find_map(|p| port_of(&expand(p, &vars)));
                }
            }
            "USER" => parsed.user = Some(i.args.trim().to_owned()),
            "HEALTHCHECK" => parsed.health_path = health_path(&i.args),
            "VOLUME" => {
                for v in list_or_words(&i.args) {
                    if v.starts_with('/') && !parsed.volumes.contains(&v) {
                        parsed.volumes.push(v);
                    }
                }
            }
            "COPY" | "ADD" => {
                let words: Vec<&str> = i.args.split_whitespace().collect();
                if words.iter().any(|w| w.starts_with("--from")) {
                    continue;
                }
                let paths: Vec<&str> = words.into_iter().filter(|w| !w.starts_with("--")).collect();
                if paths.len() >= 2 {
                    for p in &paths[..paths.len() - 1] {
                        parsed.copied.push((*p).to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    // COPYs of earlier stages count too: they read the same context.
    for i in all.iter().take(last_from.unwrap_or(0)) {
        if matches!(i.keyword.as_str(), "COPY" | "ADD") {
            let words: Vec<&str> = i.args.split_whitespace().collect();
            if words.iter().any(|w| w.starts_with("--from")) {
                continue;
            }
            let paths: Vec<&str> = words.into_iter().filter(|w| !w.starts_with("--")).collect();
            if paths.len() >= 2 {
                for p in &paths[..paths.len() - 1] {
                    parsed.copied.push((*p).to_owned());
                }
            }
        }
    }
    if parsed.port.is_none() {
        parsed.port = vars.get("PORT").and_then(|p| port_of(p));
    }
    parsed.run_as_user = parsed.user.as_deref().and_then(|u| {
        let name = u.split(':').next().unwrap_or(u).trim();
        let uid = match name.parse::<u32>() {
            Ok(n) => Some(n),
            Err(_) => users.get(name).copied(),
        };
        uid.filter(|n| *n != 0)
    });
    parsed.required_args = required_args(&all, &all_comments);
    parsed
}

/// `A=1 B` / `A 1` (the old `ENV` form): each name and its value, if any.
fn assignments(args: &str) -> Vec<(String, Option<String>)> {
    let args = args.trim();
    let first = args.split_whitespace().next().unwrap_or("");
    if !first.contains('=') {
        // `ENV KEY value` or `ARG NAME`.
        let mut it = args.splitn(2, char::is_whitespace);
        let k = it.next().unwrap_or("").to_owned();
        let v = it.next().map(|v| unquote(v.trim()).to_owned());
        return if k.is_empty() { vec![] } else { vec![(k, v)] };
    }
    args.split_whitespace()
        .filter_map(|w| {
            let (k, v) = match w.split_once('=') {
                Some((k, v)) => (k, Some(unquote(v).to_owned())),
                None => (w, None),
            };
            (!k.is_empty()).then(|| (k.to_owned(), v))
        })
        .collect()
}

fn unquote(s: &str) -> &str {
    s.trim_matches('"').trim_matches('\'')
}

/// `$PORT` / `${PORT}` / `${PORT:-8080}` from `vars`.
fn expand(word: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = word.trim();
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let (inner, tail) = if let Some(b) = after.strip_prefix('{') {
            match b.find('}') {
                Some(end) => (&b[..end], &b[end + 1..]),
                None => (b, ""),
            }
        } else {
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            (&after[..end], &after[end..])
        };
        let (name, fallback) = match inner.split_once(":-") {
            Some((n, f)) => (n, Some(f)),
            None => (inner, None),
        };
        if let Some(v) = vars
            .get(name)
            .cloned()
            .or_else(|| fallback.map(str::to_owned))
        {
            out.push_str(&v);
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

fn port_of(s: &str) -> Option<u32> {
    let p = s.split('/').next()?.trim();
    p.parse::<u32>().ok().filter(|p| (1..=65535).contains(p))
}

/// `["/a", "/b"]` or `/a /b`.
fn list_or_words(args: &str) -> Vec<String> {
    let a = args.trim();
    if a.starts_with('[') {
        a.trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .map(|s| unquote(s.trim()).to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        a.split_whitespace()
            .map(|s| unquote(s).to_owned())
            .collect()
    }
}

/// The users a `RUN` declares with a uid: `adduser -u 10001 … site`,
/// `useradd --uid 1001 … app`. The user is the command's last word.
fn declared_users(run: &str) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    for cmd in run.split([';', '|', '&']) {
        let words: Vec<&str> = cmd.split_whitespace().collect();
        let Some(at) = words
            .iter()
            .position(|w| matches!(*w, "adduser" | "useradd"))
        else {
            continue;
        };
        let words = &words[at + 1..];
        let mut uid = None;
        for (n, w) in words.iter().enumerate() {
            if let Some(v) = w.strip_prefix("--uid=") {
                uid = v.parse::<u32>().ok();
            } else if matches!(*w, "-u" | "--uid") {
                uid = words.get(n + 1).and_then(|v| v.parse::<u32>().ok());
            }
        }
        let name = words
            .last()
            .map(|w| unquote(w))
            .filter(|w| !w.starts_with('-'));
        if let (Some(name), Some(uid)) = (name, uid) {
            out.push((name.to_owned(), uid));
        }
    }
    out
}

/// The path of the address a `HEALTHCHECK` asks for: `http://127.0.0.1:${PORT}/healthz` →
/// `/healthz`; also `localhost:8080/ready` without a scheme. `None` for
/// `HEALTHCHECK NONE` or a check that asks no address.
fn health_path(args: &str) -> Option<String> {
    if args.trim().eq_ignore_ascii_case("none") {
        return None;
    }
    let after_host = if let Some(at) = args.find("://") {
        &args[at + 3..]
    } else {
        let at = ["localhost:", "127.0.0.1:", "0.0.0.0:", "localhost/"]
            .iter()
            .filter_map(|h| args.find(h))
            .min()?;
        &args[at..]
    };
    let host_end =
        after_host.find(|c: char| c == '/' || c.is_whitespace() || c == '"' || c == '\'')?;
    let rest = &after_host[host_end..];
    if !rest.starts_with('/') {
        return Some("/".to_owned());
    }
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '?' | '#' | ')' | ';'))
        .unwrap_or(rest.len());
    let p = &rest[..end];
    Some(if p.is_empty() {
        "/".to_owned()
    } else {
        p.to_owned()
    })
}

/// The ARGs declared without a default and used after, in any stage.
fn required_args(all: &[Instruction], all_comments: &[String]) -> Vec<RequiredArg> {
    let mut out: Vec<RequiredArg> = Vec::new();
    let mut seen = BTreeSet::new();
    for (n, i) in all.iter().enumerate() {
        if i.keyword != "ARG" {
            continue;
        }
        for (name, default) in assignments(&i.args) {
            if default.is_some()
                || PREDEFINED_ARGS.contains(&name.as_str())
                || !seen.insert(name.clone())
            {
                continue;
            }
            // Used until the stage ends (or, for a global ARG, in any FROM).
            let global = !all[..n].iter().any(|x| x.keyword == "FROM");
            let rest = &all[n + 1..];
            let scope: Vec<&Instruction> = if global {
                rest.iter().filter(|x| x.keyword == "FROM").collect()
            } else {
                rest.iter().take_while(|x| x.keyword != "FROM").collect()
            };
            let uses: Vec<&&Instruction> =
                scope.iter().filter(|x| mentions(&x.args, &name)).collect();
            if uses.is_empty() {
                continue;
            }
            let (enforced, error) = uses
                .iter()
                .find_map(|x| refusal_text(&x.args, &name).map(|t| (true, t)))
                .map(|(e, t)| (e, Some(t)))
                .unwrap_or((false, None));
            let comment = error
                .or_else(|| comment_naming(all_comments, &name))
                .or_else(|| (!i.comments.is_empty()).then(|| i.comments.join(" ")));
            out.push(RequiredArg {
                name,
                comment,
                enforced,
            });
        }
    }
    out
}

fn mentions(text: &str, name: &str) -> bool {
    let mut from = 0;
    while let Some(at) = text[from..].find('$') {
        let rest = &text[from + at + 1..];
        let rest = rest.strip_prefix('{').unwrap_or(rest);
        if let Some(after) = rest.strip_prefix(name)
            && !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        {
            return true;
        }
        from += at + 1;
    }
    false
}

/// What the Dockerfile says when `name` is missing: `${NAME:?text}`, or the
/// text an `echo` prints on the branch that `exit`s non-zero.
fn refusal_text(run: &str, name: &str) -> Option<String> {
    for open in [format!("${{{name}:?"), format!("${{{name}?")] {
        if let Some(at) = run.find(&open) {
            let rest = &run[at + open.len()..];
            let text = rest.split('}').next().unwrap_or("").trim();
            return Some(if text.is_empty() {
                format!("{name} is required")
            } else {
                text.to_owned()
            });
        }
    }
    let checks = run.contains(&format!("-z \"${name}\""))
        || run.contains(&format!("-z \"${{{name}}}\""))
        || run.contains(&format!("-z ${name}"))
        || run.contains(&format!("-z ${{{name}}}"));
    if !checks || !run.contains("exit") {
        return None;
    }
    let at = run.find("echo")?;
    let rest = run[at + 4..].trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let body = &rest[1..];
    let end = body.find(quote)?;
    Some(body[..end].trim().to_owned()).filter(|t| !t.is_empty())
}

/// The first sentence of the file's comments that names `name`.
fn comment_naming(comments: &[String], name: &str) -> Option<String> {
    for c in comments {
        if !c.contains(name) {
            continue;
        }
        for sentence in c.split(". ") {
            if sentence.contains(name) {
                let s = sentence.trim().trim_end_matches(':');
                return Some(if s.ends_with('.') {
                    s.to_owned()
                } else {
                    format!("{s}.")
                });
            }
        }
    }
    None
}

/// The Dockerfiles worth proposing from a repository's files, in the order
/// tried: `Dockerfile` at the root, then one folder down, then anywhere
/// under `deploy/`.
pub fn dockerfile_candidates(paths: &[String]) -> Vec<String> {
    let mut root = Vec::new();
    let mut one_down = Vec::new();
    let mut deploy = Vec::new();
    for p in paths {
        let p = p.trim_start_matches("./");
        let parts: Vec<&str> = p.split('/').collect();
        if parts.last() != Some(&"Dockerfile") {
            continue;
        }
        match parts.len() {
            1 => root.push(p.to_owned()),
            2 => one_down.push(p.to_owned()),
            _ if parts[0] == "deploy" => deploy.push(p.to_owned()),
            _ => {}
        }
    }
    one_down.sort();
    deploy.sort();
    let mut out: Vec<String> = Vec::new();
    for p in root.into_iter().chain(one_down).chain(deploy) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out.truncate(MAX_DOCKERFILES);
    out
}

/// The folders holding a `Chart.yaml`, shallowest first.
pub fn chart_candidates(paths: &[String]) -> Vec<String> {
    let mut out: Vec<String> = paths
        .iter()
        .filter_map(|p| p.trim_start_matches("./").strip_suffix("/Chart.yaml"))
        .filter(|d| {
            !d.split('/')
                .any(|s| s == "templates" || s == "node_modules")
        })
        .map(str::to_owned)
        .collect();
    out.sort_by(|a, b| {
        a.matches('/')
            .count()
            .cmp(&b.matches('/').count())
            .then(a.cmp(b))
    });
    out.dedup();
    out
}

/// One Dockerfile as the proposal reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedDockerfile {
    pub path: String,
    pub parsed: ParsedDockerfile,
}

/// What [`propose`] answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    /// The own build proposed; `None` when no Dockerfile was found.
    pub build: Option<OwnBuild>,
    /// The first Dockerfile's args the build needs values for.
    pub required_args: Vec<RequiredArg>,
    pub dockerfiles: Vec<DetectedDockerfile>,
    pub notes: Vec<String>,
}

/// An image name from the repository's: `cfabric/frontx-showcase` → `frontx-showcase`.
pub fn image_name(repo: &str) -> String {
    let last = repo
        .trim()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    let mut out = String::new();
    for c in last.to_ascii_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out
        .trim_matches(|c| matches!(c, '-' | '_' | '.'))
        .to_owned();
    if out.is_empty() {
        "app".to_owned()
    } else {
        out
    }
}

/// A base image that serves files: the app is a site.
fn serves_static(base: Option<&str>) -> bool {
    let b = base.unwrap_or("").to_ascii_lowercase();
    let name = b.rsplit('/').next().unwrap_or(&b);
    ["caddy", "nginx", "httpd", "nginx-unprivileged"]
        .iter()
        .any(|s| name.starts_with(&format!("{s}:")) || name == *s)
}

/// The build context for a Dockerfile: its folder, unless it sits under
/// `deploy/` or copies paths from that folder by name (then the root).
fn context_of(path: &str, parsed: &ParsedDockerfile) -> String {
    let Some((dir, _)) = path.rsplit_once('/') else {
        return ".".to_owned();
    };
    let from_root = dir == "deploy"
        || dir.starts_with("deploy/")
        || parsed
            .copied
            .iter()
            .any(|c| c.trim_start_matches("./").starts_with(&format!("{dir}/")));
    if from_root {
        ".".to_owned()
    } else {
        dir.to_owned()
    }
}

/// The own build proposed for `repo` (`owner/name`) from its Dockerfiles
/// (the first one builds) and its chart folder, if any.
pub fn propose(
    repo: &str,
    dockerfiles: Vec<DetectedDockerfile>,
    chart: Option<String>,
    listed: bool,
) -> Detected {
    let mut notes = Vec::new();
    if !listed {
        notes.push(
            "The repository's files could not be listed (not synced yet?): only the usual places were read."
                .to_owned(),
        );
    }
    let Some(first) = dockerfiles.first() else {
        notes.push("No Dockerfile was found in the repository: add one, or set the build by hand under Advanced.".to_owned());
        return Detected {
            build: None,
            required_args: Vec::new(),
            dockerfiles,
            notes,
        };
    };
    let p = &first.parsed;
    if dockerfiles.len() > 1 {
        notes.push(format!(
            "{} Dockerfiles were found; {} is proposed. Pick another under Advanced.",
            dockerfiles.len(),
            first.path
        ));
    }
    let app = if serves_static(p.base_image.as_deref()) {
        "site"
    } else {
        "app"
    };
    let image = OwnImage {
        app: app.to_owned(),
        name: image_name(repo),
        dockerfile: first.path.clone(),
        context: context_of(&first.path, p),
        values: ValuesPaths::default(),
        build_args: BTreeMap::new(),
        target: None,
        build_secrets: BTreeMap::new(),
        generated: None,
    };
    let web = if chart.is_none() {
        let d = WebApp::default();
        if p.port.is_none() {
            notes.push(format!(
                "{} exposes no port: Studio's chart assumes {}.",
                first.path, d.port
            ));
        }
        match (&p.user, p.run_as_user) {
            (Some(u), None) => notes.push(format!(
                "{} runs as '{u}', whose numeric uid it does not say: the image's own user is kept.",
                first.path
            )),
            (None, _) => notes.push(format!(
                "{} sets no USER: the image must not run as root, or the pod will not start.",
                first.path
            )),
            _ => {}
        }
        Some(WebApp {
            port: p.port.unwrap_or(d.port),
            health_path: p.health_path.clone().unwrap_or(d.health_path.clone()),
            writable_paths: p.volumes.clone(),
            run_as_user: p.run_as_user,
            ..d
        })
    } else {
        None
    };
    Detected {
        build: Some(OwnBuild::one(vec![image], chart, web, None)),
        required_args: p.required_args.clone(),
        dockerfiles,
        notes,
    }
}

#[cfg(test)]
#[path = "build_detect_tests.rs"]
mod tests;
