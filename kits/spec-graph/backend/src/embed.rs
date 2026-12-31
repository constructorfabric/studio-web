//! Vectors for the models' jobs: graph-storage keeps its embedding model to
//! itself, so the kit has one of its own, loaded by the first job that needs
//! it and let go with the last.

use std::sync::{Arc, Weak};
use std::time::Duration;

use anyhow::Context;
use graph_storage_sdk::models::RemainingBudget;
use graph_storage_sdk::plugin_api::{EmbedRequest, EmbeddingProviderV1};
use onnx_embedding_plugin::{OnnxEmbeddingProvider, OnnxProviderConfig};
use remote_embedding_plugin::{RemoteEmbeddingProvider, RemoteProviderConfig};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::config::{EmbeddingProvider, SpecGraphConfig};

/// Texts embedded with one call.
pub const BATCH: usize = 64;
/// The longest one call may take.
const PATIENCE: Duration = Duration::from_mins(2);

pub struct Embedders {
    config: SpecGraphConfig,
    loaded: Mutex<Option<Weak<Embedder>>>,
}

impl Embedders {
    pub fn new(config: SpecGraphConfig) -> Self {
        Self {
            config,
            loaded: Mutex::new(None),
        }
    }

    /// `None` where the deployment has none.
    pub async fn get(&self) -> anyhow::Result<Option<Arc<Embedder>>> {
        let mut loaded = self.loaded.lock().await;
        if let Some(ready) = loaded.as_ref().and_then(Weak::upgrade) {
            return Ok(Some(ready));
        }
        let c = &self.config;
        let provider: Box<dyn EmbeddingProviderV1> = match c.embedding_provider {
            EmbeddingProvider::Fake => return Ok(None),
            EmbeddingProvider::Onnx => {
                let files =
                    OnnxProviderConfig::new(&c.embedding_model_path, &c.embedding_tokenizer_path);
                let model = OnnxEmbeddingProvider::load(files).await;
                Box::new(model.context("the embedding model cannot be loaded")?)
            }
            EmbeddingProvider::Remote => {
                let (url, model) = (&c.embedding_remote_base_url, &c.embedding_remote_model);
                let mut config = RemoteProviderConfig::new(url, model);
                let key = std::env::var(&c.embedding_remote_api_key_env).unwrap_or_default();
                if !key.trim().is_empty() {
                    config = config.with_api_key(key.trim());
                }
                let remote = RemoteEmbeddingProvider::new(config);
                Box::new(remote.context("the embedding endpoint cannot be used")?)
            }
        };
        let ready = Arc::new(Embedder(provider));
        *loaded = Some(Arc::downgrade(&ready));
        Ok(Some(ready))
    }
}

pub struct Embedder(Box<dyn EmbeddingProviderV1>);

impl Embedder {
    /// Vectors of one space only are compared.
    pub fn space(&self) -> &str {
        &self.0.embedding_space().identity_hash
    }

    /// How close the names of two facts are when they may be about one thing:
    /// measured for each model.
    pub fn near(&self) -> f32 {
        near(&self.0.embedding_space().model_artifact, self.0.dimension())
    }

    /// A vector of length one for each text.
    pub async fn embed(
        &self,
        inputs: Vec<String>,
        cancel: CancellationToken,
    ) -> anyhow::Result<Vec<Vec<f32>>> {
        let budget = RemainingBudget::starting_now(PATIENCE);
        let request = EmbedRequest {
            inputs,
            budget,
            cancel,
        };
        let made = self.0.embed(request).await?;
        Ok(made.vectors.into_iter().map(of_length_one).collect())
    }
}

fn near(model: &str, dimension: u32) -> f32 {
    let model = model.to_lowercase();
    if model.contains("text-embedding-3") {
        0.60
    // the file is called `model.onnx` in every deployment
    } else if model.contains("minilm") || (model.contains("onnx") && dimension == 384) {
        0.65
    } else {
        0.75
    }
}

fn of_length_one(mut vector: Vec<f32>) -> Vec<f32> {
    let length = vector.iter().map(|n| n * n).sum::<f32>().sqrt();
    if length > 0.0 {
        vector.iter_mut().for_each(|n| *n /= length);
    }
    vector
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vector_is_made_of_length_one() {
        assert_eq!(of_length_one(vec![3.0, 4.0]), [0.6, 0.8]);
        assert_eq!(of_length_one(vec![0.0, 0.0]), [0.0, 0.0]);
    }

    #[test]
    fn each_model_has_its_own_measure_of_near() {
        for (model, dimension, expected) in [
            ("text-embedding-3-small@remote", 384, 0.60),
            ("model.onnx@sha256:0a1b", 384, 0.65),
            ("another", 1024, 0.75),
        ] {
            assert!((near(model, dimension) - expected).abs() < f32::EPSILON);
        }
    }

    #[tokio::test]
    async fn a_deployment_without_a_model_has_no_vectors() {
        let none = Embedders::new(SpecGraphConfig::default());
        assert!(none.get().await.unwrap().is_none());
        let missing = SpecGraphConfig {
            embedding_provider: EmbeddingProvider::Onnx,
            embedding_model_path: "/nowhere/model.onnx".into(),
            ..SpecGraphConfig::default()
        };
        assert!(Embedders::new(missing).get().await.is_err());
    }
}
