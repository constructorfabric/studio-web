//! The facts of the documents: a number, a limit, an owner, a chosen option,
//! each with the words that state it. A model lists them, piece by piece of a
//! document; one whose quote is not in the piece is dropped.

use serde::{Deserialize, Serialize};

use super::{ATTEMPTS, Model, NoReply, Question, Reply, Stop, Texts, each, numbered, plain, read};
use crate::project::{Place, ProjectError};
use crate::text::lines;

/// The extraction's version: a fact's node names it.
pub const EXTRACTION: &str = "facts/1";
const SYSTEM: &str = include_str!("prompts/extract.txt");
/// Characters of a document asked about at once.
const PIECE: usize = 12_000;
const MAX_TOKENS: u32 = 8000;
/// A piece whose answer was cut off is asked again in halves, down to this.
const SMALLEST: usize = 12;
/// Lines a quote may be off the lines the model names.
const SLACK: usize = 2;
/// Characters that prove something when found.
pub(super) const QUOTED: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Attribute,
    Relation,
    Constraint,
    Lifecycle,
    Decision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InForce {
    Active,
    Proposed,
    Deferred,
    Superseded,
    /// An example, history, a rejected option.
    Evidence,
}

impl InForce {
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Proposed => "proposed",
            Self::Deferred => "deferred",
            Self::Superseded => "superseded",
            Self::Evidence => "evidence",
        }
    }
}

/// A statement of a document: the `aspect` of `subject` is `value`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub kind: Kind,
    pub subject: String,
    pub aspect: String,
    pub value: String,
    pub status: InForce,
    pub path: String,
    #[serde(rename = "line_start")]
    pub first_line: usize,
    #[serde(rename = "line_end")]
    pub last_line: usize,
    pub quote: String,
}

/// The facts of some documents.
#[derive(Debug, Default)]
pub struct Extracted {
    pub facts: Vec<Fact>,
    pub documents: usize,
    pub pieces: usize,
    /// Facts whose quote is not in the text.
    pub dropped: usize,
    /// Pieces the model gave no readable answer about.
    pub unread: usize,
    /// The model asked; empty when nothing was.
    pub model: String,
}

/// A part of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    path: String,
    first_line: usize,
    lines: Vec<String>,
}

impl Piece {
    fn last_line(&self) -> usize {
        self.first_line + self.lines.len() - 1
    }

    /// Cuts a document at its top headings, outside fences.
    fn of(path: &str, text: &str) -> Vec<Self> {
        let lines: Vec<&str> = lines(text).collect();
        let (mut starts, mut fenced) = (vec![0], false);
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim_start();
            if t.starts_with("```") || t.starts_with("~~~") {
                fenced = !fenced;
            }
            if !fenced && i > 0 && (t.starts_with("# ") || t.starts_with("## ")) {
                starts.push(i);
            }
        }
        starts.push(lines.len());
        let size = |l: &str| l.chars().count() + 1;
        let mut out: Vec<Self> = Vec::new();
        let (mut from, mut held) = (0, 0);
        let mut cut = |from: &mut usize, to: usize| {
            out.push(Self {
                path: path.to_owned(),
                first_line: *from + 1,
                lines: lines[*from..to].iter().map(|l| (*l).to_owned()).collect(),
            });
            *from = to;
        };
        for part in starts.windows(2) {
            let section: usize = lines[part[0]..part[1]].iter().map(|l| size(l)).sum();
            if held > 0 && held + section > PIECE {
                cut(&mut from, part[0]);
                held = 0;
            }
            for (i, line) in lines.iter().enumerate().take(part[1]).skip(part[0]) {
                if held > 0 && held + size(line) > PIECE {
                    cut(&mut from, i);
                    held = 0;
                }
                held += size(line);
            }
        }
        cut(&mut from, lines.len());
        out
    }

    fn halves(self) -> [Self; 2] {
        let mut first = self;
        let half = first.lines.len() / 2;
        let second = Self {
            path: first.path.clone(),
            first_line: first.first_line + half,
            lines: first.lines.split_off(half),
        };
        [first, second]
    }

    fn question(&self) -> Question {
        let lines: Vec<&str> = self.lines.iter().map(String::as_str).collect();
        let shown: String = lines
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{}| {l}\n", self.first_line + i))
            .collect();
        Question {
            system: SYSTEM.to_owned(),
            prompt: format!(
                "Document `{}`, lines {}-{}:\n\n{shown}",
                self.path,
                self.first_line,
                self.last_line()
            ),
            max_tokens: MAX_TOKENS,
        }
    }

    /// The lines that hold a quote: near those the model named, else anywhere
    /// in the piece.
    fn locate(&self, quote: &str, named: Option<(usize, usize)>) -> Option<(usize, usize)> {
        let quote = plain(quote);
        if quote.chars().count() < QUOTED {
            return None;
        }
        let (first, last) = (self.first_line, self.last_line());
        let holds = |from: usize, to: usize| {
            from <= to && {
                let held = &self.lines[from - first..=to - first];
                plain(&held.join("\n")).contains(&quote)
            }
        };
        let near = named.map(|(from, to)| {
            let from = from.saturating_sub(SLACK).max(first);
            (from, to.saturating_add(SLACK).min(last))
        });
        let (mut from, mut to) = near
            .filter(|(from, to)| holds(*from, *to))
            .or_else(|| holds(first, last).then_some((first, last)))?;
        while from < to && holds(from + 1, to) {
            from += 1;
        }
        while to > from && holds(from, to - 1) {
            to -= 1;
        }
        Some((from, to))
    }

    /// The facts whose quote is in the piece, and how many are not.
    fn facts(&self, listed: Vec<serde_json::Value>) -> (Vec<Fact>, usize) {
        #[derive(Deserialize)]
        struct Listed {
            kind: Kind,
            subject: String,
            #[serde(default)]
            aspect: String,
            #[serde(default)]
            value: serde_json::Value,
            status: InForce,
            line_start: Option<usize>,
            line_end: Option<usize>,
            quote: String,
        }
        let all = listed.len();
        let of = |f: serde_json::Value| {
            let f: Listed = serde_json::from_value(f).ok()?;
            let subject = f.subject.trim();
            let named = f.line_start.zip(f.line_end).filter(|(a, b)| a <= b);
            let (first_line, last_line) = self.locate(&f.quote, named)?;
            (!subject.is_empty()).then(|| Fact {
                kind: f.kind,
                subject: subject.to_owned(),
                aspect: f.aspect.trim().to_owned(),
                // a model writes a number as one
                value: match f.value {
                    serde_json::Value::Null => String::new(),
                    serde_json::Value::String(v) => v.trim().to_owned(),
                    other => other.to_string(),
                },
                status: f.status,
                path: self.path.clone(),
                first_line,
                last_line,
                quote: f.quote.trim().to_owned(),
            })
        };
        let kept: Vec<Fact> = listed.into_iter().filter_map(of).collect();
        let dropped = all - kept.len();
        (kept, dropped)
    }
}

