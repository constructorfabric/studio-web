//! The jobs that ask a model, with a scripted one: what is asked, what of the
//! answers is taken and what the graph keeps.

mod common;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use common::memory::{Memory, now};
use common::{Files, files};
use serde_json::{Value, json};
use spec_graph_engine::explore::{
    self, fact_map, facts, matching_facts, neighbors, shared_concepts, subgraph,
};
use spec_graph_engine::index::{index, make_way};
use spec_graph_engine::judge::contradictions::contradictions;
use spec_graph_engine::judge::layer::{index_facts, keep_realization};
use spec_graph_engine::judge::realization::realization;
use spec_graph_engine::judge::review::{Change, changed_lines, review};
use spec_graph_engine::judge::{JobError, Model, NoReply, Question, Reply, Stop, Vectors};
use spec_graph_engine::rules::{Check, Gate, Scope, Settings, check, compare, graphs};
use spec_graph_engine::storage::{Direction, Row, Storage, StorageError};
use spec_graph_engine::stored;

/// Answers by what is asked; everything asked is kept.
struct Scripted<F> {
    answer: F,
    asked: RefCell<Vec<Question>>,
    kept: Cell<usize>,
    /// Steps told of before it is cancelled.
    patience: Cell<usize>,
}

impl<F: Fn(&Question) -> Option<Value>> Scripted<F> {
    fn new(answer: F) -> Self {
        Self {
            answer,
            asked: RefCell::default(),
            kept: Cell::new(0),
            patience: Cell::new(usize::MAX),
        }
    }

    fn count(&self, of: Job) -> usize {
        self.asked.borrow().iter().filter(|q| job(q) == of).count()
    }
}

