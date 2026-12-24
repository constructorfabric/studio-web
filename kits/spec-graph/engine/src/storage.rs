//! Where the graph is kept between runs: what the engine asks of graph-storage.
//!
//! The kit's gear implements [`Storage`] over graph-storage for one project and
//! the person or service asking.

use std::future::Future;

use crate::graph::Payload;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: String,
    pub type_id: String,
    pub name: Option<String>,
    pub payload: Payload,
}

/// An edge as a walk returns it: [`Storage::edge`] gives what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub key: String,
    pub type_id: String,
    pub src: String,
    pub dst: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewEdge {
    pub type_id: String,
    pub src: String,
    pub dst: String,
    /// Tells apart edges of one type between the same ends.
    pub discriminator: Option<String>,
    pub payload: Payload,
}

/// Rows with this value in their payload's `scope` that a batch does not bring
/// are removed with their static edges, and so are the static edges only an
/// earlier batch of the scope brought. A row some analysis edge still ends at
/// stays, without its static edges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replace {
    pub scope: String,
    /// Greater than that of the last batch of the scope, such as the time in
    /// milliseconds.
    pub generation: i64,
}

/// Written whole or not at all. An edge may end at a key nothing has: the
/// storage keeps a phantom there.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Batch {
    pub nodes: Vec<Row>,
    pub edges: Vec<NewEdge>,
    pub replace: Option<Replace>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
    #[default]
    Either,
}

impl Direction {
    /// From a request: `incoming`, `out`; anything else is both.
    #[must_use]
    pub fn named(name: &str) -> Self {
        match name {
            "in" | "incoming" => Self::In,
            "out" | "outgoing" => Self::Out,
            _ => Self::Either,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walk {
    pub seeds: Vec<String>,
    pub depth: u8,
    pub direction: Direction,
    /// Ids of the types to follow; all when empty.
    pub edge_types: Vec<String>,
    /// Ids of the types to return besides the seeds, with the edges between
    /// them; all when empty. The walk goes through every node, and
    /// `max_nodes` counts them all.
    pub node_types: Vec<String>,
    pub max_nodes: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Walked {
    /// The seeds among them.
    pub nodes: Vec<Row>,
    pub edges: Vec<Link>,
    /// There was more.
    pub truncated: bool,
}

#[derive(Debug)]
pub enum StorageError {
    /// Nothing has the key.
    Missing(String),
    /// A batch took too long: a smaller one may do.
    OutOfTime,
    Other(Box<dyn std::error::Error + Send + Sync>),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(key) => write!(f, "`{key}` is not in the graph"),
            Self::OutOfTime => f.write_str("the graph storage ran out of time"),
            Self::Other(e) => write!(f, "the graph storage: {e}"),
        }
    }
}

impl std::error::Error for StorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Other(e) => Some(&**e),
            _ => None,
        }
    }
}

type Answer<T> = Result<T, StorageError>;

/// One project's graph.
pub trait Storage: Sync {
    /// Registers every type of [`crate::ontology`]; those already there may
    /// gain optional fields.
    fn register_types(&self) -> impl Future<Output = Answer<()>> + Send;
    /// Every node of a type, or of a pattern (`….node.v1~*`).
    fn nodes(&self, types: &str) -> impl Future<Output = Answer<Vec<Row>>> + Send;
    fn node(&self, key: &str) -> impl Future<Output = Answer<Row>> + Send;
    fn edge(&self, key: &str) -> impl Future<Output = Answer<Payload>> + Send;
    fn walk(&self, walk: Walk) -> impl Future<Output = Answer<Walked>> + Send;
    /// The closest nodes by words and by meaning, the best first.
    fn search(
        &self,
        query: &str,
        types: &[String],
        limit: u32,
    ) -> impl Future<Output = Answer<Vec<Row>>> + Send;
    fn write(&self, batch: Batch) -> impl Future<Output = Answer<()>> + Send;
    /// Removes a node and its edges.
    fn delete_node(&self, key: &str) -> impl Future<Output = Answer<()>> + Send;
    fn delete_edge(&self, key: &str) -> impl Future<Output = Answer<()>> + Send;
}
