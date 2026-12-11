//! Which languages a repository is written in: a linguist-style count of
//! bytes per language over the files of one commit.
//!
//! What decides a file's language is data, not code: [`EXTENSIONS`] and
//! [`FILENAMES`] map a name to a language, [`LANGUAGES`] says what kind each
//! language is (`programming`, `markup`, `data`, `prose`, as GitHub's linguist
//! sorts them). What is left out is data too: vendored directories
//! ([`VENDORED_DIRS`], [`VENDORED_FILES`]), generated files ([`GENERATED_FILES`],
//! [`GENERATED_SUFFIXES`]), anything over [`MAX_FILE_BYTES`], and a binary (a
//! NUL byte in its first 8000 bytes, as git decides). A repository's root
//! `.gitattributes` overrides all of it per path: `linguist-vendored`,
//! `linguist-generated`, `linguist-documentation` (set or unset) and
//! `linguist-language=<name>`.
//!
//! No content is read to guess a language (no shebangs, no heuristics between
//! `.h` flavours): a name is enough for a project's headline, and it keeps a
//! 7 000-file repository to one `ls-tree` and one `cat-file` of the
//! candidates.

use std::collections::HashMap;

/// A file bigger than this is not counted: at that size it is data or
/// generated, whatever its extension says.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// How much of a file git looks at to call it binary; the same here.
pub const BINARY_PROBE_BYTES: usize = 8000;

/// What a language is, as linguist sorts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageKind {
    Programming,
    Markup,
    Data,
    Prose,
}

impl LanguageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Programming => "programming",
            Self::Markup => "markup",
            Self::Data => "data",
            Self::Prose => "prose",
        }
    }
}

use LanguageKind::{Data, Markup, Programming, Prose};

/// Every language this detector names, and its kind.
pub const LANGUAGES: &[(&str, LanguageKind)] = &[
    ("Assembly", Programming),
    ("Batchfile", Programming),
    ("C", Programming),
    ("C#", Programming),
    ("C++", Programming),
    ("Clojure", Programming),
    ("CMake", Programming),
    ("Dart", Programming),
    ("Dockerfile", Programming),
    ("Elixir", Programming),
    ("Erlang", Programming),
    ("F#", Programming),
    ("Go", Programming),
    ("Groovy", Programming),
    ("Haskell", Programming),
    ("HCL", Programming),
    ("Java", Programming),
    ("JavaScript", Programming),
    ("Julia", Programming),
    ("Kotlin", Programming),
    ("Lua", Programming),
    ("Makefile", Programming),
    ("Nix", Programming),
    ("Objective-C", Programming),
    ("Objective-C++", Programming),
    ("Perl", Programming),
    ("PHP", Programming),
    ("PLpgSQL", Programming),
    ("PowerShell", Programming),
    ("Python", Programming),
    ("R", Programming),
    ("Ruby", Programming),
    ("Rust", Programming),
    ("Scala", Programming),
    ("Shell", Programming),
    ("Solidity", Programming),
    ("Starlark", Programming),
    ("Swift", Programming),
    ("TypeScript", Programming),
    ("Vim Script", Programming),
    ("Visual Basic .NET", Programming),
    ("Zig", Programming),
    ("Astro", Markup),
    ("CSS", Markup),
    ("EJS", Markup),
    ("Handlebars", Markup),
    ("HTML", Markup),
    ("Jupyter Notebook", Markup),
    ("Less", Markup),
    ("Pug", Markup),
    ("Razor", Markup),
    ("Sass", Markup),
    ("SCSS", Markup),
    ("Stylus", Markup),
    ("Svelte", Markup),
    ("TeX", Markup),
    ("Twig", Markup),
    ("Vue", Markup),
    ("CSV", Data),
    ("GraphQL", Data),
    ("INI", Data),
    ("JSON", Data),
    ("Protocol Buffer", Data),
    ("SQL", Data),
    ("SVG", Data),
    ("TOML", Data),
    ("XML", Data),
    ("YAML", Data),
    ("AsciiDoc", Prose),
    ("Markdown", Prose),
    ("reStructuredText", Prose),
    ("Text", Prose),
];

