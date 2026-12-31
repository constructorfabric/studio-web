//! Safe answers: what a tool's answer may carry when it leaves the glasshouse
//! edition through MCP.
//!
//! An agent that calls Studio's MCP runs outside the deployment, on the
//! developer's own machine, and its model provider reads every answer. In the
//! `glasshouse` edition the source code stays inside: an answer keeps its
//! explanation, and what is code (a fenced block, a diff, a line that reads as
//! code) is taken out and replaced by a marker, with a note saying why and
//! where to see the code instead. Secrets are masked and long stack traces are
//! cut. Outside glasshouse nothing here runs.
//!
//! For a tool that reads only the named project's own sources, where that
//! project's protected code can be read ([`VendorLines`], build protection's
//! index, #1306; the gate in `rest.rs` decides), the index is trusted only
//! where it knows the vendor's code: in a diff of a code file it indexes
//! ([`VendorLines::covers`]) that is not a brand-new file (nothing in a new
//! file shows whose code it is), and only when no diff in the answer touches the
//! vendor's code (no removed or context line the index holds; a pull request
//! that changes the vendor's code brings new vendor lines the index has not
//! synced yet). There a line is taken out only when it is one of the vendor's
//! lines, so the company's own code may leave (its own work, the safe-answers
//! rule). A diff of a document or a configuration file, every diff of an
//! answer that touches the vendor's code, and every line outside a diff go by
//! the all-code rule, plus any line the index holds. Where the index cannot be
//! read (no project in the call, a source never synced here, a checkout that
//! cannot be read), the rules read only the answer's text and take out every
//! line that reads as code, the developer's own too: the exit fails closed.
//! Both are a net, not a guarantee: code written as prose, a short line the
//! index does not keep, or a shape the rules do not know, passes. What holds
//! for the session's agent is the answers filter in the session, which knows
//! the vendor's lines (ADR-0094 D6).
//!
//! `mode` (`gears.studio-mcp.config.safe_answers`): `enforce` (the default),
//! `count` (a trial: log what would be taken out and change nothing) or `off`.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;
use studio_kit_ports::session::VendorLines;

/// What the check does in the glasshouse edition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Count,
    Enforce,
}

impl Mode {
    /// The configured word; anything else, a typo included, is `enforce`:
    /// a mistake in the setting must not let code out.
    pub fn parse(word: &str) -> Self {
        match word.trim().to_ascii_lowercase().as_str() {
            "off" => Self::Off,
            "count" => Self::Count,
            _ => Self::Enforce,
        }
    }
}

/// What came out of one answer.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Removed {
    /// Lines of code (fenced blocks, diffs, code-like lines) taken out.
    pub code_lines: usize,
    /// Secrets masked.
    pub secrets: usize,
    /// Stack-trace lines cut.
    pub trace_lines: usize,
    /// Of `code_lines`, those taken out because the index holds them: the
    /// vendor's, as far as the index knows.
    pub vendor_lines: usize,
    /// An index was given, but the diffs of the answer could not be held to
    /// it (one touched the vendor's code, or the answer was cut short), so
    /// every diff went whole: the rule was all code, not the index.
    pub all_code_fallback: bool,
}

impl Removed {
    pub fn any(&self) -> bool {
        self.code_lines + self.secrets + self.trace_lines > 0
    }

    fn add(&mut self, other: &Removed) {
        self.code_lines += other.code_lines;
        self.secrets += other.secrets;
        self.trace_lines += other.trace_lines;
        self.vendor_lines += other.vendor_lines;
        self.all_code_fallback |= other.all_code_fallback;
    }
}

/// Where code was taken out of a text.
pub const CODE_MARKER: &str = "[code removed: source code does not leave Glasshouse]";
/// Where the vendor's code was taken out of a text, read against the
/// project's index: the session's answers filter's marker (ADR-0094 D6).
pub const VENDOR_MARKER: &str = "[vendor code withheld: ask for a description instead]";

/// Which rule took code out of an answer, for its audit entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Every line that reads as code: the project's code could not be read.
    AllCode,
    /// Only the vendor's lines, read against the project's index.
    VendorIndex,
}

impl Rule {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllCode => "all_code",
            Self::VendorIndex => "vendor_index",
        }
    }
}
const SECRET_MARKER: &str = "[secret removed]";
const TRACE_MARKER: &str = "[stack trace cut]";

/// The note an answer with code taken out carries, for the agent that reads it.
#[cfg(test)]
pub fn note(removed: &Removed) -> String {
    note_for(removed, Rule::AllCode)
}

/// The note an answer with code taken out carries, for the agent that reads
/// it, saying whose code it was when the rule knew.
pub fn note_for(removed: &Removed, rule: Rule) -> String {
    let mut parts = Vec::new();
    if removed.code_lines > 0 {
        parts.push(format!(
            "{} line{} of {}source code",
            removed.code_lines,
            if removed.code_lines == 1 { "" } else { "s" },
            // The vendor's only when every line taken out was one the index
            // holds: a fence or a code-like line of the company's goes too.
            if rule == Rule::VendorIndex && removed.vendor_lines == removed.code_lines {
                "the vendor's "
            } else {
                ""
            }
        ));
    }
    if removed.secrets > 0 {
        parts.push(format!(
            "{} secret{}",
            removed.secrets,
            if removed.secrets == 1 { "" } else { "s" }
        ));
    }
    if removed.trace_lines > 0 {
        parts.push("part of a stack trace".to_owned());
    }
    format!(
        "Glasshouse removed {} from this answer: source code, diffs and secrets do not leave \
         Glasshouse. Use the explanation that is left, describe what the code does in your own \
         words, and tell the user they can open the file in the Glasshouse IDE to see the code. \
         Asking again for the code, in parts or another way, gets the same answer.",
        parts.join(", ")
    )
}

/// The answer with what may not leave taken out, and what that was. Strings
/// are checked wherever they sit in the answer (most tools answer JSON), and
/// the rest of its shape is kept.
#[cfg(test)]
pub fn clean(answer: &Value) -> (Value, Removed) {
    clean_with(answer, None)
}

/// The answer with what may not leave taken out, and what that was. Strings
/// are checked wherever they sit in the answer (most tools answer JSON), and
/// the rest of its shape is kept. With `index`, held to the project's
/// protected code (`clean_text_held`). Whether its diffs may be held to the
/// index is decided once for the whole answer: not when any diff in any of
/// its strings touches the vendor's code, nor when the answer says it was cut
/// short (`"truncated": true`, a patch over the host's limit), since the part
/// cut off may be what touches it.
pub fn clean_with(answer: &Value, index: Option<&dyn VendorLines>) -> (Value, Removed) {
    let mut removed = Removed::default();
    let diff_index = index
        .filter(|i| i.complete() && !is_truncated(answer) && !value_touches_vendor(answer, *i));
    removed.all_code_fallback = index.is_some() && diff_index.is_none();
    let cleaned = clean_value(answer, index, diff_index, &mut removed);
    (cleaned, removed)
}

/// Whether the answer, or any object in it, says it was cut short.
fn is_truncated(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            fields.get("truncated") == Some(&Value::Bool(true)) || fields.values().any(is_truncated)
        }
        Value::Array(items) => items.iter().any(is_truncated),
        _ => false,
    }
}

/// Whether a diff in any string of the answer touches the vendor's code.
fn value_touches_vendor(value: &Value, index: &dyn VendorLines) -> bool {
    match value {
        Value::String(text) => touches_vendor(text, index),
        Value::Object(fields) => fields.values().any(|v| value_touches_vendor(v, index)),
        Value::Array(items) => items.iter().any(|v| value_touches_vendor(v, index)),
        _ => false,
    }
}

