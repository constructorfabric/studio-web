//! Pairs of passages that may disagree, for a model to decide.
//!
//! Two facts are paired when they are about one thing: they name it alike, or
//! their names or their words are close by the embedding model. Then:
//!
//! - both in force with different values: a contradiction;
//! - one in force, one superseded: does the first still tell what is gone?
//! - a statement of what a decision only proposes: is it taken as made?
//!
//! A citation of a decision record that shares no word with its title needs no
//! facts: is the record about what it is cited for?

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use fancy_regex::Regex;

use super::facts::{Fact, InForce, Kind};
use super::{Texts, Vectors};
use crate::project::ProjectError;
use crate::project::records::Grammar;
use crate::text::{all, beside, first_chars, folder, is_fence, lines, regex};

/// How close two facts' names are to be about one thing.
pub const SAME: f32 = 0.88;
/// Or their words, numbers masked, with names this close.
const WORDS: (f32, f32) = (0.85, 0.70);
/// Or their words are near copies: a model may name one statement differently
/// in two places.
const COPIES: (f32, f32) = (0.95, 0.45);
/// Pairs taken of each rule but the contradictions, whose number is asked for.
const OF_A_RULE: usize = 30;
const CITATIONS: usize = 50;

static DIGITS: LazyLock<Regex> = LazyLock::new(|| regex(r"\d+"));
static LINK: LazyLock<Regex> = LazyLock::new(|| regex(r"\[([^\]]*)\]\(([^)\s]+)\)"));
/// A name with hyphens right before a record's makes it another component's.
static CITED: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:\b([a-z][a-z0-9]*(?:-[a-z0-9]+)+)\s+)?\bADR[- ]?0*(\d{1,4})\b"));
const FILLER: [&str; 24] = [
    "this", "that", "with", "from", "into", "which", "where", "when", "will", "must", "should",
    "shall", "have", "been", "being", "were", "they", "their", "there", "also", "only", "each",
    "every", "about",
];

/// What makes a pair worth a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Why {
    /// Two values for one thing.
    Values,
    /// The first may tell what the second says was replaced.
    Superseded,
    /// The first may take the second, only proposed, as made.
    TakenAsMade,
    /// The first cites the second, maybe for something else.
    Citation,
}

/// Two passages and the thing they are about.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub why: Why,
    pub subject: String,
    pub aspect: String,
    pub sides: [Fact; 2],
    pub closeness: f32,
}

impl Pair {
    fn new(why: Why, first: &Fact, second: &Fact, closeness: f32) -> Self {
        Self {
            why,
            subject: folded(&first.subject),
            aspect: folded(&first.aspect),
            sides: [first.clone(), second.clone()],
            closeness,
        }
    }

    /// The rule a disagreement breaks, by what the passages are about.
    pub(super) fn rule(&self) -> &'static str {
        let [a, b] = &self.sides;
        match self.why {
            Why::Superseded => return "stale.superseded",
            Why::TakenAsMade => return "contradiction.decision",
            Why::Citation => return "reference.misattributed",
            Why::Values => {}
        }
        if a.kind == Kind::Decision || b.kind == Kind::Decision {
            return "contradiction.decision";
        }
        let aspect = a.aspect.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| aspect.contains(w));
        if has(&["cardinality", "grain", "per ", "one row", "multiplicity"]) {
            "contradiction.cardinality"
        } else if a.kind == Kind::Lifecycle
            || has(&[
                "trigger",
                "schedule",
                "dating",
                "start",
                "expir",
                "retention",
                "state",
            ])
        {
            "contradiction.lifecycle"
        } else if has(&[
            "access",
            "read",
            "write",
            "permission",
            "role",
            "who may",
            "authoriz",
        ]) {
            "contradiction.access"
        } else {
            "contradiction.value"
        }
    }

    fn places(&self) -> [(&str, usize); 2] {
        let mut out = self.sides.each_ref().map(Fact::at);
        out.sort_unstable();
        out
    }
}