#[derive(Deserialize)]
struct Answered {
    facts: Vec<serde_json::Value>,
}

#[derive(Default)]
struct OfPiece {
    facts: Vec<Fact>,
    dropped: usize,
    unread: bool,
    model: String,
}

/// What is kept of a piece no answer came for, but came for its halves: read as
/// an answer cut off, it sends the next run to the halves at once.
const IN_HALVES: &str = "{";

/// Asks about a piece. An answer that does not fit is asked for in halves; it
/// is kept too, so that the next run goes to the halves at once.
async fn of_piece<M: Model>(m: &M, piece: Piece) -> Result<OfPiece, Stop> {
    let mut out = OfPiece::default();
    let mut left = vec![piece];
    let mut halved = Vec::new();
    while let Some(piece) = left.pop() {
        if plain(&piece.lines.join("\n")).is_empty() {
            continue;
        }
        let question = piece.question();
        let (mut answered, mut kept) = (false, false);
        for attempt in 0..ATTEMPTS {
            let reply = match m.ask(&question, attempt).await {
                Ok(reply) => reply,
                Err(NoReply::Failed(_)) => continue,
                Err(NoReply::Stopped(stop)) => return Err(stop),
            };
            out.model.clone_from(&reply.model);
            if let Ok(Answered { facts }) = read(&reply.text) {
                m.keep(&question, &reply).await;
                let (facts, dropped) = piece.facts(facts);
                out.facts.extend(facts);
                out.dropped += dropped;
                answered = true;
                break;
            }
            let cut_off = reply.text.contains('{') && !reply.text.trim_end().ends_with(['}', '`']);
            if cut_off && piece.lines.len() > SMALLEST {
                m.keep(&question, &reply).await;
                kept = true;
                break;
            }
        }
        if !answered && piece.lines.len() > SMALLEST {
            left.extend(piece.halves().into_iter().rev());
            if !kept {
                halved.push(question);
            }
        } else if !answered {
            out.unread = true;
        }
    }
    // not where the model was away: the whole may be answered the next time
    if !out.unread {
        for question in halved {
            let (text, model) = (IN_HALVES.to_owned(), out.model.clone());
            m.keep(&question, &Reply { text, model }).await;
        }
    }
    Ok(out)
}

/// The facts of every document of a place, in the documents' order.
///
/// # Errors
/// The job was stopped, or a file cannot be read.
pub(crate) async fn extract<M: Model>(
    m: &M,
    texts: &Texts<'_>,
    place: &Place,
) -> Result<Extracted, super::JobError> {
    let documents = texts.documents(&place.documents);
    let mut pieces = Vec::new();
    for path in &documents {
        pieces.extend(Piece::of(path, &texts.read(path)?));
    }
    let mut out = Extracted {
        documents: documents.len(),
        pieces: pieces.len(),
        ..Extracted::default()
    };
    for piece in each(m, "facts", pieces, |p| of_piece(m, p)).await? {
        out.facts.extend(piece.facts);
        out.dropped += piece.dropped;
        out.unread += usize::from(piece.unread);
        if !piece.model.is_empty() {
            out.model = piece.model;
        }
    }
    Ok(out)
}

