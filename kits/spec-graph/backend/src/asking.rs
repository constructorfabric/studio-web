//! The model the engine's jobs ask: a person's, on the key they chose
//! (`ModelProviders`), with what it said before kept for the project.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use spec_graph_engine::judge::{Model, NoReply, Question, Reply, Stop, Vectors};
use studio_kit_ports::models::{CompletionError, CompletionRequest, KeyOption, ModelProviders};
use tokio_util::sync::CancellationToken;
use toolkit_security::SecurityContext;
use tracing::warn;
use uuid::Uuid;

use crate::embed::{BATCH, Embedder};
use crate::store::Store;
use crate::work::Follow;

/// The longest one answer is waited for.
const PATIENCE: Duration = Duration::from_mins(5);
/// How long to wait before a question is sent again.
const AGAIN: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(10)];
/// Questions in a row left without an answer before a job gives up.
const GIVE_UP: u32 = 6;
/// What a provider refuses once it refuses always.
const REFUSALS: [&str; 5] = [" 400 ", " 401 ", " 402 ", " 403 ", " 404 "];

/// A run's stage, and whether it was asked to stop.
#[derive(Default)]
pub struct Progress {
    pub cancel: CancellationToken,
    at: Mutex<Option<Value>>,
}

impl Progress {
    /// Where the run is, once for each change.
    pub fn take(&self) -> Option<Value> {
        self.at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn told(&self, stage: &str, done: usize, of: usize) -> bool {
        let at = match (stage, of) {
            // zero of zero: all of it was made before
            ("embeddings", _) | (_, 1..) => json!({"stage": stage, "done": done, "total": of}),
            _ => json!({"stage": stage, "done": null, "total": null}),
        };
        *self.at.lock().unwrap_or_else(PoisonError::into_inner) = Some(at);
        !self.cancel.is_cancelled()
    }
}

#[async_trait::async_trait]
impl Follow for Progress {
    async fn step(&self, stage: &str, done: usize, of: usize) -> bool {
        self.told(stage, done, of)
    }
}

pub struct Asking {
    pub providers: Arc<dyn ModelProviders>,
    pub ctx: SecurityContext,
    pub key: KeyOption,
    pub store: Store,
    pub project: Uuid,
    /// `None`: this job, or the deployment, has none.
    pub embedder: Option<Arc<Embedder>>,
    pub progress: Arc<Progress>,
    pub luck: Luck,
}

/// How the provider has answered so far.
#[derive(Default)]
pub struct Luck {
    answered: Cell<bool>,
    failures: Cell<u32>,
    last: RefCell<String>,
}

impl Luck {
    fn good(&self) {
        self.answered.set(true);
        self.failures.set(0);
    }

    /// Why nothing sent was answered, where nothing was.
    pub fn none(&self) -> Option<String> {
        let last = self.last.borrow();
        let silent = !self.answered.get() && !last.is_empty();
        silent.then(|| format!("the model does not answer: {last}"))
    }

