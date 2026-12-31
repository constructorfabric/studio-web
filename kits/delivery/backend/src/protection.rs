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
    /// A code file was left out (over [`MAX_FILE`], or past [`MAX_FILES`]):
    /// the index cannot say a file's lines are not the vendor's.
    incomplete: bool,
}

/// What the Studio MCP's safe answers ask of the index
/// (`studio_kit_ports::session::VendorLines`): only whether a line is one of
/// the protected lines.
impl studio_kit_ports::session::VendorLines for ProtectedLines {
    fn holds(&self, line: &str) -> bool {
        ProtectedLines::holds(self, line)
    }

    /// A code file, while every code file was read: once one was left out,
    /// no file is covered, since which one is not known.
    fn covers(&self, path: &str) -> bool {
        !self.incomplete && is_code(path)
    }

    fn complete(&self) -> bool {
        !self.incomplete
    }
}

/// A text, masked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Masked {
    pub text: String,
    /// How many of its lines were withheld.
    pub withheld: usize,
    /// How many secrets were removed.
    pub secrets: usize,
    /// How many long code blocks were withheld ([`mask_code_blocks`]), their
    /// lines counted in `withheld`.
    pub blocks: usize,
}

impl ProtectedLines {
    /// A code file was not read into the index.
    pub fn mark_incomplete(&mut self) {
        self.incomplete = true;
    }

    /// Every significant line of `content`, one file's.
    pub fn add(&mut self, content: &str) {
        for line in content.lines() {
            let line = normalize(line);
            if significant(&line) {
                self.lines.insert(fingerprint(&line));
            }
        }
    }

    /// Whether `line` of a log is one of the protected lines: as written
    /// first (a line of code may itself start with `-` or `+`), then as the
    /// code a log line may quote.
    pub fn holds(&self, line: &str) -> bool {
        let written = normalize(line);
        if significant(&written) && self.lines.contains(&fingerprint(&written)) {
            return true;
        }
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
            blocks: 0,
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
            blocks: 0,
        };
    }
    Masked {
        text: WITHHELD_WHOLE.to_owned(),
        withheld: text.lines().count(),
        secrets: 0,
        blocks: 0,
    }
}

/// What a long run of code lines is replaced with.
pub const BLOCK_WITHHELD: &str = "[long code block withheld]";

/// From this many code-shaped lines in a row (blank and withheld lines
/// between them do not break the run) a log is taken to quote a file
/// verbatim, whatever file it is: one too large or too many to be indexed,
/// one renamed, one fetched at build time. A tool's own messages are not
/// shaped like code for this long.
pub const LONG_BLOCK: usize = 20;

/// The start of a line of code: a keyword most languages open a statement
/// or a declaration with, a markup tag, a comment.
static CODE_START: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:(?:import|export|from|const|let|var|function|class|interface|enum|type|return|if|else|for|while|switch|case|default|try|catch|finally|throw|async|await|def|fn|pub|use|impl|struct|trait|mod|package|public|private|protected|static|module|require|yield|new|this|self)\b|#include\b|#\[|@[A-Za-z]|</?[A-Za-z][\w.-]*[\s>/]|//|/\*|\*\s|\*$)",
    )
    .expect("a valid pattern")
});

/// How a log line counts toward a long code block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Shaped like a line of code.
    Code,
    /// Blank, or already withheld: neither starts nor breaks a run.
    Neutral,
    /// Anything else: a tool's own words. It ends a run.
    Other,
}

fn shape(line: &str) -> Shape {
    if line == WITHHELD || line == BLOCK_WITHHELD {
        return Shape::Neutral;
    }
    let b = bare(line);
    if b.is_empty() {
        return Shape::Neutral;
    }
    // A stack trace's frame (`at f (file.js:1:2)`) ends like code and says
    // where, not what.
    if b.starts_with("at ") {
        return Shape::Other;
    }
    let ends_like_code = b.ends_with([';', '{', '}', '(', ')', '[', ']', ',']) || b.ends_with("=>");
    if ends_like_code || CODE_START.is_match(&b) {
        Shape::Code
    } else {
        Shape::Other
    }
}

/// `masked` with every run of [`LONG_BLOCK`] or more code-shaped lines
/// replaced with one [`BLOCK_WITHHELD`]: a file quoted at length is
/// withheld even when it is not one the index knows. Shorter runs -- a
/// compiler's code frame, a test's diff -- stay for the index to judge.
pub fn mask_code_blocks(masked: Masked) -> Masked {
    let lines: Vec<&str> = masked.text.split('\n').collect();
    let shapes: Vec<Shape> = lines.iter().map(|l| shape(l)).collect();
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    let (mut blocks, mut withheld) = (0, 0);
    let mut i = 0;
    while i < lines.len() {
        if shapes[i] != Shape::Code {
            out.push(lines[i]);
            i += 1;
            continue;
        }
        // The run from here to its last code line.
        let (mut j, mut last, mut code) = (i, i, 0);
        while j < lines.len() && shapes[j] != Shape::Other {
            if shapes[j] == Shape::Code {
                code += 1;
                last = j;
            }
            j += 1;
        }
        if code >= LONG_BLOCK {
            out.push(BLOCK_WITHHELD);
            blocks += 1;
            withheld += code;
        } else {
            out.extend_from_slice(&lines[i..=last]);
        }
        i = last + 1;
    }
    if blocks == 0 {
        return masked;
    }
    Masked {
        text: out.join("\n"),
        withheld: masked.withheld + withheld,
        secrets: masked.secrets,
        blocks: masked.blocks + blocks,
    }
}

#[cfg(test)]
#[path = "protection_tests.rs"]
mod tests;