/// A file's extension (lower case, without the dot) → its language.
pub const EXTENSIONS: &[(&str, &str)] = &[
    ("asm", "Assembly"),
    ("s", "Assembly"),
    ("bat", "Batchfile"),
    ("cmd", "Batchfile"),
    ("c", "C"),
    ("h", "C"),
    ("cs", "C#"),
    ("csx", "C#"),
    ("csproj", "C#"),
    ("cpp", "C++"),
    ("cc", "C++"),
    ("cxx", "C++"),
    ("c++", "C++"),
    ("hpp", "C++"),
    ("hh", "C++"),
    ("hxx", "C++"),
    ("ino", "C++"),
    ("clj", "Clojure"),
    ("cljs", "Clojure"),
    ("cljc", "Clojure"),
    ("cmake", "CMake"),
    ("dart", "Dart"),
    ("dockerfile", "Dockerfile"),
    ("ex", "Elixir"),
    ("exs", "Elixir"),
    ("erl", "Erlang"),
    ("hrl", "Erlang"),
    ("fs", "F#"),
    ("fsi", "F#"),
    ("fsx", "F#"),
    ("fsproj", "F#"),
    ("go", "Go"),
    ("groovy", "Groovy"),
    ("gradle", "Groovy"),
    ("hs", "Haskell"),
    ("tf", "HCL"),
    ("tfvars", "HCL"),
    ("hcl", "HCL"),
    ("java", "Java"),
    ("js", "JavaScript"),
    ("mjs", "JavaScript"),
    ("cjs", "JavaScript"),
    ("jsx", "JavaScript"),
    ("jl", "Julia"),
    ("kt", "Kotlin"),
    ("kts", "Kotlin"),
    ("lua", "Lua"),
    ("mk", "Makefile"),
    ("mak", "Makefile"),
    ("nix", "Nix"),
    ("m", "Objective-C"),
    ("mm", "Objective-C++"),
    ("pl", "Perl"),
    ("pm", "Perl"),
    ("php", "PHP"),
    ("pgsql", "PLpgSQL"),
    ("ps1", "PowerShell"),
    ("psm1", "PowerShell"),
    ("psd1", "PowerShell"),
    ("py", "Python"),
    ("pyi", "Python"),
    ("pyw", "Python"),
    ("r", "R"),
    ("rb", "Ruby"),
    ("rake", "Ruby"),
    ("gemspec", "Ruby"),
    ("rs", "Rust"),
    ("scala", "Scala"),
    ("sc", "Scala"),
    ("sh", "Shell"),
    ("bash", "Shell"),
    ("zsh", "Shell"),
    ("ksh", "Shell"),
    ("sol", "Solidity"),
    ("bzl", "Starlark"),
    ("star", "Starlark"),
    ("swift", "Swift"),
    ("ts", "TypeScript"),
    ("mts", "TypeScript"),
    ("cts", "TypeScript"),
    ("tsx", "TypeScript"),
    ("vim", "Vim Script"),
    ("vb", "Visual Basic .NET"),
    ("vbproj", "Visual Basic .NET"),
    ("zig", "Zig"),
    ("astro", "Astro"),
    ("css", "CSS"),
    ("ejs", "EJS"),
    ("hbs", "Handlebars"),
    ("handlebars", "Handlebars"),
    ("html", "HTML"),
    ("htm", "HTML"),
    ("xhtml", "HTML"),
    ("ipynb", "Jupyter Notebook"),
    ("less", "Less"),
    ("pug", "Pug"),
    ("cshtml", "Razor"),
    ("razor", "Razor"),
    ("sass", "Sass"),
    ("scss", "SCSS"),
    ("styl", "Stylus"),
    ("svelte", "Svelte"),
    ("tex", "TeX"),
    ("twig", "Twig"),
    ("vue", "Vue"),
    ("csv", "CSV"),
    ("tsv", "CSV"),
    ("graphql", "GraphQL"),
    ("gql", "GraphQL"),
    ("ini", "INI"),
    ("cfg", "INI"),
    ("json", "JSON"),
    ("jsonc", "JSON"),
    ("json5", "JSON"),
    ("proto", "Protocol Buffer"),
    ("sql", "SQL"),
    ("svg", "SVG"),
    ("toml", "TOML"),
    ("xml", "XML"),
    ("xsd", "XML"),
    ("xsl", "XML"),
    ("xslt", "XML"),
    ("xaml", "XML"),
    ("props", "XML"),
    ("targets", "XML"),
    ("resx", "XML"),
    ("plist", "XML"),
    ("yaml", "YAML"),
    ("yml", "YAML"),
    ("adoc", "AsciiDoc"),
    ("asciidoc", "AsciiDoc"),
    ("md", "Markdown"),
    ("markdown", "Markdown"),
    ("mdx", "Markdown"),
    ("rst", "reStructuredText"),
    ("txt", "Text"),
];

