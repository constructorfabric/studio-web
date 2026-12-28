//! Glasshouse build protection (#1306): the project's code does not leave
//! through a build's log, its images or a deploy's runtime.
//!
//! On where the deployment's edition guarantees it
//! (`studio_kit_ports::composition::BUILD_PROTECTION`, Glasshouse). The parts:
//!
//! - this module: what counts as protected code and how a text is masked --
//!   the Rust reading of the IDE's answers filter
//!   (`kits/ide/theia/studio/src/node/glasshouse-answers.ts`): every line of
//!   a code file, normalized, is known by its fingerprint, and any line of a
//!   text that is one of them is withheld; secrets are removed first;
//! - `protection_image` and `protection_push`: the build Job's side -- the
//!   Job told it is protected and which vendor's code to look for, its own
//!   failures masked, each image checked layer by layer for the vendor's
//!   files and for source maps, and pushed only once every image passed;
//! - `protection_deploy`: what a deploy may not turn on (a debugger,
//!   source maps, a directory listing), read off the rendered chart;
//! - `service::protection_service` (`service_protection.rs`): the server's side -- a build's log masked
//!   before it is returned, with the vendor's code (or, failing that, every
//!   tracked code file) read from this server's checkout, and the refusals in
//!   the organization's audit.
//!
//! What is a guarantee and what is best-effort is said in
//! `docs/glasshouse/build-protection.md`.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::LazyLock;

use regex::Regex;

/// The Job's variable that says a build is protected; its value is the work
/// folder the build's sources are under (`/work`).
pub const ENV: &str = "STUDIO_BUILD_PROTECTION";

/// What a withheld run of lines is replaced with.
pub const WITHHELD: &str = "[protected code withheld]";

/// What stands for a log that could not be masked: the code it would be
/// masked against could not be read, so none of it is shown.
pub const WITHHELD_WHOLE: &str = "[this log is withheld: the project's code could not be read to \
                                  mask it, so none of the log is shown]";

/// A code file larger than this is not read: generated or vendored, it says
/// little about where a line came from, and a log does not quote it whole.
pub const MAX_FILE: u64 = 512 * 1024;
/// At most this many files of one tree are read.
pub const MAX_FILES: usize = 8000;
/// A line shorter than this is in every file (`}`, `return;`): it cannot
/// identify a quote.
const MIN_LINE: usize = 12;

/// Whether this deployment's edition guarantees build protection.
pub fn guaranteed() -> bool {
    studio_kit_ports::composition::guaranteed(studio_kit_ports::composition::BUILD_PROTECTION)
}

/// Source files whose text counts as code; documentation and data stay
/// readable. The answers filter's list.
const CODE: &[&str] = &[
    "ts", "tsx", "js", "jsx", "mjs", "cjs", "rs", "py", "go", "java", "kt", "cs", "c", "h", "cpp",
    "hpp", "rb", "php", "swift", "scala", "vue", "svelte", "css", "scss", "sql", "sh",
];

/// Whether `path` names a code file.
pub fn is_code(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && !stem.ends_with('/') && CODE.contains(&ext))
}

static SECRETS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\bsk-[A-Za-z0-9_-]{20,}\b",
        r"\bgh[pousr]_[A-Za-z0-9]{36,}\b",
        r"\bAKIA[0-9A-Z]{16}\b",
        r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b",
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----",
    ]
    .iter()
    .filter_map(|p| Regex::new(p).ok())
    .collect()
});

/// What a log line carries before the text a tool printed: an ANSI colour,
/// BuildKit's step and time (`#12 0.345 `), a code frame's line number
/// (`> 12 | `, `12: `), a diff's marker.
static ANSI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").expect("a valid pattern"));
static BUILDKIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#\d+ \d+(\.\d+)? ").expect("a valid pattern"));
static NUMBERED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\s>]*\d+(\s*[:|\t]\s?|\s{2,})").expect("a valid pattern"));
static FRAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\|\s?").expect("a valid pattern"));

fn normalize(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Braces, blank lines and one-word lines are in every file: they cannot
/// identify a quote.
fn significant(line: &str) -> bool {
    if line.len() < MIN_LINE {
        return false;
    }
    let mut run = 0;
    for c in line.chars() {
        if c.is_ascii_alphabetic() || c == '_' {
            run += 1;
            if run >= 3 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// A log line as the code it may quote.
fn bare(line: &str) -> String {
    let line = ANSI.replace_all(line, "");
    let line = BUILDKIT.replace(&line, "");
    let line = NUMBERED.replace(&line, "");
    let line = FRAME.replace(&line, "");
    let line = line.trim_start();
    let line = match line.strip_prefix(['+', '-']) {
        Some(rest) if !rest.starts_with(['+', '-']) => rest,
        _ => line,
    };
    normalize(line)
}

fn fingerprint(line: &str) -> u64 {
    // The standard hasher with its fixed keys: the same within one process,
    // which is all an index needs; it is never stored.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    line.hash(&mut h);
    h.finish()
}

/// The protected code, line by line, to recognise any of it in a text.
#[derive(Debug, Default)]
pub struct ProtectedLines {
    lines: HashSet<u64>,
}

/// A text, masked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Masked {
    pub text: String,
    /// How many of its lines were withheld.
    pub withheld: usize,
    /// How many secrets were removed.
    pub secrets: usize,
}

impl ProtectedLines {
    /// Every significant line of `content`, one file's.
    pub fn add(&mut self, content: &str) {
        for line in content.lines() {
            let line = normalize(line);
            if significant(&line) {
                self.lines.insert(fingerprint(&line));
            }
        }
    }

    /// Whether `line` of a log is one of the protected lines.
    pub fn holds(&self, line: &str) -> bool {
        let candidate = bare(line);
        if !significant(&candidate) {
            return false;
        }
        self.lines.contains(&fingerprint(&candidate))
            || candidate
                .strip_suffix([';', ','])
                .is_some_and(|c| self.lines.contains(&fingerprint(c)))
    }

    /// `text` with its secrets removed and every protected line withheld; a
    /// run of withheld lines is one placeholder.
    pub fn mask(&self, text: &str) -> Masked {
        let (text, secrets) = without_secrets(text);
        let mut out: Vec<&str> = Vec::new();
        let mut withheld = 0;
        let mut in_run = false;
        for line in text.split('\n') {
            if self.holds(line) {
                withheld += 1;
                if !in_run {
                    out.push(WITHHELD);
                }
                in_run = true;
            } else {
                out.push(line);
                in_run = false;
            }
        }
        Masked {
            text: if withheld > 0 { out.join("\n") } else { text },
            withheld,
            secrets,
        }
    }
}

/// `text` with every secret the patterns know replaced, and how many.
pub fn without_secrets(text: &str) -> (String, usize) {
    let mut count = 0;
    let mut out = text.to_owned();
    for p in SECRETS.iter() {
        let n = p.find_iter(&out).count();
        if n > 0 {
            count += n;
            out = p.replace_all(&out, "[secret removed]").into_owned();
        }
    }
    (out, count)
}

/// A log that cannot be masked, as it is shown: nothing of it, when it says
/// anything at all.
pub fn withheld_whole(text: &str) -> Masked {
    if text.trim().is_empty() {
        return Masked {
            text: text.to_owned(),
            withheld: 0,
            secrets: 0,
        };
    }
    Masked {
        text: WITHHELD_WHOLE.to_owned(),
        withheld: text.lines().count(),
        secrets: 0,
    }
}

#[cfg(test)]
#[path = "protection_tests.rs"]
mod tests;