    /// `always`: the provider would say the same again.
    fn bad(&self, why: String, always: bool) -> NoReply {
        self.failures.set(self.failures.get() + 1);
        self.last.replace(why.clone());
        let hopeless = always && !self.answered.get();
        if hopeless || self.failures.get() >= GIVE_UP {
            let why = format!("the model does not answer: {why}");
            return NoReply::Stopped(Stop::NoModel(why));
        }
        NoReply::Failed(why)
    }
}

fn hash(parts: &[&str]) -> String {
    let mut out = Sha256::new();
    for part in parts {
        out.update(part.as_bytes());
        out.update([0]);
    }
    out.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl Asking {
    /// A question put to one model.
    fn id(&self, q: &Question) -> String {
        hash(&[
            &self.key.provider,
            self.key.model.as_deref().unwrap_or(""),
            &q.max_tokens.to_string(),
            &q.system,
            &q.prompt,
        ])
    }

    async fn send(&self, request: &CompletionRequest) -> Result<Reply, NoReply> {
        let mut waits = AGAIN.iter();
        loop {
            let answer = self
                .providers
                .complete_on(&self.ctx, request, Some(&self.key.id));
            let why = match tokio::time::timeout(PATIENCE, answer).await {
                Ok(Ok(said)) => {
                    self.luck.good();
                    return Ok(Reply {
                        text: said.text,
                        model: said.model,
                    });
                }
                Ok(Err(CompletionError::NoKey(why))) => {
                    return Err(NoReply::Stopped(Stop::NoModel(why)));
                }
                Ok(Err(CompletionError::Failed(e))) => format!("{e:#}"),
                Err(_) => "no answer in time".to_owned(),
            };
            let always = REFUSALS.iter().any(|r| why.contains(r));
            match waits.next().filter(|_| !always) {
                Some(wait) => tokio::time::sleep(*wait).await,
                None => return Err(self.luck.bad(why, always)),
            }
        }
    }

    async fn embedded(
        &self,
        embedder: &Embedder,
        texts: Vec<String>,
    ) -> anyhow::Result<Option<Vectors>> {
        let texts: BTreeMap<String, String> = texts.into_iter().map(|t| (hash(&[&t]), t)).collect();
        let ids: Vec<String> = texts.keys().cloned().collect();
        let space = embedder.space();
        let mut known = self.store.vectors(self.project, space, &ids).await?;
        let missing: Vec<(&String, &String)> = texts
            .iter()
            .filter(|(id, _)| !known.contains_key(*id))
            .collect();
        let (mut done, of) = (0, missing.len());
        for some in missing.chunks(BATCH) {
            if !self.progress.told("embeddings", done, of) {
                return Ok(None);
            }
            let inputs = some.iter().map(|(_, text)| (*text).clone()).collect();
            let made = embedder
                .embed(inputs, self.progress.cancel.child_token())
                .await?;
            let ids = some.iter().map(|(id, _)| (*id).clone());
            let made: Vec<(String, Vec<f32>)> = ids.zip(made).collect();
            self.store.keep_vectors(self.project, space, &made).await?;
            done += some.len();
            known.extend(made);
        }
        if !self.progress.told("embeddings", done, of) {
            return Ok(None);
        }
        let by_text = texts.into_iter().filter_map(|(id, text)| {
            let vector = known.remove(&id)?;
            Some((text, vector))
        });
        Ok(Some(by_text.collect()))
    }
}

impl Model for Asking {
    async fn ask(&self, question: &Question, attempt: u32) -> Result<Reply, NoReply> {
        if attempt == 0 {
            match self.store.answer(self.project, &self.id(question)).await {
                Ok(Some((text, model))) => return Ok(Reply { text, model }),
                Ok(None) => {}
                Err(error) => {
                    warn!("studio-spec-graph: the answers kept cannot be read: {error:#}")
                }
            }
        }
        let request = CompletionRequest {
            system: question.system.clone(),
            prompt: question.prompt.clone(),
            max_tokens: question.max_tokens,
        };
        tokio::select! {
            () = self.progress.cancel.cancelled() => Err(NoReply::Stopped(Stop::Cancelled)),
            reply = self.send(&request) => reply,
        }
    }

    async fn keep(&self, question: &Question, reply: &Reply) {
        let id = self.id(question);
        let (text, model) = (&reply.text, &reply.model);
        let kept = self.store.keep_answer(self.project, &id, text, model);
        if let Err(error) = kept.await {
            warn!("studio-spec-graph: an answer was not kept: {error:#}");
        }
    }

    async fn vectors(&self, texts: Vec<String>) -> Result<Option<Vectors>, Stop> {
        let Some(embedder) = &self.embedder else {
            return Ok(None);
        };
        match self.embedded(embedder, texts).await {
            Ok(None) => Err(Stop::Cancelled),
            Ok(made) => Ok(made),
            Err(_) if self.progress.cancel.is_cancelled() => Err(Stop::Cancelled),
            Err(e) => Err(Stop::NoModel(format!(
                "the facts' names could not be embedded: {e:#}"
            ))),
        }
    }

    fn near(&self) -> f32 {
        self.embedder.as_ref().map_or(1.0, |e| e.near())
    }

    async fn step(&self, stage: &str, done: usize, of: usize) -> bool {
        self.progress.told(stage, done, of)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_that_never_answered_is_said_to() {
        let luck = Luck::default();
        assert_eq!(luck.none(), None);
        let _ = luck.bad("no answer in time".into(), false);
        let why = "the model does not answer: no answer in time";
        assert_eq!(luck.none().as_deref(), Some(why));
        luck.good();
        assert_eq!(luck.none(), None);
    }

    #[test]
    fn a_provider_that_never_answered_is_given_up_at_once() {
        let stopped = |r| matches!(r, NoReply::Stopped(Stop::NoModel(_)));
        let luck = Luck::default();
        assert!(stopped(luck.bad("acme 401 Unauthorized".into(), true)));
        let luck = Luck::default();
        luck.good();
        for _ in 1..GIVE_UP {
            assert!(!stopped(luck.bad("acme 401 Unauthorized".into(), true)));
        }
        luck.good();
        for _ in 1..GIVE_UP {
            assert!(!stopped(luck.bad("acme 503".into(), false)));
        }
        assert!(stopped(luck.bad("acme 503".into(), false)));
    }

    #[test]
    fn progress_is_told_once_and_ends_with_a_cancel() {
        let progress = Progress::default();
        assert!(progress.told("facts", 2, 5));
        let at = json!({"stage": "facts", "done": 2, "total": 5});
        assert_eq!((progress.take(), progress.take()), (Some(at), None));
        assert!(progress.told("rules", 0, 0));
        assert_eq!(progress.take().unwrap()["done"], Value::Null);
        assert!(progress.told("embeddings", 0, 0));
        assert_eq!(progress.take().unwrap()["total"], 0);
        progress.cancel.cancel();
        assert!(!progress.told("facts", 3, 5));
    }
}