/// A whole file name (lower case) → its language, checked before the
/// extension.
pub const FILENAMES: &[(&str, &str)] = &[
    ("dockerfile", "Dockerfile"),
    ("containerfile", "Dockerfile"),
    ("makefile", "Makefile"),
    ("gnumakefile", "Makefile"),
    ("cmakelists.txt", "CMake"),
    ("rakefile", "Ruby"),
    ("gemfile", "Ruby"),
    ("vagrantfile", "Ruby"),
    ("podfile", "Ruby"),
    ("jenkinsfile", "Groovy"),
    ("build", "Starlark"),
    ("build.bazel", "Starlark"),
    ("workspace", "Starlark"),
    ("workspace.bazel", "Starlark"),
    (".bashrc", "Shell"),
    (".bash_profile", "Shell"),
    (".zshrc", "Shell"),
    (".profile", "Shell"),
    (".editorconfig", "INI"),
    (".gitconfig", "INI"),
];

/// A directory with any of these names, anywhere in a path, holds someone
/// else's code or a build's output (compared lower case).
pub const VENDORED_DIRS: &[&str] = &[
    ".git",
    ".gradle",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".angular",
    ".venv",
    ".tox",
    ".yarn",
    ".pnpm-store",
    ".mypy_cache",
    ".pytest_cache",
    "__pycache__",
    "bin",
    "bower_components",
    "build",
    "carthage",
    "coverage",
    "dist",
    "jspm_packages",
    "node_modules",
    "obj",
    "out",
    "pods",
    "site-packages",
    "target",
    "third_party",
    "third-party",
    "thirdparty",
    "vendor",
    "vendors",
    "venv",
];

/// Files that are someone else's whatever their directory (lower case).
pub const VENDORED_FILES: &[&str] = &["gradlew", "gradlew.bat", "mvnw", "mvnw.cmd"];

/// Files a tool writes (lockfiles above all), by whole name, lower case.
pub const GENERATED_FILES: &[&str] = &[
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "cargo.lock",
    "gemfile.lock",
    "composer.lock",
    "poetry.lock",
    "pipfile.lock",
    "uv.lock",
    "go.sum",
    "packages.lock.json",
    "flake.lock",
    "mix.lock",
    "pubspec.lock",
    "podfile.lock",
];

/// Files a tool writes, by the end of their name, lower case.
pub const GENERATED_SUFFIXES: &[&str] = &[
    ".min.js",
    ".min.css",
    "-min.js",
    ".map",
    ".designer.cs",
    ".g.cs",
    ".g.i.cs",
    ".generated.cs",
    ".generated.ts",
    ".pb.go",
    ".pb.cc",
    ".pb.h",
    "_pb2.py",
    "_pb2_grpc.py",
];

/// One counted language of a repository.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LanguageShare {
    pub name: String,
    pub kind: LanguageKind,
    pub bytes: u64,
    pub files: u32,
    /// `bytes` over every counted byte of the repository, 0..=1, four
    /// decimals.
    pub share: f64,
}

/// What a `.gitattributes` says about one path, for the attributes linguist
/// reads. `None` = not said: the built-in rules decide.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathAttrs {
    pub vendored: Option<bool>,
    pub generated: Option<bool>,
    pub documentation: Option<bool>,
    pub language: Option<String>,
}

/// The linguist lines of a `.gitattributes`, in file order (the last match
/// of an attribute wins, as in git).
#[derive(Debug, Clone, Default)]
pub struct Attributes {
    rules: Vec<Rule>,
}

#[derive(Debug, Clone)]
struct Rule {
    pattern: String,
    anchored: bool,
    attrs: PathAttrs,
}

/// Two spellings of one language: case aside, and `-` for a space (how a
/// `.gitattributes` value spells `Vim Script`).
fn same_language(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes().zip(b.bytes()).all(|(x, y)| {
            let norm = |c: u8| {
                if c == b'-' {
                    b' '
                } else {
                    c.to_ascii_lowercase()
                }
            };
            norm(x) == norm(y)
        })
}