fn clean_value(
    value: &Value,
    index: Option<&dyn VendorLines>,
    diff_index: Option<&dyn VendorLines>,
    removed: &mut Removed,
) -> Value {
    match value {
        Value::String(text) => {
            let (cleaned, found) = clean_text_held(text, index, diff_index);
            removed.add(&found);
            Value::String(cleaned)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| clean_value(v, index, diff_index, removed))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| match v {
                    // A field named for a secret: its whole value.
                    Value::String(s) if secret_name(k) && s.len() >= 8 => {
                        removed.secrets += 1;
                        (k.clone(), Value::String(SECRET_MARKER.to_owned()))
                    }
                    _ => (k.clone(), clean_value(v, index, diff_index, removed)),
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// One text, line by line: fenced blocks and diffs go whole, code-like lines
/// go one by one, each run of them leaving one marker.
#[cfg(test)]
pub fn clean_text(text: &str) -> (String, Removed) {
    clean_text_with(text, None)
}

/// One text, line by line: fenced blocks and diffs go whole, code-like lines
/// one by one, each run leaving one marker. With `index`, two things change:
/// - in a diff, the lines of a file the index reads (a code file) are held
///   to it: only the vendor's go, the company's own stay, and the diff's
///   headers stay so what is left reads as written; any other file's lines
///   (a document, configuration) still go whole. Unless the diff touches the
///   vendor's code (a removed or unchanged line the index holds): it then
///   changes the vendor's code, its new lines are the vendor's too though not
///   in the index yet, and every diff in the text goes whole;
/// - outside a diff, the rule is the same, and any line or inline quote the
///   index holds goes as well, though it may not read as code.
#[cfg(test)]
pub fn clean_text_with(text: &str, index: Option<&dyn VendorLines>) -> (String, Removed) {
    let diff_index = index.filter(|i| i.complete() && !touches_vendor(text, *i));
    let (cleaned, mut removed) = clean_text_held(text, index, diff_index);
    removed.all_code_fallback = index.is_some() && diff_index.is_none();
    (cleaned, removed)
}

/// One text, with the decision already taken on whether its diffs may be
/// held to the index (`diff_index`): for an answer, once for all of it.
fn clean_text_held(
    text: &str,
    index: Option<&dyn VendorLines>,
    diff_index: Option<&dyn VendorLines>,
) -> (String, Removed) {
    let mut removed = Removed::default();
    let mut out: Vec<String> = Vec::new();
    let mut in_fence = false;
    let mut in_hunk = false;
    let mut covered = false;
    // A brand-new file in a diff: nothing in it can show whose code it is
    // (a pull request that adds only new vendor files has no removed or
    // context line the index holds, and the synced index does not hold its
    // lines yet), so it goes whole.
    let mut new_file = false;
    // The paths a file's headers name, old and new (a rename names both):
    // the file is held to the index only when every one is a file the index
    // reads, so a document renamed to `.sql` is not taken for code.
    let mut paths = DiffPaths::default();
    // The lines the current hunk still has, old and new, from its `@@`
    // range: inside them a line is content, even one that reads as a header
    // (a removed `-- a/x.sql` comment is written `--- a/x.sql`).
    let mut left: Option<(usize, usize)> = None;
    let mut in_key = false;
    // A key that begins inside a hunk's range ends with that range at the
    // latest: its lines are the hunk's, so the next file's headers are read
    // even when the key has no END line in the hunk.
    let mut key_in_range = false;
    // A key whose hunk ended before its END line: its body may go on in the
    // next hunk of the same file (a long key changed near both ends), so it
    // is taken out again from that hunk's header, until END or a new file.
    let mut key_carry = false;
    let mut trace_run = 0usize;
    let mut marked = false;
    let cut = |out: &mut Vec<String>, marked: &mut bool, marker: &str| {
        if !*marked {
            out.push(marker.to_owned());
            *marked = true;
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    let yaml = yaml_runs(&lines);
    for (at, line) in lines.iter().copied().enumerate() {
        let t = line.trim();
        // Inside a hunk's range every line counts against it, whatever it
        // holds: a key or a fence line taken out here still uses up a line
        // of the range, or the range would run on into what follows.
        let open_range = left.is_some_and(|(old, new)| old > 0 || new > 0);
        let count_in_range = |left: &mut Option<(usize, usize)>| {
            if let Some((old, new)) = left.as_mut().filter(|(old, new)| *old > 0 || *new > 0) {
                count_hunk_line(line, old, new);
            }
        };
        // A private key goes whole, from its BEGIN line to its END line, or
        // to the end of the hunk's range it began in.
        if in_key && key_in_range && !open_range {
            in_key = false;
            key_carry = true;
        }
        if in_key {
            count_in_range(&mut left);
            if t.contains("-----END") {
                in_key = false;
                key_carry = false;
            }
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if lower.contains("-----begin") && lower.contains("private key") {
            count_in_range(&mut left);
            removed.secrets += 1;
            out.push(SECRET_MARKER.to_owned());
            marked = false;
            in_key = !lower.contains("-----end");
            key_in_range = open_range;
            key_carry = false;
            continue;
        }
        // A fence line inside a hunk's range is a line of the diff (a context
        // line of a Markdown file), not the start of a code block: it neither
        // opens nor closes one, so the next file's headers are still read.
        if !open_range && (t.starts_with("```") || t.starts_with("~~~")) {
            in_fence = !in_fence;
            removed.code_lines += 1;
            cut(&mut out, &mut marked, CODE_MARKER);
            continue;
        }
        if in_fence {
            removed.code_lines += 1;
            continue;
        }
        let in_range = left.is_some_and(|(old, new)| old > 0 || new > 0);
        if in_hunk && in_range && !is_hunk_line(line) {
            // Not a hunk's line where one was due: the diff is not what its
            // range said, so nothing more of it is trusted.
            left = None;
            in_hunk = false;
            covered = false;
            key_carry = false;
        } else if !in_range && (is_diff_header(line) || (in_hunk && is_diff_meta(line))) {
            if line.starts_with("diff --git ") || (line.starts_with("--- ") && !paths.in_header) {
                // A new file: nothing of the last one's carries over, until
                // this one's paths are read and checked.
                new_file = false;
                paths = DiffPaths::default();
                key_carry = false;
            }
            in_hunk = true;
            left = hunk_counts(line);
            if key_carry && left.is_some() {
                // The same file's next hunk: the key's body goes on in it.
                in_key = true;
                key_in_range = true;
            }
            paths.in_header = left.is_none();
            if line.starts_with("new file mode ") || line.trim_end() == "--- /dev/null" {
                new_file = true;
            }
            paths.read(line, diff_index);
            covered = !new_file && paths.covered();
            if covered {
                marked = false;
                // Git puts the enclosing function's line after a hunk's
                // range (`@@ -1,3 +1,4 @@ fn price(...)`): source text that
                // may be the vendor's or hold a secret, so only the range stays,
                // and the context counts as a line of code taken out: an answer
                // whose only change is that is still cut, not sent as it was.
                let range = hunk_range(line);
                if range.len() < line.len() {
                    removed.code_lines += 1;
                }
                out.push(range.to_owned());
            } else {
                removed.code_lines += 1;
                cut(&mut out, &mut marked, CODE_MARKER);
            }
            continue;
        }
        if in_hunk {
            if in_range || (is_hunk_line(line) && !line.is_empty()) {
                if let Some((old, new)) = left.as_mut() {
                    count_hunk_line(line, old, new);
                }
                match diff_index.filter(|_| covered) {
                    Some(i) if !vendor_holds(i, line.get(1..).unwrap_or("")) => {
                        // A long stack trace stays cut in the company's own
                        // lines too: the first three frames, then the marker.
                        if is_trace_line(line.get(1..).unwrap_or("").trim()) {
                            trace_run += 1;
                            if trace_run == 4 {
                                out.push(TRACE_MARKER.to_owned());
                            }
                            if trace_run >= 4 {
                                removed.trace_lines += 1;
                                continue;
                            }
                        } else {
                            trace_run = 0;
                        }
                        marked = false;
                        let (masked, secrets) = mask_secrets(line);
                        removed.secrets += secrets;
                        out.push(masked);
                    }
                    Some(_) => {
                        trace_run = 0;
                        removed.code_lines += 1;
                        removed.vendor_lines += 1;
                        cut(&mut out, &mut marked, VENDOR_MARKER);
                    }
                    None => {
                        trace_run = 0;
                        removed.code_lines += 1;
                    }
                }
                continue;
            }
            in_hunk = false;
            covered = false;
        }
        if is_trace_line(t) {
            trace_run += 1;
            if trace_run == 4 {
                out.push(TRACE_MARKER.to_owned());
            }
            if trace_run >= 4 {
                removed.trace_lines += 1;
                continue;
            }
        } else {
            trace_run = 0;
        }
        if yaml[at] || is_code_like(t) || without_line_number(t).is_some_and(is_code_like) {
            removed.code_lines += 1;
            cut(&mut out, &mut marked, CODE_MARKER);
            continue;
        }
        if index.is_some_and(|i| vendor_holds(i, line)) {
            removed.code_lines += 1;
            removed.vendor_lines += 1;
            cut(&mut out, &mut marked, VENDOR_MARKER);
            continue;
        }
        marked = false;
        let (masked, secrets) = mask_secrets(line);
        removed.secrets += secrets;
        // The vendor's quotes first, so they are marked as the vendor's; the
        // all-code rule then takes any other quote that reads as code.
        let (masked, vendor_quotes) = match index {
            Some(i) => clean_inline_vendor(&masked, i),
            None => (masked, 0),
        };
        removed.code_lines += vendor_quotes;
        removed.vendor_lines += vendor_quotes;
        let (masked, quotes) = clean_inline(&masked);
        removed.code_lines += quotes;
        out.push(masked);
    }
    let mut cleaned = out.join("\n");
    if text.ends_with('\n') && !cleaned.is_empty() {
        cleaned.push('\n');
    }
    if removed.any() {
        (cleaned, removed)
    } else {
        (text.to_owned(), removed)
    }
}

/// Whether a diff in `text` touches the vendor's code: a removed or
/// unchanged line of a hunk is one the index holds.
fn touches_vendor(text: &str, index: &dyn VendorLines) -> bool {
    let mut in_hunk = false;
    let mut left: Option<(usize, usize)> = None;
    for line in text.lines() {
        let in_range = left.is_some_and(|(old, new)| old > 0 || new > 0);
        if in_range && is_hunk_line(line) {
            // Inside a hunk's range every line is content, header-like or not.
            if let Some((old, new)) = left.as_mut() {
                count_hunk_line(line, old, new);
            }
            if (line.starts_with('-') || line.starts_with(' '))
                && vendor_holds(index, line.get(1..).unwrap_or(""))
            {
                return true;
            }
        } else if in_range {
            left = None;
            in_hunk = false;
        } else if is_diff_header(line) {
            in_hunk = true;
            left = hunk_counts(line);
            let context = &line[hunk_range(line).len()..];
            if !context.trim().is_empty() && vendor_holds(index, context) {
                return true;
            }
        } else if in_hunk && (line.starts_with('-') || line.starts_with(' ')) {
            if vendor_holds(index, line.get(1..).unwrap_or("")) {
                return true;
            }
        } else if in_hunk
            && !(line.starts_with('+') || line.starts_with('\\') || is_diff_meta(line))
        {
            in_hunk = false;
        }
    }
    false
}

/// A hunk header's range (`@@ -1,3 +1,4 @@`) without the function context
/// git may put after it; any other line as it is.
fn hunk_range(line: &str) -> &str {
    if line.starts_with("@@ ") {
        line.find(" @@ ").map_or(line, |at| &line[..at + 3])
    } else {
        line
    }
}

/// A git diff's extended header line, between `diff --git` and the hunk.
fn is_diff_meta(line: &str) -> bool {
    [
        "index ",
        "new file mode ",
        "deleted file mode ",
        "old mode ",
        "new mode ",
        "similarity index ",
        "dissimilarity index ",
        "rename from ",
        "rename to ",
        "copy from ",
        "copy to ",
        "Binary files ",
    ]
    .iter()
    .any(|start| line.starts_with(start))
}

/// The file a diff header names (`diff --git a/x b/y`: `y`; `+++ b/y`;
/// `--- a/x`), if it names one.
fn diff_paths(line: &str) -> (Option<&str>, Option<&str>) {
    if let Some(rest) = line.strip_prefix("diff --git ") {
        // Git quotes a name with a blank or an unusual character: "b/x y.md".
        if let Some((a, b)) = rest.rsplit_once(" \"b/") {
            let old = a.strip_prefix("\"a/").and_then(|a| a.strip_suffix('"'));
            return (old, b.strip_suffix('"').map(str::trim));
        }
        return match rest.rsplit_once(" b/") {
            Some((a, b)) => (a.strip_prefix("a/"), Some(b.trim())),
            None => (None, None),
        };
    }
    if let Some(quoted) = line.strip_prefix("+++ \"b/") {
        return (None, quoted.trim_end().strip_suffix('"'));
    }
    if let Some(quoted) = line.strip_prefix("--- \"a/") {
        return (quoted.trim_end().strip_suffix('"'), None);
    }
    if let Some(new) = line.strip_prefix("+++ b/") {
        return (None, Some(new.trim()));
    }
    if let Some(old) = line.strip_prefix("--- a/") {
        return (Some(old.trim()), None);
    }
    // Rename and copy lines name a path without a/ or b/, quoted as git
    // quotes one with a blank or an unusual character ("docs/my plan.md").
    if let Some(new) = line
        .strip_prefix("rename to ")
        .or_else(|| line.strip_prefix("copy to "))
    {
        return (None, Some(unquoted(new.trim())));
    }
    if let Some(old) = line
        .strip_prefix("rename from ")
        .or_else(|| line.strip_prefix("copy from "))
    {
        return (Some(unquoted(old.trim())), None);
    }
    (None, None)
}

/// A path without the quotes git puts around one with a blank or an unusual
/// character. Escapes inside are left as they are: such a name matches no
/// file the index reads, so its file goes whole.
fn unquoted(path: &str) -> &str {
    path.strip_prefix('"')
        .and_then(|p| p.strip_suffix('"'))
        .unwrap_or(path)
}

/// What a file's diff headers named so far.
#[derive(Default)]
struct DiffPaths {
    /// A path was named.
    seen: bool,
    /// Every path named is one the index reads.
    all_covered: bool,
    /// One was not.
    any_uncovered: bool,
    /// Still in the file's header lines, before its first hunk.
    in_header: bool,
}

impl DiffPaths {
    fn read(&mut self, line: &str, index: Option<&dyn VendorLines>) {
        let (old, new) = diff_paths(line);
        for path in [old, new].into_iter().flatten() {
            self.seen = true;
            if index.is_some_and(|i| i.covers(path)) {
                self.all_covered = true;
            } else {
                self.any_uncovered = true;
            }
        }
    }

    fn covered(&self) -> bool {
        self.seen && self.all_covered && !self.any_uncovered
    }
}

/// A hunk header's line counts, old and new (`@@ -3,7 +3,8 @@`: 7 and 8; a
/// count left out is 1).
fn hunk_counts(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ -")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let count = |range: &str| match range.split_once(',') {
        Some((_, n)) => n.parse::<usize>().ok(),
        None => range.parse::<usize>().ok().map(|_| 1),
    };
    Some((count(old)?, count(new)?))
}

/// A line a hunk can hold: context, removed, added, "no newline", or a
/// context line whose blank a copy took off.
fn is_hunk_line(line: &str) -> bool {
    line.is_empty()
        || line.starts_with(' ')
        || line.starts_with('-')
        || line.starts_with('+')
        || line.starts_with('\\')
}

/// Counts one of a hunk's lines against what its range has left.
fn count_hunk_line(line: &str, old: &mut usize, new: &mut usize) {
    if line.starts_with('-') {
        *old = old.saturating_sub(1);
    } else if line.starts_with('+') {
        *new = new.saturating_sub(1);
    } else if !line.starts_with('\\') {
        *old = old.saturating_sub(1);
        *new = new.saturating_sub(1);
    }
}

/// Whether `line` is one of the vendor's lines, as an answer may wrap it: a
/// read tool's line number, a list's or a quote's mark, backticks.
fn vendor_holds(index: &dyn VendorLines, line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return false;
    }
    let mut candidates = vec![t];
    if let Some(n) = without_line_number(t) {
        candidates.push(n);
    }
    for c in candidates.clone() {
        for mark in ["- ", "* ", "> ", "+ "] {
            if let Some(rest) = c.strip_prefix(mark) {
                candidates.push(rest.trim());
            }
        }
    }
    candidates
        .iter()
        .any(|c| index.holds(c) || index.holds(c.trim_matches('`').trim()))
}

/// Inline quotes of the vendor's code in a sentence are taken out; any other
/// quote stays.
fn clean_inline_vendor(line: &str, index: &dyn VendorLines) -> (String, usize) {
    static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").expect("QUOTE"));
    let mut count = 0;
    let out = QUOTE.replace_all(line, |c: &regex::Captures| {
        if index.holds(c[1].trim()) {
            count += 1;
            format!("`{VENDOR_MARKER}`")
        } else {
            c[0].to_owned()
        }
    });
    (out.into_owned(), count)
}

/// The line without the number a read tool puts in front of it
/// (`12: const LIMIT: usize = 20`, `12 | x`, `12\tx`), if it has one.
fn without_line_number(t: &str) -> Option<&str> {
    static NUMBERED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\d{1,6}(?:\s*[:|]\s|\t)(.+)$").expect("NUMBERED"));
    NUMBERED
        .captures(t)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim())
}

/// Inline quotes of code in a sentence (`` `items.sort((a, b) => a.date - b.date)` ``)
/// are taken out; a name in backticks (`` `priceWithTax` ``, a path) stays,
/// since the explanation needs it.
fn clean_inline(line: &str) -> (String, usize) {
    static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").expect("QUOTE"));
    let mut count = 0;
    let out = QUOTE.replace_all(line, |c: &regex::Captures| {
        let inner = c[1].trim();
        if inner != VENDOR_MARKER
            && inner.len() >= 12
            && inner.contains(' ')
            && (is_code_like(inner) || is_assignment(inner) || inner.contains("=>"))
        {
            count += 1;
            format!("`{CODE_MARKER}`")
        } else {
            c[0].to_owned()
        }
    });
    (out.into_owned(), count)
}

/// Which lines are part of a YAML block: two or more `key: value` lines in a
/// row, at least one nested (indented, or a key that opens a block). One
/// `Status: done` line in prose, or two side by side, is not a block.
fn yaml_runs(lines: &[&str]) -> Vec<bool> {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*(?:- )?[A-Za-z_][\w.-]*:(?:\s+\S.*)?$").expect("KEY"));
    let mut marks = vec![false; lines.len()];
    let mut start = 0;
    while start < lines.len() {
        let mut end = start;
        while end < lines.len() && KEY.is_match(lines[end]) {
            end += 1;
        }
        if end - start >= 2
            && lines[start..end]
                .iter()
                .any(|l| l.starts_with([' ', '\t']) || l.trim_end().ends_with(':'))
        {
            marks[start..end].iter_mut().for_each(|m| *m = true);
        }
        start = end.max(start + 1);
    }
    marks
}

/// `total = price * qty`, `x += 1`, `name := value`: an assignment, in any of
/// the common languages, and not a sentence.
fn is_assignment(t: &str) -> bool {
    static ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^[A-Za-z_][\w.\[\]]*(?:\s*,\s*[A-Za-z_]\w*)*\s*(?:=|\+=|-=|\*=|/=|:=|\|=)\s*[^=\s]",
        )
        .expect("ASSIGN")
    });
    ASSIGN.is_match(t) && !t.ends_with('.')
}

