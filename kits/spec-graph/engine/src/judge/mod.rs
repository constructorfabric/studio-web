//! The jobs that ask a model.
//!
//! A model proposes and never decides alone: the engine picks what to ask of
//! the graph and the documents, and takes an answer only when it can check it
//! (a quote stands in the text word for word, an id is one it was shown). What
//! cannot be checked is dropped or left unknown. A finding that rests on an
//! answer names the model and advises.
//!
//! - [`facts`]: the values the documents give to things;
//! - [`pairs`]: pairs of passages that may disagree;
//! - [`contradictions`]: which of them do;
//! - [`realization`]: what the design says in prose of a
//!   requirement: whether it answers it, and whether that is built;
//! - [`review`]: the same for what a change brings, with the repository's own
//!   questions.

pub mod contradictions;
mod design;
pub mod facts;
mod kinds;
pub mod layer;
mod notes;
pub mod pairs;
mod rank;
pub mod realization;
mod refute;
pub mod review;
mod suggest;

use std::collections::HashMap;
use std::future::Future;

use futures_util::{StreamExt, stream};
use serde::de::DeserializeOwned;

use crate::project::{ProjectError, Repository};
use crate::storage::StorageError;

/// Questions waiting for an answer at once.
const AT_ONCE: usize = 8;
/// Times one question is asked while its answer cannot be used.
const ATTEMPTS: u32 = 2;

/// One question to a model, answered whole.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Question {
    pub system: String,
    pub prompt: String,
    /// The most tokens an answer may take, a model's reasoning included.
    pub max_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
    /// The model that answered.
    pub model: String,
}

/// Why a question has no reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoReply {
    /// This once: the job goes on without it.
    Failed(String),
    /// Nor will the next: the job ends.
    Stopped(Stop),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Somebody asked to.
    Cancelled,
    /// No key, or a provider that answers nothing: the words to show.
    NoModel(String),
}

/// Why a job ended early.
#[derive(Debug)]
pub enum JobError {
    Stopped(Stop),
    Project(ProjectError),
    Storage(StorageError),
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stopped(Stop::Cancelled) => f.write_str("cancelled"),
            Self::Stopped(Stop::NoModel(why)) => f.write_str(why),
            Self::Project(e) => e.fmt(f),
            Self::Storage(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for JobError {}
impl From<Stop> for JobError {
    fn from(e: Stop) -> Self {
        Self::Stopped(e)
    }
}
impl From<ProjectError> for JobError {
    fn from(e: ProjectError) -> Self {
        Self::Project(e)
    }
}
impl From<StorageError> for JobError {
    fn from(e: StorageError) -> Self {
        Self::Storage(e)
    }
}

/// A vector of length one; closeness is the product of two.
pub type Vectors = HashMap<String, Vec<f32>>;

/// What a job needs of whoever runs it: a model, vectors, and to be followed.
pub trait Model {
    /// The first `attempt` may be answered from what [`Self::keep`] kept.
    fn ask(
        &self,
        question: &Question,
        attempt: u32,
    ) -> impl Future<Output = Result<Reply, NoReply>>;

    /// The reply was read: the same question need not be asked again.
    fn keep(&self, question: &Question, reply: &Reply) -> impl Future<Output = ()>;

    /// A vector for each text; `None` where nothing makes them. Then facts are
    /// paired by their names alone.
    fn vectors(&self, texts: Vec<String>) -> impl Future<Output = Result<Option<Vectors>, Stop>>;

    /// How close (0 to 1) the names of two facts are when a changed one may be
    /// about the same thing. Each embedding model has a scale of its own.
    fn near(&self) -> f32;

    /// Told of each step; false: the job is to end.
    fn step(&self, stage: &str, done: usize, of: usize) -> impl Future<Output = bool>;
}

/// An answer that could be used, and the model that gave it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Answer<T> {
    pub says: T,
    pub model: String,
}

pub(crate) async fn step<M: Model>(m: &M, stage: &str, done: usize, of: usize) -> Result<(), Stop> {
    if m.step(stage, done, of).await {
        Ok(())
    } else {
        Err(Stop::Cancelled)
    }
}

/// Asks until `check` takes the answer; `None` when it takes none. `check`
/// says what is wrong with one, and the model is told.
pub(crate) async fn ask<M, A, T>(
    m: &M,
    question: &Question,
    check: impl Fn(A) -> Result<T, String>,
) -> Result<Option<Answer<T>>, Stop>
where
    M: Model,
    A: DeserializeOwned,
{
    let mut refused: Option<String> = None;
    for attempt in 0..ATTEMPTS {
        let again = refused.as_ref().map(|why| Question {
            prompt: format!(
                "{}\n\nYour answer before this one could not be used: {why}. Answer again, in the \
                 shape asked for.",
                question.prompt
            ),
            ..question.clone()
        });
        let reply = match m.ask(again.as_ref().unwrap_or(question), attempt).await {
            Ok(reply) => reply,
            Err(NoReply::Failed(_)) => continue,
            Err(NoReply::Stopped(stop)) => return Err(stop),
        };
        match read(&reply.text).and_then(&check) {
            Ok(says) => {
                m.keep(question, &reply).await;
                return Ok(Some(Answer {
                    says,
                    model: reply.model,
                }));
            }
            Err(why) => refused = Some(why),
        }
    }
    Ok(None)
}

/// The JSON in an answer: models put it in a code fence, or a sentence before it.
pub(crate) fn read<A: DeserializeOwned>(text: &str) -> Result<A, String> {
    let from = text.find('{').ok_or("no JSON in it")?;
    let to = text.rfind('}').filter(|to| *to > from);
    let json = &text[from..=to.ok_or("its JSON is cut off")?];
    serde_json::from_str(json).map_err(|e| format!("its JSON cannot be read ({e})"))
}

/// Does `work` for every item, a few at once, in their order; `stage` counts them.
pub(crate) async fn each<M, I, T, E, F>(
    m: &M,
    stage: &str,
    items: Vec<I>,
    work: impl Fn(I) -> F,
) -> Result<Vec<T>, E>
where
    M: Model,
    E: From<Stop>,
    F: Future<Output = Result<T, E>>,
{
    let of = items.len();
    step(m, stage, 0, of).await?;
    let work = &work;
    let numbered = items
        .into_iter()
        .enumerate()
        .map(|(i, item)| async move { work(item).await.map(|done| (i, done)) });
    let mut going = stream::iter(numbered).buffer_unordered(AT_ONCE);
    let mut out = Vec::with_capacity(of);
    while let Some(done) = going.next().await {
        out.push(done?);
        step(m, stage, out.len(), of).await?;
    }
    out.sort_by_key(|(i, _)| *i);
    Ok(out.into_iter().map(|(_, done)| done).collect())
}

/// A prompt, `with` put before its last but one part: the rule about quotes.
pub(crate) fn amended(system: &str, with: &str) -> String {
    let at = "\n\nquote_a and quote_b";
    system.replacen(at, &format!("\n\n{}{at}", with.trim_end()), 1)
}

/// Text as a quote is compared: without markup and spacing.
pub(crate) fn plain(text: &str) -> String {
    let text: String = text.chars().filter(|c| !"*`|_".contains(*c)).collect();
    words(&text)
}

pub(crate) fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Text as a quote from a table is compared: its markup is no content, and a
/// quote may span two rows.
fn unmarked(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if "`*|#".contains(c) { ' ' } else { c })
        .collect();
    words(&text).to_lowercase()
}