/// `the Node Keys` and `node key` are one: without case, articles and a plural's `s`.
pub(super) fn folded(name: &str) -> String {
    let words = in_words(name).into_iter().filter_map(|w| {
        let plural = w.len() > 3
            && w.ends_with('s')
            && !["ss", "us", "is"].iter().any(|end| w.ends_with(end));
        match w.as_str() {
            "the" | "a" | "an" => None,
            _ if plural => Some(w[..w.len() - 1].to_owned()),
            _ => Some(w),
        }
    });
    words.collect::<Vec<_>>().join(" ")
}

fn in_words(text: &str) -> Vec<String> {
    let low = text.to_lowercase();
    let words = low.split(|c: char| !c.is_alphanumeric());
    words.filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

fn value(fact: &Fact) -> String {
    in_words(&fact.value).join(" ")
}

fn name_text(f: &Fact) -> String {
    format!("{} — {}", f.subject, f.aspect)
}

/// The passage with its numbers masked: two statements of one value read
/// alike whatever number they give.
fn words_text(f: &Fact) -> String {
    DIGITS.replace_all(&f.quote, "#").into_owned()
}

/// What to embed to pair the facts.
pub(super) fn texts_of(facts: &[Fact]) -> Vec<String> {
    let told = facts.iter().filter(|f| !f.value.is_empty());
    let mut out: Vec<String> = told.flat_map(|f| [name_text(f), words_text(f)]).collect();
    out.sort_unstable();
    out.dedup();
    out
}

pub(super) fn closeness(a: &[f32], b: &[f32]) -> f32 {
    // in lanes, so that the compiler makes them vector instructions
    let mut sums = [0.0_f32; 16];
    let (a, b) = (a.chunks_exact(16), b.chunks_exact(16));
    let rest: f32 = a
        .remainder()
        .iter()
        .zip(b.remainder())
        .map(|(x, y)| x * y)
        .sum();
    for (a, b) in a.zip(b) {
        for i in 0..16 {
            sums[i] += a[i] * b[i];
        }
    }
    sums.iter().sum::<f32>() + rest
}

/// Vectors one after another, a row for each fact.
struct Table {
    width: usize,
    cells: Vec<f32>,
}

impl Table {
    fn of<'v>(rows: impl Iterator<Item = Option<&'v Vec<f32>>> + Clone) -> Self {
        let width = rows.clone().flatten().map(Vec::len).max().unwrap_or(0);
        let mut cells = Vec::new();
        for (i, row) in rows.enumerate() {
            cells.extend(row.into_iter().flatten().take(width));
            // a text without a vector is close to nothing
            cells.resize((i + 1) * width, 0.0);
        }
        Self { width, cells }
    }

    fn row(&self, i: usize) -> &[f32] {
        &self.cells[i * self.width..(i + 1) * self.width]
    }
}