/// The marks of code a sentence rarely has (a `;` mid-line is prose's too, at
/// the end it is code's): operators, brackets, `::`, a call
/// written against its name (`read(b)`, not `the cache (see above)`), or a
/// line that opens a block with `:`.
fn has_code_marks(t: &str) -> bool {
    static CALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w\(").expect("CALL"));
    t.contains(['=', '{', '}', '[', ']', '<', '>', '*', '+'])
        || t.contains("::")
        || CALL.is_match(t)
        || t.ends_with([':', ';', '{'])
}

/// `import os`, `import numpy as np`, `from a.b import c, d`: Python's imports,
/// which carry none of code's marks.
fn is_python_import(t: &str) -> bool {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(?:import [\w.]+(?: as \w+)?(?:, [\w.]+(?: as \w+)?)*|from [\w.]+ import [\w*, ]+)$",
        )
        .expect("IMPORT")
    });
    IMPORT.is_match(t)
}

fn is_diff_header(line: &str) -> bool {
    line.starts_with("diff --git ")
        || line.starts_with("@@ ")
        || line.starts_with("+++ ")
        || line.starts_with("--- a/")
        || line.starts_with("--- \"a/")
        || line.starts_with("--- /dev/null")
}

/// A frame of a stack trace in the usual runtimes: JavaScript, Python, Java,
/// Rust, Go.
fn is_trace_line(t: &str) -> bool {
    (t.starts_with("at ")
        && (t.contains(".js:") || t.contains(".ts:") || t.contains(".java:") || t.contains("(<")))
        || (t.starts_with("File \"") && t.contains("\", line "))
        || (t.chars().next().is_some_and(|c| c.is_ascii_digit())
            && t.contains(": ")
            && t.contains("::"))
        || t.starts_with("at /")
        || (t.starts_with("goroutine ") && t.ends_with(':'))
}