impl Attributes {
    /// Read a `.gitattributes`. Lines that say nothing linguist reads are
    /// dropped; macros and negated patterns are not supported (git does not
    /// allow the latter either).
    pub fn parse(text: &str) -> Self {
        let mut rules = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            let mut words = line.split_whitespace();
            let Some(pattern) = words.next() else {
                continue;
            };
            if pattern.starts_with('!') {
                continue;
            }
            let mut attrs = PathAttrs::default();
            for word in words {
                let (set, rest) = match word.strip_prefix('-') {
                    Some(rest) => (false, rest),
                    None => (true, word.strip_prefix('!').unwrap_or(word)),
                };
                let (name, value) = match rest.split_once('=') {
                    Some((n, v)) => (n, Some(v)),
                    None => (rest, None),
                };
                let flag = || match value {
                    None => Some(set),
                    Some(v) => match v.to_ascii_lowercase().as_str() {
                        "true" | "1" | "yes" => Some(true),
                        "false" | "0" | "no" => Some(false),
                        _ => None,
                    },
                };
                match name {
                    "linguist-vendored" => attrs.vendored = flag(),
                    "linguist-generated" => attrs.generated = flag(),
                    "linguist-documentation" => attrs.documentation = flag(),
                    "linguist-language" => {
                        attrs.language = value.filter(|v| set && !v.is_empty()).map(str::to_owned);
                    }
                    _ => {}
                }
            }
            if attrs != PathAttrs::default() {
                // A pattern with a slash anywhere but at its end is matched
                // against the whole path, from the root; one without, against
                // the file name at any depth (gitignore's rule).
                let anchored = pattern.trim_end_matches('/').contains('/');
                rules.push(Rule {
                    pattern: pattern.trim_start_matches('/').to_owned(),
                    anchored,
                    attrs,
                });
            }
        }
        Self { rules }
    }

    /// What the file at `path` (repository-relative, `/`-separated) is said
    /// to be.
    pub fn of(&self, path: &str) -> PathAttrs {
        let mut out = PathAttrs::default();
        let base = path.rsplit('/').next().unwrap_or(path);
        for Rule {
            pattern,
            anchored,
            attrs,
        } in &self.rules
        {
            let hit = if *anchored {
                glob(pattern.as_bytes(), path.as_bytes())
            } else {
                glob(pattern.as_bytes(), base.as_bytes())
            };
            if !hit {
                continue;
            }
            if attrs.vendored.is_some() {
                out.vendored = attrs.vendored;
            }
            if attrs.generated.is_some() {
                out.generated = attrs.generated;
            }
            if attrs.documentation.is_some() {
                out.documentation = attrs.documentation;
            }
            if attrs.language.is_some() {
                out.language.clone_from(&attrs.language);
            }
        }
        out
    }
}

/// A git wildmatch, enough for `.gitattributes`: `*` and `?` stop at `/`,
/// `**` crosses it; no character classes.
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    if let Some(rest) = pattern.strip_prefix(b"**") {
        let rest = rest.strip_prefix(b"/").unwrap_or(rest);
        if rest.is_empty() {
            return true;
        }
        return (0..=text.len())
            .filter(|&i| i == 0 || text[i - 1] == b'/')
            .any(|i| glob(rest, &text[i..]));
    }
    match pattern.first() {
        None => text.is_empty(),
        Some(b'*') => {
            let rest = &pattern[1..];
            let mut i = 0;
            loop {
                if glob(rest, &text[i..]) {
                    return true;
                }
                if i >= text.len() || text[i] == b'/' {
                    return false;
                }
                i += 1;
            }
        }
        Some(b'?') => !text.is_empty() && text[0] != b'/' && glob(&pattern[1..], &text[1..]),
        Some(&c) => !text.is_empty() && text[0] == c && glob(&pattern[1..], &text[1..]),
    }
}

/// The kind of a language by name; one this table does not know (a
/// `linguist-language` of the repository's own) counts as programming.
pub fn kind_of(name: &str) -> LanguageKind {
    LANGUAGES
        .iter()
        .find(|(n, _)| same_language(n, name))
        .map_or(Programming, |(_, k)| *k)
}

/// The language a file's name says, if any.
pub fn language_of_name(path: &str) -> Option<&'static str> {
    let base = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if let Some((_, lang)) = FILENAMES.iter().find(|(n, _)| *n == base) {
        return Some(lang);
    }
    // `Dockerfile.dev`, `Dockerfile-prod`.
    if base.starts_with("dockerfile.") || base.starts_with("dockerfile-") {
        return Some("Dockerfile");
    }
    let (_, ext) = base.rsplit_once('.')?;
    EXTENSIONS
        .iter()
        .find(|(e, _)| *e == ext)
        .map(|(_, lang)| *lang)
}