impl<F: Fn(&Question) -> Option<Value>> Model for Scripted<F> {
    async fn ask(&self, question: &Question, _: u32) -> Result<Reply, NoReply> {
        self.asked.borrow_mut().push(question.clone());
        let text = (self.answer)(question).ok_or_else(|| NoReply::Failed("down".to_owned()))?;
        let model = "m-1".to_owned();
        let text = text
            .as_str()
            .map_or_else(|| text.to_string(), str::to_owned);
        Ok(Reply { text, model })
    }
    async fn keep(&self, _: &Question, _: &Reply) {
        self.kept.set(self.kept.get() + 1);
    }
    async fn vectors(&self, _: Vec<String>) -> Result<Option<Vectors>, Stop> {
        Ok(None)
    }
    fn near(&self) -> f32 {
        0.65
    }
    async fn step(&self, _: &str, _: usize, _: usize) -> bool {
        let left = self.patience.get();
        self.patience.set(left.saturating_sub(1));
        left > 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Job {
    Extract,
    Judge,
    Refute,
    Realize,
    Ask,
    Suggest,
}

fn job(q: &Question) -> Job {
    let starts = |s: &str| q.system.starts_with(s);
    if starts("You read software specification documents and list the facts") {
        Job::Extract
    } else if starts("You review two passages") {
        Job::Judge
    } else if starts("An automatic judge decided") {
        Job::Refute
    } else if starts("You review a software specification for one kind") {
        Job::Ask
    } else if starts("Two passages of a software specification contradict") {
        Job::Suggest
    } else {
        Job::Realize
    }
}

fn fact(value: &str, line: usize, quote: &str) -> Value {
    json!({"kind": "constraint", "subject": "Page", "aspect": "max size", "value": value,
           "status": "active", "line_start": line, "line_end": line, "quote": quote})
}

/// The page's size, as the lines shown state it.
fn page_size(q: &Question) -> Value {
    let stated = q.prompt.lines().filter_map(|l| {
        let (n, text) = l.split_once("| ")?;
        let value = text.strip_prefix("A page holds at most ")?;
        Some(fact(value.split(' ').next()?, n.parse().ok()?, text))
    });
    json!({"facts": stated.collect::<Vec<_>>()})
}

fn conflict(a: &str, b: &str) -> Value {
    json!({"conflict": true, "quote_a": a, "quote_b": b, "explanation": "200 is not 500",
           "confidence": "high"})
}

fn documents() -> Scope {
    Scope::Documents {
        project: "demo".to_owned(),
        folders: vec!["docs".to_owned()],
        gears: Vec::new(),
    }
}

fn checked(files: &Files) -> Check {
    check(files, &documents(), Settings::default()).unwrap()
}

fn indexed(files: &Files, storage: &Memory) {
    let places = graphs(files, &documents(), Settings::default()).unwrap();
    now(make_way(storage, &places, 1)).unwrap();
    for (place, graph) in places {
        now(index(storage, &place, graph, 1)).unwrap();
    }
}

const TWO_SIZES: [(&str, &str); 2] = [
    (
        "docs/DESIGN.md",
        "# Design\n## Pages\nA page holds at most 500 items.\n",
    ),
    (
        "docs/PRD.md",
        "# PRD\n## Limits\nA page holds at most 200 items.\n",
    ),
];

#[test]
fn a_contradiction_is_found_when_both_looks_confirm_it() {
    let docs = files(&TWO_SIZES);
    let m = Scripted::new(|q| {
        Some(match job(q) {
            Job::Extract => page_size(q),
            Job::Judge => conflict(
                "A page holds at most 500 items.",
                "A page holds at most 200 items.",
            ),
            _ => json!({"reconciled": "no", "quote": "", "explanation": ""}),
        })
    });
    let check = checked(&docs);
    let found = now(contradictions(&m, &docs, &documents(), &check, 60)).unwrap();
    assert_eq!((found.pairs, found.judged, found.undecided), (1, 1, 0));
    let [f] = &found.findings[..] else {
        panic!("{:?}", found.findings);
    };
    assert_eq!(f.rule, "contradiction.value");
    assert_eq!(f.gate, Gate::Advise);
    assert_eq!(f.model.as_deref(), Some("llm:m-1@contradiction-judge/2"));
    assert_eq!(f.subject, "page / max size: DESIGN.md:3 vs PRD.md:3");
    assert_eq!(f.message, "200 is not 500");
    let at: Vec<_> = f
        .locations
        .iter()
        .map(|l| (l.path.as_str(), l.first_line))
        .collect();
    assert_eq!(at, [("docs/DESIGN.md", 3), ("docs/PRD.md", 3)]);
}

#[test]
fn an_answer_counts_only_with_words_of_the_passage() {
    let docs = files(&TWO_SIZES);
    let judged = |answer: fn() -> Value, second: &'static str| {
        let m = Scripted::new(move |q| {
            Some(match job(q) {
                Job::Extract => page_size(q),
                Job::Judge => answer(),
                _ => json!({"reconciled": second, "quote": "A page holds at most 200 items.",
                            "explanation": "one is history"}),
            })
        });
        let found = now(contradictions(&m, &docs, &documents(), &checked(&docs), 60)).unwrap();
        (
            found.findings.len(),
            found.undecided,
            m.count(Job::Judge),
            m.count(Job::Refute),
        )
    };
    let made_up = || {
        conflict(
            "A page holds at most 900 items.",
            "A page holds at most 200 items.",
        )
    };
    let real = || {
        conflict(
            "A page holds at most 500 items.",
            "A page holds at most 200 items.",
        )
    };
    // asked again, told what is wrong, then left undecided
    assert_eq!(judged(made_up, "no"), (0, 1, 2, 0));
    assert_eq!(judged(real, "no"), (1, 0, 1, 1));
    assert_eq!(judged(real, "yes"), (0, 0, 1, 1));
    assert_eq!(judged(real, "unsure"), (0, 1, 1, 1));
}

#[test]
fn a_rule_turned_off_is_not_asked_about() {
    let mut docs = files(&TWO_SIZES);
    let off = r#"{"rules": [{"rule": "contradiction.value", "enabled": false}]}"#;
    docs.0
        .insert(".spec-quality.json".to_owned(), off.to_owned());
    let m = Scripted::new(|q| Some(page_size(q)));
    let found = now(contradictions(&m, &docs, &documents(), &checked(&docs), 60)).unwrap();
    assert_eq!((found.pairs, m.count(Job::Judge)), (0, 0));
}

#[test]
fn a_job_ends_when_it_is_cancelled_or_has_no_model() {
    let docs = files(&TWO_SIZES);
    let m = Scripted::new(|q| Some(page_size(q)));
    m.patience.set(2);
    let ended = now(contradictions(&m, &docs, &documents(), &checked(&docs), 60));
    assert!(matches!(ended, Err(JobError::Stopped(Stop::Cancelled))));

    struct Without;
    impl Model for Without {
        async fn ask(&self, _: &Question, _: u32) -> Result<Reply, NoReply> {
            Err(NoReply::Stopped(Stop::NoModel("no key".to_owned())))
        }
        async fn keep(&self, _: &Question, _: &Reply) {}
        async fn vectors(&self, _: Vec<String>) -> Result<Option<Vectors>, Stop> {
            Ok(None)
        }
        fn near(&self) -> f32 {
            0.65
        }
        async fn step(&self, _: &str, _: usize, _: usize) -> bool {
            true
        }
    }
    let ended = now(contradictions(
        &Without,
        &docs,
        &documents(),
        &checked(&docs),
        60,
    ));
    assert_eq!(ended.unwrap_err().to_string(), "no key");
}

#[test]
fn an_answer_cut_off_is_asked_for_in_halves() {
    let text: String = (1..=40)
        .map(|n| format!("A page holds at most {n} items.\n"))
        .collect();
    let docs = files(&[("docs/PRD.md", &text)]);
    let storage = Memory::default();
    indexed(&docs, &storage);
    // an answer has room for the facts of twenty lines
    let m = Scripted::new(|q| {
        let whole = page_size(q);
        if whole["facts"].as_array().unwrap().len() > 20 {
            return Some(json!("{\"facts\": [{\"kind\": \"constr"));
        }
        Some(whole)
    });
    let graph = checked(&docs).graph;
    let read = now(index_facts(&m, &storage, &docs, &documents(), &graph, 2)).unwrap();
    assert_eq!((read.facts, read.unread, read.pieces), (40, 0, 1));
    // the first answer is kept as well: the next run goes to the halves at once
    assert_eq!(m.kept.get(), m.asked.borrow().len());
}

#[test]
fn a_piece_no_answer_comes_for_goes_to_its_halves_at_once_the_next_time() {
    let text: String = (1..=40)
        .map(|n| format!("A page holds at most {n} items.\n"))
        .collect();
    let docs = files(&[("docs/PRD.md", &text)]);
    let storage = Memory::default();
    indexed(&docs, &storage);
    let graph = checked(&docs).graph;
    let run = |least: usize| {
        let m = Scripted::new(|q| {
            let whole = page_size(q);
            let facts = whole["facts"].as_array().unwrap().len();
            (least..=20).contains(&facts).then_some(whole)
        });
        let read = now(index_facts(&m, &storage, &docs, &documents(), &graph, 2)).unwrap();
        let asked = m.asked.borrow().len();
        (read.facts, read.unread, asked, m.kept.get())
    };
    // the whole twice, its halves once; that it was halved is kept with them
    assert_eq!(run(0), (40, 0, 4, 3));
    // a model that is away leaves nothing to be kept
    let (facts, unread, _, kept) = run(21);
    assert_eq!((facts, unread, kept), (0, 1, 0));
}

/// More concepts than the storage takes at once, then fewer: they are divided
/// anew, and no edge is left in a part of before.
#[test]
fn the_facts_and_concepts_of_a_large_project_are_written_in_parts() {
    let storage = Memory::default();
    for (at, (many, parts)) in [(2, 1), (11_000, 16), (1_500, 2), (2, 1)]
        .into_iter()
        .enumerate()
    {
        // each line of its own concept, which the heading names too
        let line = |n: usize| format!("## Thing{n}\n\nThing{n} holds {n} items.\n\n");
        let page = |of: usize| (0..many).filter(|n| n % 4 == of).map(line).collect();
        let pages: Vec<(String, String)> =
            (0..4).map(|i| (format!("docs/{i}.md"), page(i))).collect();
        let pages: Vec<(&str, &str)> = pages.iter().map(|(p, t)| (&**p, &**t)).collect();
        let docs = files(&pages);
        let m = Scripted::new(|q| {
            let stated = q.prompt.lines().filter_map(|l| {
                let (n, text) = l.split_once("| ")?;
                let (thing, rest) = text.split_once(" holds ")?;
                let mut said = fact(rest.split(' ').next()?, n.trim().parse().ok()?, text);
                said["subject"] = json!(thing);
                Some(said)
            });
            Some(json!({"facts": stated.collect::<Vec<_>>()}))
        });
        indexed(&docs, &storage);
        let graph = checked(&docs).graph;
        let generation = i64::try_from(at).unwrap() + 1;
        let read = now(index_facts(
            &m,
            &storage,
            &docs,
            &documents(),
            &graph,
            generation,
        ));
        assert_eq!(read.unwrap().facts, many);
        let tables = storage.tables();
        let of = |kind: &str| -> Vec<&Row> {
            let part = format!(".{kind}.v");
            let of = tables.rows.values();
            of.filter(|r| r.type_id.contains(&part)).collect()
        };
        assert_eq!((of("fact").len(), of("concept").len()), (many, many));
        let scopes: BTreeSet<&str> = of("concept")
            .iter()
            .map(|r| r.payload["scope"].as_str().unwrap())
            .collect();
        assert_eq!(scopes.len(), parts, "{many}: {scopes:?}");
        for kind in [".about.v", ".names.v"] {
            let of = tables.links.values();
            let of = of.filter(|(l, _)| l.type_id.contains(kind));
            assert_eq!(of.count(), many, "{kind}");
        }
    }
}

#[test]
fn facts_are_stored_with_their_sections_and_concepts_and_replaced() {
    let storage = Memory::default();
    let keys = |storage: &Memory, kind: &str| -> Vec<String> {
        let part = format!(".{kind}.v");
        let tables = storage.tables();
        let of = tables.rows.values().filter(|r| r.type_id.contains(&part));
        of.map(|r| r.key.clone()).collect()
    };
    let run = |docs: &Files, generation| {
        indexed(docs, &storage);
        let m = Scripted::new(|q| Some(page_size(q)));
        now(index_facts(
            &m,
            &storage,
            docs,
            &documents(),
            &checked(docs).graph,
            generation,
        ))
        .unwrap()
    };
    run(&files(&TWO_SIZES), 2);
    assert_eq!(keys(&storage, "fact").len(), 2);
    assert_eq!(keys(&storage, "concept"), ["concept:demo:page"]);
    let links: Vec<String> = storage
        .tables()
        .links
        .values()
        .map(|(l, _)| {
            let kind = spec_graph_engine::ontology::name(&l.type_id);
            format!("{kind} {} {}", l.src.split(':').next().unwrap(), l.dst)
        })
        .collect();
    for wanted in [
        "stated_in fact sec:docs/DESIGN.md#pages",
        "about fact concept:demo:page",
        "names sec concept:demo:page",
    ] {
        assert!(links.iter().any(|l| l == wanted), "{wanted} in {links:?}");
    }
    // each document's facts are written apart: the storage takes so many at once
    let scopes: Vec<String> = storage
        .tables()
        .rows
        .values()
        .filter(|r| r.type_id.contains(".fact.v") || r.type_id.contains(".concept.v"))
        .map(|r| r.payload["scope"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        scopes,
        [
            "concepts:demo",
            "facts:demo:docs/DESIGN.md",
            "facts:demo:docs/PRD.md"
        ]
    );
    // a concept is read with what each document says of it
    let read = now(facts(&storage, "concept:demo:page")).unwrap();
    assert_eq!(read.name.as_deref(), Some("Page"));
    let said: Vec<_> = read
        .facts
        .iter()
        .map(|f| {
            (
                f.path.as_str(),
                f.line,
                f.value.as_str(),
                f.section.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            (
                "docs/DESIGN.md",
                Some(3),
                "500",
                Some("sec:docs/DESIGN.md#pages")
            ),
            (
                "docs/PRD.md",
                Some(3),
                "200",
                Some("sec:docs/PRD.md#limits")
            ),
        ]
    );
    let named: Vec<_> = read.named_in.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(named, ["sec:docs/DESIGN.md#pages"]);
    // a question finds the facts themselves, with where they are stated
    let found = now(matching_facts(&storage, "max size", 10)).unwrap().facts;
    let mut values: Vec<_> = found
        .iter()
        .map(|f| (f.value.as_str(), f.path.as_str()))
        .collect();
    values.sort_unstable();
    assert_eq!(values, [("200", "docs/PRD.md"), ("500", "docs/DESIGN.md")]);
    assert!(found.iter().all(|f| f.section.is_some()));
    // and all are drawn with both their links
    let drawn: Vec<_> = now(fact_map(&storage))
        .unwrap()
        .facts
        .into_iter()
        .map(|f| (f.value, f.concept, f.section.unwrap()))
        .collect();
    let link = |value: &str, section: &str| {
        (
            value.to_owned(),
            "concept:demo:page".to_owned(),
            section.to_owned(),
        )
    };
    assert_eq!(
        drawn,
        [
            link("500", "sec:docs/DESIGN.md#pages"),
            link("200", "sec:docs/PRD.md#limits"),
        ]
    );
    // over the edges asked for alone: the concept, its facts and where they are
    let over = |edges: &[&str]| {
        let edges: Vec<String> = edges.iter().map(|e| (*e).to_owned()).collect();
        let found = now(subgraph(&storage, "concept:demo:page", 2, &[], &edges, 300)).unwrap();
        let mut kinds: Vec<_> = found
            .picture
            .edges
            .into_iter()
            .map(|e| e.edge_type)
            .collect();
        kinds.sort_unstable();
        kinds.dedup();
        (found.picture.nodes.len(), kinds)
    };
    assert_eq!(over(&["about"]).0, 3);
    assert_eq!(
        over(&["about", "stated_in"]),
        (5, vec!["about".to_owned(), "stated_in".to_owned()])
    );
    assert!(over(&[]).0 > 5);
    // and every edge of a type, wherever it is
    let all = |edges: &[&str], limit: usize| {
        let edges: Vec<String> = edges.iter().map(|e| (*e).to_owned()).collect();
        let found = now(explore::links(&storage, &edges, limit)).unwrap();
        let counts: Vec<_> = found.counts.into_iter().collect();
        let p = found.picture;
        (counts, p.edges.len(), p.nodes.len(), p.truncated)
    };
    let n = |edge: &str, count: usize| (edge.to_owned(), count);
    assert_eq!(all(&["about"], 300), (vec![n("about", 2)], 2, 3, false));
    let both = vec![n("about", 2), n("stated_in", 2)];
    assert_eq!(all(&["stated_in", "about"], 3), (both, 3, 4, true));
    assert_eq!(
        all(&["supersedes"], 300),
        (vec![n("supersedes", 0)], 0, 0, false)
    );
    let named = ["names".to_owned()];
    let at = now(neighbors(
        &storage,
        "concept:demo:page",
        Direction::Either,
        &named,
    ))
    .unwrap();
    assert_eq!(at.incoming.keys().collect::<Vec<_>>(), ["names"]);
    let shared = now(shared_concepts(&storage)).unwrap().concepts;
    assert_eq!(shared.len(), 1);
    assert_eq!((shared[0].facts, shared[0].documents.len()), (2, 2));
    // and a section with what it states
    let limits = now(facts(&storage, "sec:docs/PRD.md#limits")).unwrap();
    assert_eq!(limits.facts.len(), 1);
    assert_eq!(limits.facts[0].concept, "concept:demo:page");
    assert!(matches!(
        now(facts(&storage, "concept:demo:nothing")),
        Err(StorageError::Missing(_))
    ));
    run(&files(&TWO_SIZES[1..]), 3);
    // of one document only now
    assert!(now(shared_concepts(&storage)).unwrap().concepts.is_empty());
    assert_eq!(keys(&storage, "fact").len(), 1);
}

const IN_WORDS: [(&str, &str); 2] = [
    (
        "docs/a/PRD.md",
        "# PRD\n#### Review queue\n- [ ] `p1` - **ID**: `cpt-x-a-fr-queue`\n\nThe system MUST surface \
         accounts that need a decision.\n",
    ),
    (
        "docs/a/DESIGN.md",
        "# Design\n## Architecture Drivers\n| Requirement | Design Response |\n|---|---|\n| Surface what \
         needs attention | Review queue derived from the evidence |\n\n## Components\n#### Queue\n- [ ] \
         `p1` - **ID**: `cpt-x-a-component-queue`\n\nDerives the queue.\n",
    ),
];

#[test]
fn what_the_design_answers_in_words_is_settled_and_kept() {
    let docs = files(&IN_WORDS);
    let storage = Memory::default();
    indexed(&docs, &storage);
    let before = checked(&docs);
    let subject = "cpt-x-a-fr-queue";
    let of = |c: &Check| c.findings.iter().any(|f| f.subject == subject);
    assert!(of(&before));
    let run = |answer: Value, at: &str| {
        let m = Scripted::new(move |_| Some(answer.clone()));
        let found = now(realization(&m, &storage, &docs, &documents(), &before)).unwrap();
        now(keep_realization(&storage, &found, &before.graph, "abc", at)).unwrap();
        let judgments = now(stored::judgments(&storage)).unwrap();
        let settings = Settings {
            judgments: &judgments,
            ..Settings::default()
        };
        let after = check(&docs, &documents(), settings).unwrap();
        let model = after
            .findings
            .iter()
            .find(|f| f.subject == subject)
            .map(|f| f.model.clone());
        (found.asked.len(), judgments, model)
    };
    let quote = "Review queue derived from the evidence";
    let yes =
        json!({"realized": "yes", "design_elements": ["cpt-x-a-component-queue"], "quote": quote});
    let (asked, judgments, finding) = run(yes, "2026-12-23T09:00:00Z");
    assert_eq!((asked, judgments.len(), finding), (1, 1, None));
    assert_eq!(judgments[0].elements, ["cpt-x-a-component-queue"]);
    assert_eq!(judgments[0].path, "docs/a/DESIGN.md");
    // a no takes the place of the yes; one that cannot be checked leaves it
    let no = json!({"realized": "no", "design_elements": [], "quote": quote});
    let (_, judgments, finding) = run(no, "2026-12-23T10:00:00Z");
    assert_eq!((judgments.len(), judgments[0].realized), (1, false));
    assert_eq!(
        finding,
        Some(Some("llm:m-1@realization-judge/2".to_owned()))
    );
    let unknown = json!({"realized": "yes", "design_elements": ["made-up"], "quote": quote});
    let (_, judgments, _) = run(unknown, "2026-12-23T11:00:00Z");
    assert_eq!((judgments.len(), judgments[0].realized), (1, false));
}

#[test]
fn a_review_asks_about_what_the_change_brings() {
    let unrelated = "# Notes\n## One\nA page holds at most 200 items.\n";
    let base = files(&[
        TWO_SIZES[1],
        (
            "docs/DESIGN.md",
            "# Design\n## Pages\nA page holds at most 200 items.\n",
        ),
        ("docs/notes.md", unrelated),
    ]);
    let head = files(&[TWO_SIZES[1], TWO_SIZES[0], ("docs/notes.md", unrelated)]);
    let compared = compare(&base, &head, &documents(), Settings::default()).unwrap();
    let patch = "@@ -1,3 +1,3 @@\n # Design\n ## Pages\n-A page holds at most 200 items.\n+A page holds at most 500 \
                 items.";
    let lines = BTreeMap::from([("docs/DESIGN.md".to_owned(), changed_lines(patch))]);
    let m = Scripted::new(|q| {
        Some(match job(q) {
            Job::Extract => page_size(q),
            Job::Judge => {
                let first = if q.prompt.contains("Passage A: `docs/DESIGN.md`") {
                    (500, 200)
                } else {
                    (200, 500)
                };
                let says = |n| format!("A page holds at most {n} items.");
                conflict(&says(first.0), &says(first.1))
            }
            Job::Suggest => json!({"replacement": "A page holds at most 200 items."}),
            _ => json!({"reconciled": "no", "quote": "", "explanation": ""}),
        })
    });
    let scope = documents();
    let change = Change {
        base: &base,
        head: &head,
        scope: &scope,
        compared: &compared,
        lines: &lines,
    };
    let found = now(review(&m, change)).unwrap();
    // one candidate for two values of a slot, wherever they are repeated
    assert_eq!((found.pairs, found.judged, found.findings.len()), (1, 1, 1));
    let fix = found.findings[0].suggestion.as_ref().unwrap();
    assert_eq!(
        (fix.path.as_str(), fix.first_line, fix.text.as_str()),
        ("docs/DESIGN.md", 3, "A page holds at most 200 items.")
    );

    // the same two passages, with another line changed: not of this change
    let lines = BTreeMap::from([("docs/DESIGN.md".to_owned(), [1].into())]);
    let same = compare(&head, &head, &scope, Settings::default()).unwrap();
    let change = Change {
        base: &head,
        head: &head,
        scope: &scope,
        compared: &same,
        lines: &lines,
    };
    assert_eq!(now(review(&m, change)).unwrap().pairs, 0);
}

#[test]
fn an_old_disagreement_on_a_line_does_not_hide_the_changes_own() {
    let line = |size: u32, days: u32| {
        format!("# D\n## S\nA page holds at most {size} items. Orders are kept {days} days.\n")
    };
    let prd = line(200, 30);
    let (old, new) = (line(500, 30), line(500, 90));
    let base = files(&[("docs/PRD.md", &prd), ("docs/DESIGN.md", &old)]);
    let head = files(&[("docs/PRD.md", &prd), ("docs/DESIGN.md", &new)]);
    let scope = documents();
    let compared = compare(&base, &head, &scope, Settings::default()).unwrap();
    let lines = BTreeMap::from([("docs/DESIGN.md".to_owned(), [3].into())]);
    let m = Scripted::new(|q| {
        (job(q) == Job::Extract).then(|| {
            let shown = q
                .prompt
                .lines()
                .find_map(|l| l.split_once("3| "))
                .unwrap()
                .1;
            let (size, days) = shown.split_once(". ").unwrap();
            let number = |s: &str| {
                s.split(' ')
                    .find(|w| w.parse::<u32>().is_ok())
                    .unwrap()
                    .to_owned()
            };
            let mut kept = fact(&number(days), 3, days);
            kept["subject"] = json!("Order");
            kept["aspect"] = json!("kept for");
            json!({"facts": [fact(&number(size), 3, size), kept]})
        })
    });
    let change = Change {
        base: &base,
        head: &head,
        scope: &scope,
        compared: &compared,
        lines: &lines,
    };
    assert_eq!(now(review(&m, change)).unwrap().pairs, 1);
}

#[test]
fn a_repositorys_own_question_is_asked_of_what_changed() {
    let rule = json!({"rules": [{
        "id": "gts.cf.ns.spec.rule.v1~acme.docs.rules.vague.v1", "rule": "prd.vague",
        "title": "A vague section", "kind": "node-judge", "gate": "advise",
        "selector": {"node": "section", "where": {"level": 2}}, "question": "Is it vague?"
    }]});
    let with = |text: &str| {
        let mut out = files(&[("docs/PRD.md", text)]);
        out.0
            .insert(".spec-quality.json".to_owned(), rule.to_string());
        out
    };
    let base = with("# PRD\n## One\nExactly one.\n## Two\nExactly two.\n");
    let head = with("# PRD\n## One\nExactly one.\n## Two\nSome.\n");
    let scope = documents();
    let compared = compare(&base, &head, &scope, Settings::default()).unwrap();
    assert!(
        compared.head.problems.is_empty(),
        "{:?}",
        compared.head.problems
    );
    let lines = BTreeMap::from([("docs/PRD.md".to_owned(), [5].into())]);
    let m = Scripted::new(|q| {
        Some(match job(q) {
            Job::Ask => json!({"answer": "yes", "reason": "It gives no number."}),
            _ => json!({"facts": []}),
        })
    });
    let change = Change {
        base: &base,
        head: &head,
        scope: &scope,
        compared: &compared,
        lines: &lines,
    };
    let found = now(review(&m, change)).unwrap();
    assert_eq!(m.count(Job::Ask), 1);
    let [f] = &found.findings[..] else {
        panic!("{:?}", found.findings)
    };
    assert_eq!(
        (f.rule.as_str(), f.message.as_str()),
        ("prd.vague", "It gives no number.")
    );
    assert_eq!(
        (f.locations[0].first_line, f.model.as_deref()),
        (4, Some("llm:m-1@prd.vague"))
    );
}

#[test]
fn a_models_finding_says_so_in_the_graph() {
    let docs = files(&TWO_SIZES);
    let storage = Memory::default();
    indexed(&docs, &storage);
    let m = Scripted::new(|q| {
        Some(match job(q) {
            Job::Extract => page_size(q),
            Job::Judge => conflict(
                "A page holds at most 500 items.",
                "A page holds at most 200 items.",
            ),
            _ => json!({"reconciled": "no"}),
        })
    });
    let check = checked(&docs);
    let found = now(contradictions(&m, &docs, &documents(), &check, 60)).unwrap();
    let kept = spec_graph_engine::index::Found {
        findings: &found.findings,
        label: "demo/contradictions",
        revision: "abc",
        at: "2026-12-23T09:00:00Z",
    };
    now(spec_graph_engine::index::keep_findings(
        &storage,
        kept,
        &check.graph,
        &check.registry,
    ))
    .unwrap();
    let kind = spec_graph_engine::ontology::ontology().nodes["finding"]
        .id
        .clone();
    let rows = now(storage.nodes(&kind)).unwrap();
    let says = &rows[0].payload;
    assert_eq!(
        says["provenance"]["method"],
        "llm-judge:contradiction.value"
    );
    assert_eq!(says["provenance"]["model"], "llm:m-1@contradiction-judge/2");
    // the screens show it while both passages read so
    let model = now(stored::model_findings(&storage)).unwrap();
    let (shown, _) = stored::still_true(model.clone(), &docs, &Default::default()).unwrap();
    assert_eq!(shown.len(), 1);
    let (_, figures) =
        stored::still_true(model, &files(&TWO_SIZES[1..]), &Default::default()).unwrap();
    assert_eq!((figures.shown, figures.stale), (0, 1));
}