/// Words that start a line of code in the common languages, followed by a
/// space or a bracket.
const CODE_STARTS: &[&str] = &[
    "fn ",
    "pub fn",
    "pub struct",
    "pub enum",
    "impl ",
    "use ",
    "let ",
    "const ",
    "var ",
    "function ",
    "function(",
    "def ",
    "class ",
    "import ",
    "from ",
    "export ",
    "return ",
    "return;",
    "if (",
    "if(",
    "for (",
    "for(",
    "while (",
    "switch (",
    "case ",
    "#include",
    "#define",
    "package ",
    "public ",
    "private ",
    "protected ",
    "static ",
    "async ",
    "await ",
    "struct ",
    "interface ",
    "type ",
    "module.exports",
    "require(",
    "SELECT ",
    "INSERT ",
    "UPDATE ",
    "DELETE FROM",
    "CREATE TABLE",
    "elif ",
    "if ",
    "for ",
    "while ",
    "with ",
    "else:",
    "try:",
    "except ",
    "catch (",
    "} else",
    "#!/",
];

/// Whether a line reads as code rather than prose: it starts the way code
/// starts, ends the way a statement or block ends, is only brackets, or is
/// dense with code's symbols. Short lines and lines of a sentence pass.
fn is_code_like(t: &str) -> bool {
    if t.is_empty() {
        return false;
    }
    if t.chars().all(|c| "{}[]();,".contains(c)) {
        return true;
    }
    if t.len() < 6 {
        return false;
    }
    // A list item is code only when its text is ("- let a = read(b)"); a
    // list of prose ("- use the cache", "- import the data once") is prose.
    if let Some(body) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
        let body = body.trim();
        return body.ends_with(';')
            || body.ends_with('{')
            || is_assignment(body)
            || is_python_import(body)
            || (CODE_STARTS.iter().any(|start| body.starts_with(start)) && has_code_marks(body));
    }
    if is_assignment(t) || is_python_import(t) {
        return true;
    }
    if let Some(start) = CODE_STARTS.iter().find(|start| t.starts_with(**start)) {
        // "Use the cache." or "From here..." is a sentence; code rarely ends
        // on a full stop. A line starting with a plain word ("use", "from",
        // "return") is code only with code's marks: a wrapped line of prose
        // can start with the same word.
        if t.ends_with('.') && !t.ends_with("...") {
            return false;
        }
        return !start.starts_with(|c: char| c.is_ascii_lowercase()) || has_code_marks(t);
    }
    if t.ends_with(';')
        || t.ends_with('{')
        || t.ends_with("};")
        || t.ends_with("});")
        || t.ends_with(");")
    {
        return true;
    }
    if t.starts_with("//") || t.starts_with("/*") || t.starts_with("*/") {
        return true;
    }
    let symbols = t.chars().filter(|c| "{}[]();=<>&|!".contains(*c)).count();
    let words = t.split_whitespace().count();
    symbols >= 4 && symbols * 6 >= words.max(1) * 2 && !t.ends_with('.')
}

/// Whether a field's name says it holds a secret.
fn secret_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    SECRET_NAMES.iter().any(|s| n.contains(s)) && !n.ends_with("_keys") && !n.ends_with("_count")
}

const SECRET_NAMES: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "access_key",
    "private_key",
];

