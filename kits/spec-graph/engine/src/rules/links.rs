//! Links, and what a document says of itself.
//!
//! - `link.resolves`: a link leads to a file or a folder that exists;
//! - `anchor.resolves`: its `#anchor` names a heading there;
//! - `stale.superseded-link`: a document in force links to one that is
//!   superseded, and the line does not say so;
//! - `status.frontmatter-vs-text`: the two places a status is written agree;
//! - `encoding.utf8`: the document is UTF-8.

use std::sync::LazyLock;

use fancy_regex::Regex;

use super::{Evidence, Ground, Outcome, Replacement, Verdict, says, status};
use crate::graph::{Edge, document_path, number, text};
use crate::text::{all, captures, first_chars, lines, regex};

const STATUSES: [&str; 8] = [
    "accepted",
    "proposed",
    "superseded",
    "deprecated",
    "draft",
    "rejected",
    "implemented",
    "active",
];
static STATUS_LINE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^\s*\**Status"));
static ID: LazyLock<Regex> = LazyLock::new(|| regex(crate::text::ids::CPT_ID));

pub(super) fn verdicts(g: &Ground<'_>) -> Vec<Verdict> {
    let mut out = Vec::new();
    for e in g.edges("links_to") {
        link(g, e, &mut out);
    }
    documents(g, &mut out);
    out
}

/// A link's own place: the document it stands in and its line there.
struct Written {
    path: String,
    line: usize,
    /// The whole line, when the file has it.
    text: Option<String>,
    subject: String,
    place: String,
}

fn link(g: &Ground<'_>, e: &Edge, out: &mut Vec<Verdict>) {
    let p = &e.payload;
    let (path, line) = (text(p, "path").to_owned(), number(p, "line").unwrap_or(0));
    let source = format!("doc:{path}");
    let at = Written {
        text: g.line(&path, line),
        subject: format!("{path}:{line} -> {}", text(p, "target")),
        place: g.field(&source, "gear").to_owned(),
        path,
        line,
    };
    let quote = at.text.as_deref().map(str::trim);
    let evidence = vec![Evidence::at(&at.path, at.line, quote)];
    let verdict = |rule, outcome, reason: String| {
        Verdict::new(
            rule,
            at.subject.clone(),
            outcome,
            reason,
            evidence.clone(),
            &at.place,
        )
    };
    let target = document_path(&e.dst);
    if !crate::graph::flag(p, "exists") {
        let missing = target.or_else(|| e.dst.strip_prefix("path:")).unwrap_or("");
        out.push(verdict(
            "link.resolves",
            Outcome::Fail,
            format!("{missing} does not exist"),
        ));
        return;
    }
    out.push(verdict(
        "link.resolves",
        Outcome::Pass,
        "target exists".to_owned(),
    ));
    let Some(target) = target else { return };
    let document = format!("doc:{target}");
    if e.dst.starts_with("sec:") {
        out.push(if !g.defined(&document) {
            let why = format!("{target} exists but is outside the documents projected here");
            verdict("anchor.resolves", Outcome::Unknown, why)
        } else if g.defined(&e.dst) {
            verdict(
                "anchor.resolves",
                Outcome::Pass,
                "the anchor names a heading".to_owned(),
            )
        } else {
            missing_anchor(g, e, target, &at, evidence.clone())
        });
    }
    let superseded = |key: &str| g.payload(key).is_some_and(|p| status(p) == "superseded");
    if document != source && superseded(&document) && !superseded(&source) {
        const RULE: &str = "stale.superseded-link";
        if quote.is_some_and(|q| says(&g.words.history, first_chars(q, 300))) {
            out.push(verdict(
                RULE,
                Outcome::Pass,
                "cites the superseded record as history".to_owned(),
            ));
        } else {
            let by = g.field(&document, "superseded_by");
            let by = if by.is_empty() {
                String::new()
            } else {
                format!(" by {by}")
            };
            let why = format!("links to {target}, which is superseded{by}");
            out.push(verdict(RULE, Outcome::Fail, why));
        }
    }
}