/// The rows close by their names, or by their words with names not far apart.
/// In blocks that fit a processor's cache, on a few threads.
fn close(names: &Table, words: &Table, same: f32, wanted: &[bool]) -> Vec<(usize, usize, f32)> {
    const BLOCK: usize = 256;
    const THREADS: usize = 4;
    let count = wanted.len();
    let blocks = count.div_ceil(BLOCK);
    let of_block = |b: usize| b * BLOCK..((b + 1) * BLOCK).min(count);
    let next = AtomicUsize::new(0);
    let work = || {
        let mut out = Vec::new();
        loop {
            let first = next.fetch_add(1, Ordering::Relaxed);
            if first >= blocks {
                return out;
            }
            for second in first..blocks {
                for x in of_block(first) {
                    for y in of_block(second).filter(|y| *y > x && (wanted[x] || wanted[*y])) {
                        let n = closeness(names.row(x), names.row(y));
                        let alike = n >= same
                            || n >= COPIES.1 && {
                                let w = closeness(words.row(x), words.row(y));
                                w >= WORDS.0 && n >= WORDS.1 || w >= COPIES.0
                            };
                        if alike {
                            // the last digits differ between processors, the order must not
                            out.push((x, y, (n * 1e4).round() / 1e4));
                        }
                    }
                }
            }
        }
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(THREADS));
    std::thread::scope(|s| {
        let running: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        let parts = running.into_iter().map(|t| t.join());
        parts
            .flat_map(|p| p.unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

/// Pairs of facts about one thing, the closest first.
pub(super) struct Alike<'f> {
    facts: &'f [Fact],
    pairs: Vec<(usize, usize, f32)>,
}

impl<'f> Alike<'f> {
    /// `same`: how close two names are for that. `one_of`: at least one of a
    /// pair is such.
    pub fn of(
        facts: &'f [Fact],
        vectors: Option<&Vectors>,
        same: f32,
        one_of: impl Fn(&Fact) -> bool,
    ) -> Self {
        let names: Vec<(usize, (String, String))> = facts
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.value.is_empty())
            .map(|(i, f)| (i, (folded(&f.subject), folded(&f.aspect))))
            .filter(|(_, (subject, aspect))| !subject.is_empty() && !aspect.is_empty())
            .collect();
        let wanted: Vec<bool> = names.iter().map(|(i, _)| one_of(&facts[*i])).collect();
        let mut known: HashMap<&(String, String), Vec<usize>> = HashMap::new();
        let mut pairs = Vec::new();
        for (x, (i, name)) in names.iter().enumerate() {
            let earlier = known.entry(name).or_default();
            let of = earlier.iter().filter(|y| wanted[x] || wanted[**y]);
            pairs.extend(of.map(|y| (names[*y].0, *i, 1.0)));
            earlier.push(x);
        }
        if let Some(vectors) = vectors {
            let table = |text: fn(&Fact) -> String| {
                Table::of(names.iter().map(|(i, _)| vectors.get(&text(&facts[*i]))))
            };
            let near = close(&table(name_text), &table(words_text), same, &wanted);
            let new = near
                .into_iter()
                .filter(|(x, y, _)| names[*x].1 != names[*y].1);
            pairs.extend(new.map(|(x, y, c)| (names[x].0, names[y].0, c)));
        }
        pairs.sort_by(|a, b| b.2.total_cmp(&a.2).then((a.0, a.1).cmp(&(b.0, b.1))));
        Self { facts, pairs }
    }

    /// Leaves the pairs whose both facts are `old` out, before one pair is
    /// chosen for each two places.
    pub fn without(mut self, old: &[bool]) -> Self {
        self.pairs.retain(|(i, j, _)| !(old[*i] && old[*j]));
        self
    }

    fn iter(&self) -> impl Iterator<Item = (&'f Fact, &'f Fact, f32)> {
        let facts = self.facts;
        self.pairs
            .iter()
            .map(move |(i, j, c)| (&facts[*i], &facts[*j], *c))
    }

    /// Two values in force for one thing: a pair for each two values and each
    /// two places, those across documents first.
    pub fn values(&self) -> Vec<Pair> {
        let mut values_seen = HashSet::new();
        let mut places_seen = HashSet::new();
        let mut out = Vec::new();
        for (a, b, closeness) in self.iter() {
            let in_force = a.status == InForce::Active && b.status == InForce::Active;
            let mut values = [value(a), value(b)];
            if !in_force
                || a.overlaps(b)
                || values[0] == values[1]
                || values.contains(&String::new())
            {
                continue;
            }
            values.sort_unstable();
            let of_values = (folded(&a.subject), folded(&a.aspect), values);
            let (a, b) = if b.at() < a.at() { (b, a) } else { (a, b) };
            let places = (a.at(), b.at());
            if values_seen.contains(&of_values) || places_seen.contains(&places) {
                continue;
            }
            values_seen.insert(of_values);
            places_seen.insert(places);
            out.push(Pair::new(Why::Values, a, b, closeness));
        }
        out.sort_by(|a, b| {
            let within = |p: &Pair| p.sides[0].path == p.sides[1].path;
            within(a)
                .cmp(&within(b))
                .then(b.closeness.total_cmp(&a.closeness))
                .then_with(|| (&a.subject, &a.aspect).cmp(&(&b.subject, &b.aspect)))
                .then_with(|| a.places().cmp(&b.places()))
        });
        out
    }

    /// The first in force, the second superseded.
    pub fn superseded(&self) -> Vec<Pair> {
        self.ordered(Why::Superseded, |still, gone| {
            gone.status == InForce::Superseded
                && still.status == InForce::Active
                && !still.overlaps(gone)
        })
    }

    /// The first in force, the second a proposal in another document with much
    /// the same value.
    pub fn taken_as_made(&self) -> Vec<Pair> {
        self.ordered(Why::TakenAsMade, |taken, proposed| {
            proposed.kind == Kind::Decision
                && proposed.status == InForce::Proposed
                && taken.kind != Kind::Decision
                && taken.status == InForce::Active
                && taken.path != proposed.path
                && share_values(taken, proposed)
        })
    }

    fn ordered(&self, why: Why, is: impl Fn(&Fact, &Fact) -> bool) -> Vec<Pair> {
        let mut seen = HashSet::new();
        let both = self.iter().flat_map(|(a, b, c)| [(a, b, c), (b, a, c)]);
        both.filter(|(a, b, _)| is(a, b) && seen.insert((a.at(), b.at())))
            .take(OF_A_RULE)
            .map(|(a, b, c)| Pair::new(why, a, b, c))
            .collect()
    }
}

/// At least half the words of the shorter value.
fn share_values(a: &Fact, b: &Fact) -> bool {
    let words = |f: &Fact| in_words(&f.value).into_iter().collect::<HashSet<_>>();
    let (a, b) = (words(a), words(b));
    let least = a.len().min(b.len());
    least > 0 && a.intersection(&b).count() * 2 >= least
}

/// The beginnings of the words that say something: `authorize` meets
/// `authorization`.
fn content(text: &str) -> HashSet<String> {
    let words = in_words(text).into_iter().filter(|w| {
        w.chars().count() >= 4
            && !w.chars().all(|c| c.is_ascii_digit())
            && !w.starts_with("adr")
            && !FILLER.contains(&w.as_str())
    });
    words.map(|w| first_chars(&w, 5).to_owned()).collect()
}

fn title(text: &str) -> Option<(usize, &str)> {
    let mut lines = lines(text).enumerate();
    lines.find_map(|(i, l)| Some((i + 1, l.strip_prefix("# ")?.trim())))
}

/// The folders two files share, from the root.
fn shared(a: &str, b: &str) -> usize {
    let (a, b) = (folder(a).split('/'), folder(b).split('/'));
    a.zip(b).take_while(|(x, y)| x == y).count()
}

/// The part of the documents a file belongs to: its folders down to that of
/// the records, the specifications or a feature.
fn area(path: &str) -> String {
    let ends =
        |f: &&str| !["specs", "ADR", "adr", "features"].contains(f) && !f.starts_with("feature-");
    let kept: Vec<&str> = folder(path).split('/').take_while(ends).collect();
    format!("{}/", kept.join("/"))
}

/// Citations of one record on a line that shares no word with its title, of
/// those `wanted`.
pub(super) fn citations(
    texts: &Texts<'_>,
    documents: &[String],
    records: &Grammar,
    wanted: impl Fn(&Pair) -> bool,
) -> Result<Vec<Pair>, ProjectError> {
    let mut numbered: BTreeMap<u32, Vec<&str>> = BTreeMap::new();
    for path in documents {
        if let Some(n) = records.number(path) {
            numbered.entry(n).or_default().push(path);
        }
    }
    let known: HashSet<&str> = numbered.values().flatten().copied().collect();
    let mut titles: HashMap<&str, Option<(usize, String)>> = HashMap::new();
    for path in &known {
        let text = texts.read(path)?;
        titles.insert(path, title(&text).map(|(n, t)| (n, t.to_owned())));
    }
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for path in documents {
        let text = texts.read(path)?;
        let mut fenced = false;
        for (i, line) in lines(&text).enumerate() {
            if is_fence(line) {
                fenced = !fenced;
            }
            let silent = !line.contains("ADR") && !line.contains(".md");
            if fenced || silent || line.trim_start().starts_with('#') {
                continue;
            }
            let unlinked = LINK.replace_all(line, "$1");
            let mut cited: HashSet<&str> = HashSet::new();
            for m in all(&CITED, &unlinked) {
                let theirs = m.get(1).map(|c| format!("/{}/", c.as_str()));
                if theirs.is_some_and(|t| !format!("/{path}").contains(&t)) {
                    continue;
                }
                let number: Option<u32> = m[2].parse().ok();
                let mut near = number
                    .and_then(|n| numbered.get(&n).cloned())
                    .unwrap_or_default();
                // the record in the nearest folder; of several with one number,
                // only one of the citing document's own area
                near.sort_by_key(|r| Reverse(shared(r, path)));
                match near.as_slice() {
                    [one] => {
                        cited.insert(one);
                    }
                    [first, second, ..]
                        if first.starts_with(&area(path))
                            && shared(first, path) > shared(second, path) =>
                    {
                        cited.insert(first);
                    }
                    _ => {}
                }
            }
            for m in all(&LINK, line) {
                let target = m[2].split('#').next().unwrap_or("");
                if !m[2].contains("://") && target.ends_with(".md") {
                    cited.extend(known.get(beside(path, target).as_str()));
                }
            }
            let mut cited = cited.into_iter();
            let (Some(record), None) = (cited.next(), cited.next()) else {
                continue;
            };
            let Some((at, title)) = titles.get(record).and_then(Option::as_ref) else {
                continue;
            };
            let (said, about) = (content(&unlinked), content(title));
            let meet = said.intersection(&about).next().is_some();
            if record == path || said.len() < 3 || about.is_empty() || meet {
                continue;
            }
            let quote = first_chars(line.trim(), 300).to_owned();
            let side = |kind, aspect: &str, value: &str, path: &str, line, quote| Fact {
                kind,
                subject: title.clone(),
                aspect: aspect.to_owned(),
                value: value.to_owned(),
                status: InForce::Active,
                path: path.to_owned(),
                first_line: line,
                last_line: line,
                quote,
            };
            let citing = side(
                Kind::Relation,
                "what it is cited for",
                &quote,
                path,
                i + 1,
                quote.clone(),
            );
            let heading = format!("# {title}");
            let decided = side(
                Kind::Decision,
                "what it decides",
                title,
                record,
                *at,
                heading,
            );
            let pair = Pair {
                why: Why::Citation,
                subject: first_chars(title, 120).to_owned(),
                aspect: "what it is cited for".to_owned(),
                sides: [citing, decided],
                closeness: 1.0,
            };
            if wanted(&pair) && seen.insert((path.as_str(), record)) {
                out.push(pair);
            }
            if out.len() >= CITATIONS {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn fact(about: (&str, &str, &str), path: &str, line: usize) -> Fact {
        let (subject, aspect, value) = about;
        Fact {
            kind: Kind::Constraint,
            subject: subject.to_owned(),
            aspect: aspect.to_owned(),
            value: value.to_owned(),
            status: InForce::Active,
            path: path.to_owned(),
            first_line: line,
            last_line: line,
            quote: format!("{subject} {aspect} {value}"),
        }
    }

    fn alike<'f>(facts: &'f [Fact], vectors: Option<&Vectors>) -> Alike<'f> {
        Alike::of(facts, vectors, SAME, |_| true)
    }

    fn with(f: Fact, kind: Kind, status: InForce) -> Fact {
        Fact { kind, status, ..f }
    }

    #[test]
    fn spellings_of_one_name_fold() {
        assert_eq!(folded("The Node Keys"), folded("node key"));
        assert_eq!(in_words("`16+`"), in_words("16 +"));
        assert_eq!(folded("Статусы the access"), "статусы access");
    }

    #[test]
    fn a_contradiction_needs_different_values_in_force_in_different_places() {
        let old = fact(("page", "max size", "999"), "OLD.md", 1);
        let facts = [
            fact(("page", "max size", "200"), "PRD.md", 5),
            fact(("Pages", "max size", "500"), "DESIGN.md", 9),
            fact(("page", "max size", "200 "), "ADR.md", 3),
            with(old, Kind::Constraint, InForce::Superseded),
        ];
        let found = alike(&facts, None).values();
        assert_eq!(found.len(), 1);
        let values: HashSet<&str> = found[0].sides.iter().map(|s| s.value.trim()).collect();
        assert_eq!(values, HashSet::from(["200", "500"]));
        let same_place = [
            fact(("page", "max size", "200"), "PRD.md", 5),
            fact(("page", "max size", "two hundred"), "PRD.md", 5),
        ];
        assert!(alike(&same_place, None).values().is_empty());
    }

    #[test]
    fn facts_named_differently_meet_by_their_vectors() {
        let a = fact(
            ("interactive deadline", "maximum seconds", "300"),
            "PRD.md",
            1,
        );
        let b = fact(
            ("deadline_interactive_secs", "value", "600"),
            "DESIGN.md",
            1,
        );
        let far = |f: &Fact, x: Vec<f32>| (words_text(f), x);
        let vectors: Vectors = [
            (name_text(&a), vec![1.0, 0.0]),
            (name_text(&b), vec![0.95, 0.31]),
            far(&a, vec![1.0, 0.0]),
            far(&b, vec![0.0, 1.0]),
        ]
        .into();
        let facts = [a, b];
        assert!(alike(&facts, None).pairs.is_empty());
        assert_eq!(alike(&facts, Some(&vectors)).pairs.len(), 1);
        // a pair of two untouched facts is not made
        assert!(
            Alike::of(&facts, Some(&vectors), SAME, |_| false)
                .pairs
                .is_empty()
        );
    }

    #[test]
    fn near_copies_meet_whatever_they_are_named() {
        let mut a = fact(
            ("streaming proxy", "idle timeout", "Close 1001"),
            "PRD.md",
            5,
        );
        let mut b = fact(
            ("WebSocket close", "code and triggers", "Close 2002"),
            "DESIGN.md",
            9,
        );
        a.quote = "Originate Close 1001 toward both sides on idle timeout".to_owned();
        b.quote = "Originate Close 2002 toward both sides on idle timeout".to_owned();
        assert_eq!(words_text(&a), words_text(&b));
        let vectors: Vectors = [
            (name_text(&a), vec![1.0, 0.0]),
            (name_text(&b), vec![0.55, 0.835]),
            (words_text(&a), vec![0.0, 1.0]),
        ]
        .into();
        assert_eq!(alike(&[a, b], Some(&vectors)).values().len(), 1);
    }

    #[test]
    fn a_rule_is_named_by_what_the_passages_are_about() {
        let of = |a: Fact| {
            let b = fact(("x", "y", "2"), "b.md", 1);
            Pair::new(Why::Values, &a, &b, 1.0).rule()
        };
        let about = |aspect: &str| fact(("x", aspect, "1"), "a.md", 1);
        assert_eq!(of(about("cardinality")), "contradiction.cardinality");
        assert_eq!(of(about("trigger")), "contradiction.lifecycle");
        assert_eq!(of(about("who may write")), "contradiction.access");
        assert_eq!(of(about("max size")), "contradiction.value");
        let choice = with(about("choice"), Kind::Decision, InForce::Active);
        assert_eq!(of(choice), "contradiction.decision");
    }

    #[test]
    fn what_is_in_force_meets_what_was_replaced() {
        let gone = fact(("sql hop", "availability", "removed"), "DESIGN.md", 40);
        let facts = [
            fact(
                ("sql hop", "availability", "available"),
                "ADR/0001-a.md",
                157,
            ),
            with(gone, Kind::Constraint, InForce::Superseded),
            fact(("sql hop", "availability", "removed"), "DESIGN.md", 41),
        ];
        let found = alike(&facts, None).superseded();
        let lines: Vec<_> = found
            .iter()
            .map(|p| (p.sides[0].first_line, p.sides[1].first_line))
            .collect();
        assert_eq!(lines, [(157, 40), (41, 40)]);
    }

    #[test]
    fn a_proposal_is_taken_as_made_where_its_value_is_stated() {
        let proposed = fact(
            ("storage", "choice", "postgres with pgvector"),
            "ADR/0004-x.md",
            9,
        );
        let facts = [
            with(proposed, Kind::Decision, InForce::Proposed),
            fact(
                ("storage", "choice", "postgres pgvector cluster"),
                "DESIGN.md",
                3,
            ),
            fact(("storage", "choice", "sqlite"), "PRD.md", 5),
        ];
        let found = alike(&facts, None).taken_as_made();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].sides[0].path, "DESIGN.md");
    }

    #[test]
    fn vectors_of_any_length_are_multiplied_whole() {
        let a: Vec<f32> = vec![1.0; 19];
        assert!((closeness(&a, &a) - 19.0).abs() < f32::EPSILON);
        assert!(closeness(&a, &[]).abs() < f32::EPSILON);
    }
}