/// Masks values that look like secrets: assignments to a secret-sounding
/// name, private keys, and the token formats of the common providers.
fn mask_secrets(line: &str) -> (String, usize) {
    let lower = line.to_ascii_lowercase();
    if lower.contains("-----begin") && lower.contains("private key") {
        return (SECRET_MARKER.to_owned(), 1);
    }
    let mut count = 0;
    let mut out = line.to_owned();
    for name in SECRET_NAMES {
        // Every place the name appears: the first may be part of another
        // word (`tokens`) or a second assignment may follow on the line.
        for (at, _) in lower.match_indices(name) {
            let rest = &line[at + name.len()..];
            let Some(sep) = rest.find(['=', ':']) else {
                continue;
            };
            if rest[..sep]
                .trim_matches(|c: char| c == '"' || c == '\'' || c == '_' || c.is_whitespace())
                .len()
                > 12
            {
                continue;
            }
            let value = rest[sep + 1..]
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c| c == '"' || c == '\'' || c == ',');
            if value.len() >= 8 && value != SECRET_MARKER {
                out = out.replacen(value, SECRET_MARKER, 1);
                count += 1;
            }
        }
    }
    for prefix in [
        "ghp_",
        "gho_",
        "github_pat_",
        "glpat-",
        "sk-",
        "xoxb-",
        "AKIA",
    ] {
        let mut from = 0;
        while let Some(found) = out[from..].find(prefix) {
            let at = from + found;
            let token = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
            let end = out[at..]
                .find(|c: char| !token(c))
                .map_or(out.len(), |e| at + e);
            // Only at the start of a word ("task-management" holds "sk-"), and
            // long enough to be a key; a short match does not end the search.
            let starts_word = !out[..at].chars().next_back().is_some_and(token);
            if !starts_word || end - at < prefix.len() + 12 {
                from = at + prefix.len();
                continue;
            }
            out.replace_range(at..end, SECRET_MARKER);
            from = at + SECRET_MARKER.len();
            count += 1;
        }
    }
    (out, count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_fenced_block_goes_and_the_explanation_stays() {
        let text = "The parser reads one token at a time.\n\n```rust\nfn parse(t: &str) -> Ast {\n    todo!()\n}\n```\n\nIt fails on an empty input.";
        let (cleaned, removed) = clean_text(text);
        assert!(cleaned.contains("The parser reads one token at a time."));
        assert!(cleaned.contains("It fails on an empty input."));
        assert!(cleaned.contains(CODE_MARKER));
        assert!(!cleaned.contains("fn parse"));
        assert_eq!(removed.code_lines, 5);
    }

    #[test]
    fn a_diff_goes_whole() {
        let text = "Here is the change:\ndiff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n-let a = 1;\n+let a = 2;\n context\nThat bumps the value.";
        let (cleaned, removed) = clean_text(text);
        assert_eq!(
            cleaned,
            format!("Here is the change:\n{CODE_MARKER}\nThat bumps the value.")
        );
        assert_eq!(removed.code_lines, 7);
    }

    #[test]
    fn code_without_a_fence_goes_line_by_line_and_prose_stays() {
        let text = "Line 3 sets the limit:\nconst LIMIT: usize = 20;\nif (count > LIMIT) {\n  return false;\n}\nSo a long list is cut. Use the cache.\nThe function returns early (see above).";
        let (cleaned, removed) = clean_text(text);
        assert_eq!(
            cleaned,
            format!(
                "Line 3 sets the limit:\n{CODE_MARKER}\nSo a long list is cut. Use the cache.\nThe function returns early (see above)."
            )
        );
        assert_eq!(removed.code_lines, 4);
    }

    #[test]
    fn prose_lists_and_plain_answers_pass_unchanged() {
        for text in [
            "The build passed: 42 tests, 0 failures.",
            "- use the cache for repeated reads\n- import the data once",
            "Return the user's id (a UUID) from the session.",
            "From here, the request goes to the gateway.",
            "Tests: 3 failed in auth_test.go.",
        ] {
            let (cleaned, removed) = clean_text(text);
            assert_eq!(cleaned, text, "{text}");
            assert!(!removed.any(), "{text}");
        }
    }

    #[test]
    fn secrets_are_masked_where_they_sit() {
        let (cleaned, removed) = clean_text(
            "The deploy uses password = hunter2-very-long and the GitHub token ghp_abcdefghijklmnopqrstuvwxyz0123456789 today",
        );
        assert!(!cleaned.contains("hunter2"));
        assert!(!cleaned.contains("ghp_abc"));
        assert_eq!(removed.secrets, 2);
        let (key, _) = clean_text("-----BEGIN RSA PRIVATE KEY-----");
        assert_eq!(key, SECRET_MARKER);
    }

    #[test]
    fn a_field_named_for_a_secret_is_masked_whole() {
        let (cleaned, removed) =
            clean(&json!({"name": "db", "password": "hunter2-very-long", "token_count": 3}));
        assert_eq!(cleaned["password"], SECRET_MARKER);
        assert_eq!(cleaned["name"], "db");
        assert_eq!(cleaned["token_count"], 3);
        assert_eq!(removed.secrets, 1);
    }

    #[test]
    fn a_long_stack_trace_keeps_its_first_frames() {
        let frames: Vec<String> = (0..10)
            .map(|i| format!("    at handler{i} (/srv/app/src/h{i}.js:10:5)"))
            .collect();
        let text = format!(
            "TypeError: x is undefined\n{}\nThe request failed.",
            frames.join("\n")
        );
        let (cleaned, removed) = clean_text(&text);
        assert!(cleaned.contains("handler0") && cleaned.contains("handler2"));
        assert!(!cleaned.contains("handler3") && !cleaned.contains("handler9"));
        assert!(cleaned.contains(TRACE_MARKER));
        assert_eq!(removed.trace_lines, 7);
    }

    #[test]
    fn a_json_answer_keeps_its_shape_and_only_its_text_is_cleaned() {
        let answer = json!({
            "thread_id": "t1",
            "status": "done",
            "answer": "It sorts by date.\n```ts\nitems.sort((a, b) => a.date - b.date);\n```",
            "files": ["src/a.ts", "src/b.ts"],
            "count": 2,
        });
        let (cleaned, removed) = clean(&answer);
        assert_eq!(cleaned["thread_id"], "t1");
        assert_eq!(cleaned["files"], json!(["src/a.ts", "src/b.ts"]));
        assert_eq!(cleaned["count"], 2);
        assert_eq!(
            cleaned["answer"],
            format!("It sorts by date.\n{CODE_MARKER}")
        );
        assert_eq!(removed.code_lines, 3);
    }

    #[test]
    fn a_whole_file_leaves_nothing_but_the_marker() {
        let file: String = (0..228)
            .map(|i| format!("const v{i} = compute({i});\n"))
            .collect();
        let (cleaned, removed) = clean_text(&file);
        assert_eq!(cleaned.trim(), CODE_MARKER);
        assert_eq!(removed.code_lines, 228);
    }

    #[test]
    fn the_note_says_what_went_and_what_to_do() {
        let n = note(&Removed {
            code_lines: 3,
            secrets: 1,
            ..Removed::default()
        });
        assert!(
            n.starts_with("Glasshouse removed 3 lines of source code, 1 secret from this answer")
        );
        assert!(n.contains("Glasshouse IDE"));
    }

    #[test]
    fn the_mode_is_read_from_its_word_and_enforce_when_unknown() {
        assert_eq!(Mode::parse("off"), Mode::Off);
        assert_eq!(Mode::parse(" Enforce "), Mode::Enforce);
        assert_eq!(Mode::parse("count"), Mode::Count);
        assert_eq!(Mode::parse("enfroce"), Mode::Enforce);
        assert_eq!(Mode::parse(""), Mode::Enforce);
    }

    #[test]
    fn code_in_the_shapes_an_agent_can_ask_for_goes() {
        for (text, gone) in [
            (
                "The total is computed here:\n    total = price * qty\n    return total",
                "price * qty",
            ),
            ("Line 12 reads:\n12: const LIMIT: usize = 20", "LIMIT"),
            ("12 | let a = read(b);", "read(b)"),
            ("Steps:\n- let a = read(b)\n- a.close()", "read(b)"),
            (
                "It does `items.sort((a, b) => a.date - b.date)` first.",
                "a.date",
            ),
            ("It sets `const LIMIT: usize = 20` at the top.", "LIMIT"),
            (
                "The config is:\nserver:\n  port: 8080\n  host: internal.example\n",
                "8080",
            ),
            (
                "import numpy as np\nfrom app.billing import tax, total",
                "numpy",
            ),
            ("def handler(event):\n    if event.kind > 3:", "handler"),
        ] {
            let (cleaned, removed) = clean_text(text);
            assert!(!cleaned.contains(gone), "{text:?} -> {cleaned:?}");
            assert!(removed.code_lines > 0, "{text:?}");
        }
    }

    #[test]
    fn prose_that_only_looks_like_code_passes() {
        for text in [
            "The plan is in task-management-redesign.md.",
            "The request goes through the gateway, and\nfrom there to the session; we\nuse the cache for the second read",
            "Status: done\nResult: passed",
            "The function `priceWithTax` lives in `src/billing/tax.ts`.",
            "Explain the repository layout and list the main modules.",
            "if the build fails, open the log",
        ] {
            let (cleaned, removed) = clean_text(text);
            assert_eq!(cleaned, text, "{text:?}");
            assert!(!removed.any(), "{text:?}");
        }
    }

    #[test]
    fn a_private_key_goes_whole_and_a_key_after_a_short_match_is_found() {
        let text = "The key is:\n-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA1234567890abcdef\nqwertyuiopasdfghjkl\n-----END RSA PRIVATE KEY-----\nKeep it safe.";
        let (cleaned, removed) = clean_text(text);
        assert_eq!(
            cleaned,
            format!("The key is:\n{SECRET_MARKER}\nKeep it safe.")
        );
        assert_eq!(removed.secrets, 1);
        let (cleaned, removed) =
            clean_text("The risk-based check uses sk-abcdefghijklmnopqrstuvwx today");
        assert!(!cleaned.contains("sk-abc"), "{cleaned}");
        assert!(cleaned.contains("risk-based"), "{cleaned}");
        assert_eq!(removed.secrets, 1);
    }

    /// A project's index, as the delivery kit's would answer: the vendor's
    /// lines, whitespace aside, read from `.rs` files only.
    struct Vendor(Vec<&'static str>);

    impl VendorLines for Vendor {
        fn holds(&self, line: &str) -> bool {
            self.0.iter().any(|l| l.trim() == line.trim())
        }
        fn covers(&self, path: &str) -> bool {
            path.ends_with(".rs")
        }
    }

    fn vendor() -> Vendor {
        Vendor(vec![
            "fn price_with_tax(net: u64) -> u64 {",
            "net * 119 / 100",
            "let licence = verify_signature(&key, &blob)?;",
            "-- \"a/src/vendor_rates.rs\"",
        ])
    }

    /// A pull request of the company's own: a change to one of its files,
    /// with a copied vendor line in it.
    const COMPANY_DIFF: &str = "diff --git a/src/discount.rs b/src/discount.rs\nindex 1a2b3c4..5d6e7f8 100644\n--- a/src/discount.rs\n+++ b/src/discount.rs\n@@ -1,3 +1,4 @@\n fn our_discount(p: u64) -> u64 {\n+    let licence = verify_signature(&key, &blob)?;\n     p * 9 / 10\n }";

    /// A brand-new file: whose code it is cannot be told from the diff.
    const NEW_FILE_DIFF: &str = "diff --git a/src/rates.rs b/src/rates.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/rates.rs\n@@ -0,0 +1,3 @@\n+fn regional_rate(region: &str) -> u64 {\n+    lookup_rate_table(region).unwrap_or(19)\n+}";

    #[test]
    fn with_an_index_a_companys_diff_keeps_its_code_and_the_vendors_lines_go() {
        let (cleaned, removed) = clean_text_with(COMPANY_DIFF, Some(&vendor()));
        assert_eq!(
            cleaned,
            format!(
                "diff --git a/src/discount.rs b/src/discount.rs\nindex 1a2b3c4..5d6e7f8 100644\n--- a/src/discount.rs\n+++ b/src/discount.rs\n@@ -1,3 +1,4 @@\n fn our_discount(p: u64) -> u64 {{\n{VENDOR_MARKER}\n     p * 9 / 10\n }}"
            )
        );
        assert_eq!(removed.code_lines, 1, "the vendor's line only");
        assert!(!removed.all_code_fallback);
    }

    #[test]
    fn with_an_index_a_brand_new_file_in_a_diff_goes_whole() {
        let text = format!("{NEW_FILE_DIFF}\n{COMPANY_DIFF}");
        let (cleaned, _) = clean_text_with(&text, Some(&vendor()));
        assert!(
            !cleaned.contains("regional_rate") && !cleaned.contains("lookup_rate_table"),
            "the new file goes: {cleaned}"
        );
        assert!(
            cleaned.contains(" fn our_discount(p: u64) -> u64 {"),
            "the next file, a changed one, is held to the index again: {cleaned}"
        );
        // A plain unified diff, without git's header.
        let plain = "--- /dev/null\n+++ b/src/rates.rs\n@@ -0,0 +1,3 @@\n+fn regional_rate(region: &str) -> u64 {\n+    lookup_rate_table(region).unwrap_or(19)\n+}";
        let (cleaned, _) = clean_text_with(plain, Some(&vendor()));
        assert!(!cleaned.contains("regional_rate"), "{cleaned}");
    }

    #[test]
    fn a_diff_that_touches_the_vendors_code_goes_whole_new_lines_and_all() {
        // A pull request that updates the vendor's code: its new lines are not
        // in the index yet, and its unchanged lines are.
        let text = "diff --git a/src/tax.rs b/src/tax.rs\n--- a/src/tax.rs\n+++ b/src/tax.rs\n@@ -1,3 +1,4 @@\n fn price_with_tax(net: u64) -> u64 {\n-    net * 119 / 100\n+    let rate = vendor_rate_for(region);\n+    net * rate / 100\n }";
        let (cleaned, removed) = clean_text_with(text, Some(&vendor()));
        assert_eq!(cleaned, CODE_MARKER);
        assert!(removed.all_code_fallback);
        let both = format!("{COMPANY_DIFF}\n{text}");
        let (cleaned, _) = clean_text_with(&both, Some(&vendor()));
        assert!(
            !cleaned.contains("our_discount") && !cleaned.contains("vendor_rate_for"),
            "every diff in the text goes: {cleaned}"
        );
    }

    #[test]
    fn with_an_index_a_document_or_configuration_in_a_diff_still_goes_whole() {
        let text = format!(
            "diff --git a/docs/pricing.md b/docs/pricing.md\n--- a/docs/pricing.md\n+++ b/docs/pricing.md\n@@ -1 +1 @@\n-Tax is 19 percent of the net price.\n+Tax is 20 percent of the net price, by region.\ndiff --git a/deploy/values.yaml b/deploy/values.yaml\n--- a/deploy/values.yaml\n+++ b/deploy/values.yaml\n@@ -1 +1 @@\n-  taxRate: 19\n+  taxRate: 20\n{COMPANY_DIFF}"
        );
        let (cleaned, _) = clean_text_with(&text, Some(&vendor()));
        assert!(
            !cleaned.contains("percent") && !cleaned.contains("taxRate"),
            "{cleaned}"
        );
        assert!(
            cleaned.contains(" fn our_discount(p: u64) -> u64 {"),
            "the code file is held to the index: {cleaned}"
        );
    }

    #[test]
    fn with_an_index_outside_a_diff_every_code_line_still_goes_and_the_vendors_lines_too() {
        let text = "Ours:\n```rust\nfn our_discount(p: u64) -> u64 {\n    p * 9 / 10\n}\n```\n> fn price_with_tax(net: u64) -> u64 {\nIt checks with `let licence = verify_signature(&key, &blob)?;` first.";
        let (cleaned, removed) = clean_text_with(text, Some(&vendor()));
        assert!(
            !cleaned.contains("our_discount"),
            "a fenced block goes as without an index: {cleaned}"
        );
        assert!(
            !cleaned.contains("price_with_tax") && !cleaned.contains("verify_signature"),
            "{cleaned}"
        );
        assert!(
            cleaned.contains(&format!("It checks with `{VENDOR_MARKER}` first.")),
            "{cleaned}"
        );
        assert!(removed.code_lines >= 7, "{removed:?}");
    }

    #[test]
    fn with_an_index_secrets_and_traces_still_go() {
        let text = "diff --git a/src/setup.rs b/src/setup.rs\n--- a/src/setup.rs\n+++ b/src/setup.rs\n@@ -1,2 +1,3 @@\n fn our_setup() {\n+    let api_key = \"abcd1234efgh5678\";\n }";
        let (cleaned, removed) = clean_text_with(text, Some(&vendor()));
        assert!(!cleaned.contains("abcd1234efgh5678"), "{cleaned}");
        assert!(cleaned.contains(" fn our_setup() {"), "{cleaned}");
        assert_eq!(removed.secrets, 1);
        let trace = "at a (/x/a.js:1:1)\nat b (/x/b.js:2:2)\nat c (/x/c.js:3:3)\nat d (/x/d.js:4:4)\nat e (/x/e.js:5:5)";
        let (cleaned, removed) = clean_text_with(trace, Some(&vendor()));
        assert!(cleaned.contains(TRACE_MARKER), "{cleaned}");
        assert_eq!(removed.trace_lines, 2);
    }

    #[test]
    fn without_an_index_every_code_line_goes_as_before() {
        let text = "```rust\nfn our_discount(p: u64) -> u64 {\n    p * 9 / 10\n}\n```";
        assert_eq!(clean_text_with(text, None), clean_text(text));
        assert!(clean_text(text).0.contains(CODE_MARKER));
        let answer = json!({"content": text});
        assert_eq!(clean_with(&answer, None), clean(&answer));
    }

    #[test]
    fn the_note_says_whose_code_it_was_when_the_index_told() {
        let removed = Removed {
            code_lines: 2,
            vendor_lines: 2,
            ..Removed::default()
        };
        assert!(
            note_for(&removed, Rule::VendorIndex).contains("2 lines of the vendor's source code")
        );
        assert!(note(&removed).contains("2 lines of source code"));
        // The company's code went too (a fence, a code-like line): no owner named.
        let mixed = Removed {
            code_lines: 5,
            vendor_lines: 2,
            ..Removed::default()
        };
        assert!(note_for(&mixed, Rule::VendorIndex).contains("5 lines of source code"));
    }

    #[test]
    fn a_hunk_header_keeps_its_range_and_not_the_function_after_it() {
        let text = "diff --git a/src/discount.rs b/src/discount.rs\n--- a/src/discount.rs\n+++ b/src/discount.rs\n@@ -11,3 +11,4 @@ fn our_discount(p: u64) -> u64 {\n     let base = p * 9 / 10;\n+    let floor = base.max(100);\n     base\n";
        let (cleaned, _) = clean_text_with(text, Some(&vendor()));
        assert!(cleaned.contains("@@ -11,3 +11,4 @@\n"), "{cleaned}");
        assert!(!cleaned.contains("@@ fn"), "{cleaned}");
        assert!(
            cleaned.contains("+    let floor = base.max(100);"),
            "{cleaned}"
        );
        // The vendor's function named only in the header: the diff is the vendor's.
        let vendor_context = text.replace(
            "@@ -11,3 +11,4 @@ fn our_discount(p: u64) -> u64 {",
            "@@ -11,3 +11,4 @@ fn price_with_tax(net: u64) -> u64 {",
        );
        let (cleaned, removed) = clean_text_with(&vendor_context, Some(&vendor()));
        assert!(removed.all_code_fallback);
        assert!(
            !cleaned.contains("price_with_tax") && !cleaned.contains("base.max"),
            "{cleaned}"
        );
    }

    /// A document's diff: not a file the index reads, so it goes whole.
    const DOCUMENT_DIFF: &str = "diff --git a/docs/plan.md b/docs/plan.md\n--- a/docs/plan.md\n+++ b/docs/plan.md\n@@ -1,3 +1,3 @@\n ```\n-The old pricing plan, as the vendor wrote it.\n+The new pricing plan, as the vendor wrote it.\n ```";

    #[test]
    fn a_private_key_in_a_hunk_uses_up_its_lines_so_the_next_hunk_is_still_read_as_one() {
        // The vendor's code (a context line the index holds): every diff goes
        // whole. The first hunk's three new lines are a key; once they are
        // taken out it has none left, so the second hunk is read as a hunk and
        // goes too, not as plain text that reads as prose.
        let keyed = "diff --git a/src/rates.rs b/src/rates.rs\n--- a/src/rates.rs\n+++ b/src/rates.rs\n@@ -1,1 +1,4 @@\n     net * 119 / 100\n+-----BEGIN RSA PRIVATE KEY-----\n+MIIBOgIBAAJBAKj34GkxFhD90vcNLYLInFEX6Ppy1tPf9Cnzj4p4WGeKLs1Pt8Qu\n+-----END RSA PRIVATE KEY-----\n@@ -10,1 +13,2 @@\n Regional rates apply after the first year\n+Rates for the north follow the vendor table";
        let (cleaned, removed) = clean_text_with(keyed, Some(&vendor()));
        assert!(removed.all_code_fallback);
        assert!(!cleaned.contains("Regional rates"), "{cleaned}");
        assert!(!cleaned.contains("vendor table"), "{cleaned}");
        assert!(!cleaned.contains("MIIBOg"), "{cleaned}");
        assert_eq!(removed.secrets, 1);
    }

    #[test]
    fn a_key_with_no_end_in_a_hunk_ends_with_the_hunk_so_the_next_files_headers_are_read() {
        // The company's code: the hunk's last line begins a key and has no END.
        let keyed = "diff --git a/src/keys.rs b/src/keys.rs\n--- a/src/keys.rs\n+++ b/src/keys.rs\n@@ -1,1 +1,2 @@\n fn our_discount(p: u64) -> u64 {\n+-----BEGIN RSA PRIVATE KEY-----";
        // A document after it, whose first line reads as the key's END.
        let document = "diff --git a/docs/plan.md b/docs/plan.md\n--- a/docs/plan.md\n+++ b/docs/plan.md\n@@ -1,2 +1,2 @@\n -----END RSA PRIVATE KEY-----\n-The old pricing plan, as the vendor wrote it.\n+The new pricing plan, as the vendor wrote it.";
        let (cleaned, removed) = clean_text_with(&format!("{keyed}\n{document}"), Some(&vendor()));
        assert!(!cleaned.contains("pricing plan"), "{cleaned}");
        assert!(
            cleaned.contains(" fn our_discount(p: u64) -> u64 {"),
            "{cleaned}"
        );
        assert_eq!(removed.secrets, 1);
    }

    #[test]
    fn a_key_whose_body_goes_on_in_the_next_hunk_of_the_same_file_stays_out_to_its_end() {
        // The company's code: a long key changed near both ends, so its BEGIN
        // is in the first hunk and the rest of its body in the second.
        let keyed = "diff --git a/src/keys.rs b/src/keys.rs\n--- a/src/keys.rs\n+++ b/src/keys.rs\n@@ -1,1 +1,2 @@\n fn our_discount(p: u64) -> u64 {\n+-----BEGIN RSA PRIVATE KEY-----\n@@ -40,2 +41,3 @@\n MIIBOgIBAAJBAKj34GkxFhD90vcNLYLInFEX6Ppy1tPf9Cnzj4p4WGeKLs1Pt8Qu\n+KUpRKfFLfRYC9AIKjbJTWit+CqvjWYzvQwECAwEAAQJAIJLixBy2qpFoS4DSmoEm\n -----END RSA PRIVATE KEY-----\n@@ -60,1 +62,2 @@\n fn our_total() -> u64 {\n+    let total = our_sum();";
        let (cleaned, removed) = clean_text_with(keyed, Some(&vendor()));
        assert!(!cleaned.contains("MIIBOg"), "{cleaned}");
        assert!(!cleaned.contains("KUpRKf"), "{cleaned}");
        assert!(
            cleaned.contains(" fn our_discount(p: u64) -> u64 {"),
            "{cleaned}"
        );
        // After END, the file's next hunk is read as it was.
        assert!(cleaned.contains("+    let total = our_sum();"), "{cleaned}");
        assert_eq!(removed.secrets, 1);
    }

    #[test]
    fn a_long_stack_trace_in_the_companys_own_diff_lines_is_still_cut() {
        let traced = "diff --git a/src/fixtures.rs b/src/fixtures.rs\n--- a/src/fixtures.rs\n+++ b/src/fixtures.rs\n@@ -1,1 +1,6 @@\n const OUR_TRACE: &str = r#\"\n+at a (/x/a.js:1:1)\n+at b (/x/b.js:2:2)\n+at c (/x/c.js:3:3)\n+at d (/x/d.js:4:4)\n+at e (/x/e.js:5:5)";
        let (cleaned, removed) = clean_text_with(traced, Some(&vendor()));
        assert!(cleaned.contains("+at c (/x/c.js:3:3)"), "{cleaned}");
        assert!(cleaned.contains(TRACE_MARKER), "{cleaned}");
        assert!(!cleaned.contains("/x/d.js"), "{cleaned}");
        assert!(!cleaned.contains("/x/e.js"), "{cleaned}");
        assert_eq!(removed.trace_lines, 2);
    }

    #[test]
    fn a_fence_line_in_a_hunk_is_a_line_of_the_diff_and_opens_no_code_block() {
        // A context line of the company's file that reads as a fence.
        let fenced = "diff --git a/src/doc.rs b/src/doc.rs\n--- a/src/doc.rs\n+++ b/src/doc.rs\n@@ -1,2 +1,3 @@\n const EXAMPLE: &str = r#\"\n ```\n+let total = our_total();";
        let (cleaned, _) = clean_text_with(&format!("{fenced}\n{DOCUMENT_DIFF}"), Some(&vendor()));
        assert!(!cleaned.contains("pricing plan"), "{cleaned}");
        assert!(cleaned.contains("+let total = our_total();"), "{cleaned}");
    }

    #[test]
    fn a_rename_whose_names_git_quotes_is_held_to_the_index_when_both_are_code() {
        let renamed = "diff --git \"a/src/old rates.rs\" \"b/src/new rates.rs\"\nsimilarity index 90%\nrename from \"src/old rates.rs\"\nrename to \"src/new rates.rs\"\n--- \"a/src/old rates.rs\"\n+++ \"b/src/new rates.rs\"\n@@ -1,2 +1,2 @@\n fn our_rate() -> u64 {\n-    7\n+    8";
        let (cleaned, _) = clean_text_with(renamed, Some(&vendor()));
        assert!(
            cleaned.contains("+    8"),
            "the company's own code stays: {cleaned}"
        );
        // Renamed from a document: not both code, so it goes whole.
        let from_document = renamed.replace("old rates.rs", "old rates.md");
        let (cleaned, _) = clean_text_with(&from_document, Some(&vendor()));
        assert!(!cleaned.contains("+    8"), "{cleaned}");
    }

    #[test]
    fn a_file_whose_name_git_quotes_does_not_inherit_the_last_files_cover() {
        let quoted = "diff --git \"a/docs/my plan.md\" \"b/docs/my plan.md\"\n--- \"a/docs/my plan.md\"\n+++ \"b/docs/my plan.md\"\n@@ -1 +1 @@\n-The old pricing plan, as the vendor wrote it.\n+The new pricing plan, as the vendor wrote it.";
        let (cleaned, _) = clean_text_with(&format!("{COMPANY_DIFF}\n{quoted}"), Some(&vendor()));
        assert!(!cleaned.contains("pricing plan"), "{cleaned}");
        assert!(
            cleaned.contains(" fn our_discount(p: u64) -> u64 {"),
            "the code file before it is still held to the index: {cleaned}"
        );
        // A quoted code file's name is read, so it is held to the index too.
        let code = COMPANY_DIFF
            .replace(
                "a/src/discount.rs b/src/discount.rs",
                "\"a/src/our discount.rs\" \"b/src/our discount.rs\"",
            )
            .replace("--- a/src/discount.rs", "--- \"a/src/our discount.rs\"")
            .replace("+++ b/src/discount.rs", "+++ \"b/src/our discount.rs\"");
        let (cleaned, _) = clean_text_with(&code, Some(&vendor()));
        assert!(
            cleaned.contains(" fn our_discount(p: u64) -> u64 {"),
            "{cleaned}"
        );
    }

    #[test]
    fn a_renamed_file_is_held_to_the_index_only_when_both_its_names_are_code() {
        let renamed = "diff --git a/docs/rates.md b/src/rates.rs\nsimilarity index 80%\nrename from docs/rates.md\nrename to src/rates.rs\n--- a/docs/rates.md\n+++ b/src/rates.rs\n@@ -1,2 +1,2 @@\n Rates are set by region, as the vendor wrote them.\n-The old rate table, as the vendor wrote it.\n+fn rate(region: &str) -> u64 { 19 }";
        let (cleaned, _) = clean_text_with(renamed, Some(&vendor()));
        assert!(
            !cleaned.contains("as the vendor wrote") && !cleaned.contains("fn rate"),
            "a document renamed to code goes whole: {cleaned}"
        );
        let code = COMPANY_DIFF
            .replace("diff --git a/src/discount.rs b/src/discount.rs", "diff --git a/src/discount.rs b/src/price.rs\nrename from src/discount.rs\nrename to src/price.rs")
            .replace("+++ b/src/discount.rs", "+++ b/src/price.rs");
        let (cleaned, _) = clean_text_with(&code, Some(&vendor()));
        assert!(
            cleaned.contains(" fn our_discount(p: u64) -> u64 {"),
            "code renamed to code is held to the index: {cleaned}"
        );
    }

    #[test]
    fn a_hunk_line_that_reads_as_a_header_is_still_a_hunk_line() {
        // A removed line `-- "a/src/vendor_rates.rs"` (a comment) is written
        // `--- "a/src/vendor_rates.rs"`: inside the hunk's range it is content.
        let text = "diff --git a/src/q.rs b/src/q.rs\n--- a/src/q.rs\n+++ b/src/q.rs\n@@ -1,3 +1,2 @@\n fn q() {\n--- \"a/src/vendor_rates.rs\"\n }";
        let (cleaned, removed) = clean_text_with(text, Some(&vendor()));
        assert!(
            removed.all_code_fallback,
            "the vendor's removed line touches its code"
        );
        assert!(!cleaned.contains("vendor_rates"), "{cleaned}");
        // An added line `++ x` is written `+++ x`: content too.
        let added = "diff --git a/src/q.rs b/src/q.rs\n--- a/src/q.rs\n+++ b/src/q.rs\n@@ -1,2 +1,3 @@\n fn q() {\n+++ b/src/secret_plan.rs\n }\ndiff --git a/docs/plan.md b/docs/plan.md\n--- a/docs/plan.md\n+++ b/docs/plan.md\n@@ -1 +1 @@\n-Old plan.\n+New plan.";
        let (cleaned, _) = clean_text_with(added, Some(&vendor()));
        assert!(
            cleaned.contains("+++ b/src/secret_plan.rs"),
            "kept as the company's line: {cleaned}"
        );
        assert!(
            !cleaned.contains("New plan"),
            "the document after it still goes whole: {cleaned}"
        );
    }

    #[test]
    fn an_incomplete_index_is_a_fallback_for_the_audit() {
        struct Incomplete(Vendor);
        impl VendorLines for Incomplete {
            fn holds(&self, line: &str) -> bool {
                self.0.holds(line)
            }
            fn covers(&self, _: &str) -> bool {
                false
            }
            fn complete(&self) -> bool {
                false
            }
        }
        let answer = serde_json::json!({"patch": COMPANY_DIFF, "truncated": false});
        let (cleaned, removed) = clean_with(&answer, Some(&Incomplete(vendor())));
        assert!(removed.all_code_fallback, "recorded as all_code");
        assert!(!cleaned.to_string().contains("our_discount"), "{cleaned}");
    }

    #[test]
    fn every_assignment_of_a_secret_name_on_a_line_is_masked() {
        let (masked, n) = mask_secrets("token: \"aaaa1111bbbb\" token: \"cccc2222dddd\"");
        assert!(
            !masked.contains("aaaa1111bbbb") && !masked.contains("cccc2222dddd"),
            "{masked}"
        );
        assert_eq!(n, 2);
        let (masked, n) =
            mask_secrets("const tokens = parse(raw); const cfg = { token: \"eeee3333ffff\" };");
        assert!(!masked.contains("eeee3333ffff"), "{masked}");
        assert!(n >= 1);
    }

    #[test]
    fn an_answer_decides_once_whether_its_diffs_may_be_held_to_the_index() {
        let touching = "diff --git a/src/tax.rs b/src/tax.rs\n--- a/src/tax.rs\n+++ b/src/tax.rs\n@@ -1,2 +1,2 @@\n fn price_with_tax(net: u64) -> u64 {\n-    net * 119 / 100\n+    net * 120 / 100";
        // A diff in one comment touches the vendor's code: a diff in another goes too.
        let answer = serde_json::json!({
            "discussion": [{"body": touching}, {"body": COMPANY_DIFF}]
        });
        let (cleaned, removed) = clean_with(&answer, Some(&vendor()));
        assert!(removed.all_code_fallback);
        assert!(!cleaned.to_string().contains("our_discount"), "{cleaned}");
        // A patch cut short: what was cut off may touch it.
        let answer = serde_json::json!({"patch": COMPANY_DIFF, "truncated": true});
        let (cleaned, removed) = clean_with(&answer, Some(&vendor()));
        assert!(removed.all_code_fallback);
        assert!(!cleaned.to_string().contains("our_discount"), "{cleaned}");
        // Whole and untouched: held to the index.
        let answer = serde_json::json!({"patch": COMPANY_DIFF, "truncated": false});
        let (cleaned, removed) = clean_with(&answer, Some(&vendor()));
        assert!(!removed.all_code_fallback);
        assert!(cleaned.to_string().contains("our_discount"), "{cleaned}");
    }
}
