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
//! The rules read only the answer's text, so they take out the developer's own
//! code too, not only the vendor's: telling the two apart needs the vendor's
//! code to compare with, which a later step adds. They are a net, not a
//! guarantee: code written as prose, or in a shape they do not know, passes.
//! What holds for the session's agent is the answers filter in the session,
//! which knows the vendor's lines (ADR-0094 D6).
//!
//! `mode` (`gears.studio-mcp.config.safe_answers`): `enforce` (the default),
//! `count` (a trial: log what would be taken out and change nothing) or `off`.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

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
}

impl Removed {
    pub fn any(&self) -> bool {
        self.code_lines + self.secrets + self.trace_lines > 0
    }

    fn add(&mut self, other: &Removed) {
        self.code_lines += other.code_lines;
        self.secrets += other.secrets;
        self.trace_lines += other.trace_lines;
    }
}

/// Where code was taken out of a text.
pub const CODE_MARKER: &str = "[code removed: source code does not leave Glasshouse]";
const SECRET_MARKER: &str = "[secret removed]";
const TRACE_MARKER: &str = "[stack trace cut]";

/// The note an answer with code taken out carries, for the agent that reads it.
pub fn note(removed: &Removed) -> String {
    let mut parts = Vec::new();
    if removed.code_lines > 0 {
        parts.push(format!(
            "{} line{} of source code",
            removed.code_lines,
            if removed.code_lines == 1 { "" } else { "s" }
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
pub fn clean(answer: &Value) -> (Value, Removed) {
    let mut removed = Removed::default();
    let cleaned = clean_value(answer, &mut removed);
    (cleaned, removed)
}

fn clean_value(value: &Value, removed: &mut Removed) -> Value {
    match value {
        Value::String(text) => {
            let (cleaned, found) = clean_text(text);
            removed.add(&found);
            Value::String(cleaned)
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| clean_value(v, removed)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| match v {
                    // A field named for a secret: its whole value.
                    Value::String(s) if secret_name(k) && s.len() >= 8 => {
                        removed.secrets += 1;
                        (k.clone(), Value::String(SECRET_MARKER.to_owned()))
                    }
                    _ => (k.clone(), clean_value(v, removed)),
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// One text, line by line: fenced blocks and diffs go whole, code-like lines
/// go one by one, each run of them leaving one marker.
pub fn clean_text(text: &str) -> (String, Removed) {
    let mut removed = Removed::default();
    let mut out: Vec<String> = Vec::new();
    let mut in_fence = false;
    let mut in_hunk = false;
    let mut in_key = false;
    let mut trace_run = 0usize;
    let mut marked = false;
    let cut = |out: &mut Vec<String>, marked: &mut bool| {
        if !*marked {
            out.push(CODE_MARKER.to_owned());
            *marked = true;
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    let yaml = yaml_runs(&lines);
    for (at, line) in lines.iter().copied().enumerate() {
        let t = line.trim();
        // A private key goes whole, from its BEGIN line to its END line.
        if in_key {
            if t.contains("-----END") {
                in_key = false;
            }
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if lower.contains("-----begin") && lower.contains("private key") {
            removed.secrets += 1;
            out.push(SECRET_MARKER.to_owned());
            marked = false;
            in_key = !lower.contains("-----end");
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            removed.code_lines += 1;
            cut(&mut out, &mut marked);
            continue;
        }
        if in_fence {
            removed.code_lines += 1;
            continue;
        }
        if is_diff_header(line) {
            in_hunk = true;
            removed.code_lines += 1;
            cut(&mut out, &mut marked);
            continue;
        }
        if in_hunk {
            if line.starts_with('+')
                || line.starts_with('-')
                || line.starts_with(' ')
                || line.starts_with('\\')
            {
                removed.code_lines += 1;
                continue;
            }
            in_hunk = false;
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
            cut(&mut out, &mut marked);
            continue;
        }
        marked = false;
        let (masked, secrets) = mask_secrets(line);
        removed.secrets += secrets;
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
        if inner.len() >= 12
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
        if let Some(at) = lower.find(name) {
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
            trace_lines: 0,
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
}