/// An anchor no heading has. Two causes have a sure fix, given with the finding:
///
/// - the anchor was made by a tool that drops `_`, which GitHub keeps;
/// - the link's text is an id, and the heading over its definition was renamed.
fn missing_anchor(
    g: &Ground<'_>,
    e: &Edge,
    target: &str,
    at: &Written,
    evidence: Vec<Evidence>,
) -> Verdict {
    const RULE: &str = "anchor.resolves";
    let (anchor, written) = (text(&e.payload, "anchor"), text(&e.payload, "target"));
    let own = format!("sec:{target}#");
    let headings = g
        .view
        .nodes
        .range(own.clone()..)
        .take_while(|(k, _)| k.starts_with(&own));
    let plain = |a: &str| a.replace('_', "");
    let alike: Vec<&str> = headings
        .map(|(k, _)| &k[own.len()..])
        .filter(|a| plain(a) == plain(&anchor.to_lowercase()))
        .collect();
    let title = |anchor: &str| {
        let key = format!("{own}{anchor}");
        g.view
            .nodes
            .get(&key)
            .and_then(|n| n.name.clone())
            .unwrap_or_else(|| anchor.to_owned())
    };
    let verdict = |outcome, reason| {
        Verdict::new(
            RULE,
            at.subject.clone(),
            outcome,
            reason,
            evidence,
            &at.place,
        )
    };
    let mut advice = None;
    let mut meant: Option<(String, String)> = None;
    if let [one] = alike[..] {
        let heading = title(one);
        if g.profile.anchors == "no-underscore" {
            let why =
                format!("the anchor names \"{heading}\" in the project's anchor dialect (no `_`)");
            return verdict(Outcome::Pass, why);
        }
        advice = Some("a renderer with that slug follows it; GitHub does not".to_owned());
        let why = format!(
            "the heading \"{heading}\" has the anchor `#{one}`: the link's anchor was made by a slug \
             that drops `_`, GitHub keeps it"
        );
        meant = Some((one.to_owned(), why));
    } else {
        let line = at
            .text
            .as_deref()
            .unwrap_or_else(|| text(&e.payload, "line_text"));
        let shown = Regex::new(&format!(
            r"\[([^\]]*)\]\(\s*<?{}",
            fancy_regex::escape(written)
        ));
        let shown = shown
            .ok()
            .and_then(|r| Some(captures(&r, line)?[1].to_owned()))
            .unwrap_or_default();
        for id in all(&ID, &shown) {
            let homes = g
                .out(&id[0], "defined_in")
                .iter()
                .filter_map(|d| d.dst.strip_prefix(&own));
            if let [one] = homes.collect::<Vec<_>>()[..] {
                let why = format!(
                    "the link names `{}`, defined under the heading \"{}\" (`#{one}`): the heading it \
                     pointed at was renamed",
                    &id[0],
                    title(one)
                );
                meant = Some((one.to_owned(), why));
                break;
            }
        }
    }
    let mut reason = format!("no heading or anchor `#{anchor}` in {target}");
    if let Some((_, why)) = &meant {
        reason += &format!("; {why}");
    }
    let mut v = verdict(Outcome::Fail, reason);
    if let Some((one, _)) = meant {
        let cause = if advice.is_some() {
            "dialect"
        } else {
            "renamed"
        };
        v.group = Some(format!("{RULE}|{}|{cause}|{target}", at.path));
        let file = written.split('#').next().unwrap_or("");
        v.fix = at.text.as_ref().and_then(|line| {
            let text = line.replacen(&format!("]({written}"), &format!("]({file}#{one}"), 1);
            let (path, first_line, last_line) = (at.path.clone(), at.line, at.line);
            (text != *line).then_some(Replacement {
                path,
                first_line,
                last_line,
                text,
            })
        });
    }
    v.advice = advice;
    v
}

fn documents(g: &Ground<'_>, out: &mut Vec<Verdict>) {
    for (_, p) in g.documents() {
        let (path, place) = (text(p, "path"), text(p, "gear"));
        let (front, said) = (status(p), text(p, "status_line"));
        if !front.is_empty() && STATUSES.contains(&said) {
            let source = g.text(path).unwrap_or_default();
            let line = lines(&source)
                .position(|l| captures(&STATUS_LINE, l).is_some())
                .unwrap_or(0);
            let quote = lines(&source).nth(line).unwrap_or("").trim();
            let evidence = vec![
                Evidence::at(path, line + 1, Some(quote)),
                Evidence::at(path, 2, Some(&format!("status: {}", text(p, "status")))),
            ];
            let (outcome, reason) = if front == said {
                (Outcome::Pass, "front matter and text agree".to_owned())
            } else {
                (
                    Outcome::Fail,
                    format!("front matter says `{front}`, the text says `{said}`"),
                )
            };
            out.push(Verdict::new(
                "status.frontmatter-vs-text",
                path,
                outcome,
                reason,
                evidence,
                place,
            ));
        }
        let Ok(bytes) = g.repository.read(path) else {
            continue;
        };
        let (outcome, reason, evidence) = match std::str::from_utf8(&bytes) {
            Ok(_) => (
                Outcome::Pass,
                "valid UTF-8".to_owned(),
                Evidence::at(path, 1, None),
            ),
            Err(e) => {
                let at = e.valid_up_to();
                let line = bytes[..at].iter().filter(|b| **b == b'\n').count();
                let text = bytes.split(|b| *b == b'\n').nth(line).unwrap_or_default();
                let quote = String::from_utf8_lossy(text);
                let reason = format!("byte 0x{:02x} at line {} is not UTF-8", bytes[at], line + 1);
                (
                    Outcome::Fail,
                    reason,
                    Evidence::at(path, line + 1, Some(first_chars(&quote, 200))),
                )
            }
        };
        out.push(Verdict::new(
            "encoding.utf8",
            path,
            outcome,
            reason,
            vec![evidence],
            place,
        ));
    }
}
