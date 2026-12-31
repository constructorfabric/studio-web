//! `gears.studio-spec-graph.config`: who makes the vectors facts are paired
//! by. The kit's config files name the same variables as graph-storage's, so
//! one deployment has one embedding model.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EmbeddingProvider {
    /// None: facts are paired by their names alone.
    #[default]
    Fake,
    /// A model file, in this process.
    Onnx,
    /// An OpenAI-compatible `/embeddings` endpoint.
    Remote,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SpecGraphConfig {
    pub embedding_provider: EmbeddingProvider,
    pub embedding_model_path: String,
    pub embedding_tokenizer_path: String,
    pub embedding_remote_base_url: String,
    pub embedding_remote_model: String,
    /// The variable that holds its key.
    pub embedding_remote_api_key_env: String,
}

impl Default for SpecGraphConfig {
    fn default() -> Self {
        Self {
            embedding_provider: EmbeddingProvider::default(),
            embedding_model_path: String::new(),
            embedding_tokenizer_path: String::new(),
            embedding_remote_base_url: "https://api.openai.com/v1".to_owned(),
            embedding_remote_model: "text-embedding-3-small".to_owned(),
            embedding_remote_api_key_env: "STUDIO_EMBED_API_KEY".to_owned(),
        }
    }
}