/// The documents of one place.
pub(crate) struct Texts<'r> {
    pub repository: &'r dyn Repository,
    known: std::cell::RefCell<HashMap<String, std::rc::Rc<str>>>,
}

impl<'r> Texts<'r> {
    pub fn of(repository: &'r dyn Repository) -> Self {
        Self {
            repository,
            known: std::cell::RefCell::default(),
        }
    }

    /// A file's text; empty when there is none.
    pub fn read(&self, path: &str) -> Result<std::rc::Rc<str>, ProjectError> {
        if let Some(text) = self.known.borrow().get(path) {
            return Ok(text.clone());
        }
        let text = crate::rules::read_file(self.repository, path)?.unwrap_or_default();
        let text: std::rc::Rc<str> = text.into();
        self.known
            .borrow_mut()
            .insert(path.to_owned(), text.clone());
        Ok(text)
    }

    /// A line of a file; empty when there is none.
    pub fn line(&self, path: &str, line: usize) -> String {
        let text = self.read(path).unwrap_or_else(|_| "".into());
        let line = line
            .checked_sub(1)
            .and_then(|i| crate::text::lines(&text).nth(i));
        line.unwrap_or("").to_owned()
    }

    /// The Markdown files under folders, in order.
    pub fn documents(&self, folders: &[String]) -> Vec<String> {
        let within = |p: &String, folder: &str| {
            folder.is_empty()
                || folder == "."
                || p.strip_prefix(folder).is_some_and(|r| r.starts_with('/'))
        };
        let under = |p: &String| {
            p.ends_with(".md") && folders.iter().any(|f| within(p, f.trim_end_matches('/')))
        };
        let mut out: Vec<String> = self.repository.files().into_iter().filter(under).collect();
        out.sort();
        out
    }
}

/// Lines with their numbers, as a model is shown them.
pub(crate) fn numbered(lines: &[&str], from: usize, to: usize) -> String {
    let shown = lines.iter().enumerate().take(to).skip(from - 1);
    shown.map(|(i, l)| format!("{}| {l}\n", i + 1)).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn an_answer_is_found_in_what_a_model_puts_around_it() {
        for text in [
            r#"{"a": 1}"#,
            "```json\n{\"a\": 1}\n```",
            "Here it is: {\"a\": 1}\nDone.",
        ] {
            assert_eq!(read::<Value>(text), Ok(json!({"a": 1})), "{text}");
        }
        assert!(read::<Value>("no").is_err());
        assert_eq!(
            read::<Value>(r#"{"a": ["#),
            Err("its JSON is cut off".to_owned())
        );
    }

    #[test]
    fn a_rule_goes_before_what_is_said_of_quotes() {
        let judge = include_str!("prompts/judge.txt");
        let with = amended(judge, "A RULE.\n");
        assert!(with.contains("as in force.\n\nA RULE.\n\nquote_a and quote_b"));
    }
}