/// The lines around a passage as a model reads them, under the last three
/// headings above.
pub(super) fn around(lines: &[&str], first: usize, last: usize) -> String {
    let from = first.saturating_sub(AROUND).max(1);
    let to = (last + AROUND).min(lines.len());
    let headings: Vec<String> = lines[..(from - 1).min(lines.len())]
        .iter()
        .enumerate()
        .filter(|(_, l)| l.trim_start().starts_with('#'))
        .map(|(i, l)| format!("{}| {l}\n", i + 1))
        .collect();
    let last_three = &headings[headings.len().saturating_sub(3)..];
    let cut = if last_three.is_empty() { "" } else { "…\n" };
    format!("{}{cut}{}", last_three.concat(), numbered(lines, from, to))
}

/// Lines shown on each side of a passage.
pub(super) const AROUND: usize = 25;

impl Fact {
    /// Two passages of one file with a line in common.
    pub(super) fn overlaps(&self, other: &Self) -> bool {
        self.path == other.path
            && self.first_line <= other.last_line
            && other.first_line <= self.last_line
    }

    pub(super) fn at(&self) -> (&str, usize) {
        (&self.path, self.first_line)
    }

    pub(super) fn text(&self, texts: &Texts<'_>) -> Result<std::rc::Rc<str>, ProjectError> {
        texts.read(&self.path)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn piece(first_line: usize, lines: &[&str]) -> Piece {
        Piece {
            path: "PRD.md".to_owned(),
            first_line,
            lines: lines.iter().map(|l| (*l).to_owned()).collect(),
        }
    }

    #[test]
    fn a_document_is_cut_at_its_top_headings_outside_fences() {
        let filler = "a\n".repeat(3000);
        let text =
            format!("# T\nintro\n## A\n{filler}```\n## not a heading\n```\n## B\n{filler}{filler}");
        let pieces = Piece::of("a.md", &text);
        assert_eq!(pieces[0].first_line, 1);
        for two in pieces.windows(2) {
            assert_eq!(two[0].last_line() + 1, two[1].first_line);
        }
        let all = pieces.iter().map(|p| p.lines.len()).sum::<usize>();
        assert_eq!(all, text.split('\n').count());
        assert_eq!(pieces[1].lines[0], "## B");
        // a section longer than a piece is cut inside
        assert!(pieces.len() > 2);
    }

    #[test]
    fn a_quote_is_found_whatever_its_markup_and_narrowed_to_its_lines() {
        let p = piece(
            10,
            &["intro", "The **max page size** is `200` items.", "other"],
        );
        assert_eq!(p.locate("max page size is 200 items", None), Some((11, 11)));
        assert_eq!(p.locate("max page size is 500 items", Some((11, 11))), None);
        assert_eq!(p.locate("short", Some((11, 11))), None);
        // lines the piece does not have are no reason to fail
        assert_eq!(
            p.locate("max page size is 200 items", Some((90, 95))),
            Some((11, 11))
        );
    }

    #[test]
    fn a_fact_without_its_words_or_of_no_known_kind_is_dropped() {
        let p = piece(1, &["Page size is at most 200 items per request."]);
        let fact = |kind: &str, value: serde_json::Value, quote: &str| {
            json!({"kind": kind, "subject": "page", "aspect": "max size", "value": value,
                   "status": "active", "line_start": 1, "line_end": 1, "quote": quote})
        };
        let (kept, dropped) = p.facts(vec![
            fact("constraint", json!(200), "Page size is at most 200 items"),
            fact("constraint", json!("500"), "Page size is at most 500 items"),
            fact("idea", json!(""), "Page size is at most 200 items"),
        ]);
        assert_eq!(dropped, 2);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].value, "200");
    }

    #[test]
    fn around_a_passage_come_the_headings_above_it() {
        let text: Vec<String> = (1..=80)
            .map(|n| {
                if n % 10 == 1 {
                    format!("## H{n}")
                } else {
                    format!("l{n}")
                }
            })
            .collect();
        let lines: Vec<&str> = text.iter().map(String::as_str).collect();
        let shown = around(&lines, 60, 60);
        assert!(
            shown.starts_with("11| ## H11\n21| ## H21\n31| ## H31\n…\n35| l35\n"),
            "{shown}"
        );
        assert!(shown.ends_with("80| l80\n"));
        assert!(around(&lines[..3], 2, 2).starts_with("1| ## H1\n2| l2\n"));
    }
}