/// Whether the built-in rules leave `path` out as vendored.
pub fn is_vendored(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let mut segments: Vec<&str> = lower.split('/').collect();
    let base = segments.pop().unwrap_or_default();
    VENDORED_FILES.contains(&base)
        || segments.iter().any(|s| VENDORED_DIRS.contains(s))
        // ASP.NET's client libraries (libman).
        || lower.contains("wwwroot/lib/")
}

/// Whether the built-in rules leave `path` out as generated.
pub fn is_generated(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    GENERATED_FILES.contains(&base) || GENERATED_SUFFIXES.iter().any(|s| base.ends_with(s))
}

/// One file the count would take, before the binary check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub path: String,
    pub size: u64,
    pub language: String,
}

/// The files of a tree (`(path, size)`) that name a language and are not
/// left out, with that language.
pub fn candidates<'a>(
    files: impl IntoIterator<Item = (&'a str, u64)>,
    attributes: &Attributes,
) -> Vec<Candidate> {
    files
        .into_iter()
        .filter_map(|(path, size)| {
            if size == 0 || size > MAX_FILE_BYTES {
                return None;
            }
            let attrs = attributes.of(path);
            if attrs.vendored.unwrap_or_else(|| is_vendored(path))
                || attrs.generated.unwrap_or_else(|| is_generated(path))
                || attrs.documentation.unwrap_or(false)
            {
                return None;
            }
            let language = match attrs.language {
                Some(named) => LANGUAGES
                    .iter()
                    .find(|(n, _)| same_language(n, &named))
                    .map_or(named, |(n, _)| (*n).to_owned()),
                None => language_of_name(path)?.to_owned(),
            };
            Some(Candidate {
                path: path.to_owned(),
                size,
                language,
            })
        })
        .collect()
}

/// The languages of `candidates` that are not binary, biggest first (ties
/// by name), with their share of every counted byte.
pub fn tally(candidates: &[Candidate], is_binary: &dyn Fn(&str) -> bool) -> Vec<LanguageShare> {
    let mut by_name: HashMap<&str, (u64, u32)> = HashMap::new();
    for c in candidates {
        if is_binary(&c.path) {
            continue;
        }
        let entry = by_name.entry(c.language.as_str()).or_default();
        entry.0 += c.size;
        entry.1 += 1;
    }
    let total: u64 = by_name.values().map(|(b, _)| b).sum();
    let mut out: Vec<LanguageShare> = by_name
        .into_iter()
        .map(|(name, (bytes, files))| LanguageShare {
            name: name.to_owned(),
            kind: kind_of(name),
            bytes,
            files,
            #[allow(clippy::cast_precision_loss)]
            share: if total == 0 {
                0.0
            } else {
                ((bytes as f64 / total as f64) * 10_000.0).round() / 10_000.0
            },
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Whether the start of a file says it is binary: a NUL byte in its first
/// [`BINARY_PROBE_BYTES`].
pub fn looks_binary(head: &[u8]) -> bool {
    head.iter().take(BINARY_PROBE_BYTES).any(|b| *b == 0)
}

/// The languages of `dir`'s checkout at `commit`: `ls-tree` for the files
/// and sizes, the root `.gitattributes` at that commit, and one `cat-file`
/// of the candidates for the binary check. `None` when `dir` holds no such
/// commit. Blocking.
pub fn of_checkout(dir: &std::path::Path, commit: &str) -> Option<Vec<LanguageShare>> {
    use crate::connectors::sdk::git_checkout;
    let tree = git_checkout::ls_tree_at(dir, commit)?;
    let attributes = git_checkout::show_file_at(dir, commit, ".gitattributes")
        .map(|text| Attributes::parse(&text))
        .unwrap_or_default();
    let blob_of: HashMap<&str, &str> = tree
        .iter()
        .map(|(path, sha, _)| (path.as_str(), sha.as_str()))
        .collect();
    let found = candidates(
        tree.iter().filter_map(|(path, _, size)| {
            let size = u64::try_from((*size)?).ok()?;
            Some((path.as_str(), size))
        }),
        &attributes,
    );
    let shas: Vec<String> = found
        .iter()
        .filter_map(|c| blob_of.get(c.path.as_str()).map(|s| (*s).to_owned()))
        .collect();
    // Without the check every candidate counts: a known extension on a
    // binary is rare, and a count is still worth more than none.
    let binary = git_checkout::binary_blobs(dir, &shas, &looks_binary).unwrap_or_default();
    Some(tally(&found, &|path| {
        blob_of.get(path).is_some_and(|sha| binary.contains(*sha))
    }))
}

#[cfg(test)]
#[path = "languages_tests.rs"]
mod tests;
