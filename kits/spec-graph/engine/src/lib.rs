//! The Spec graph kit's engine, ported from the Python service step by step.
//!
//! What is here:
//! - [`profile`]: how one repository writes its specifications;
//! - [`text`]: what a document or a code file says;
//! - [`ontology`]: what a graph's nodes and edges can be;
//! - [`project`]: a repository at a commit as a graph;
//! - [`graph`]: the graph the rules read;
//! - [`rules`]: what is wrong in it, without a model;
//! - [`infer`]: what the repository shows of its profile;
//! - [`datalog`]: the rules people write as programs;
//! - [`judge`]: what a model is asked, and what of its answers is taken;
//! - [`index`]: the graph and its findings written to a storage;
//! - [`storage`]: what the engine asks of that storage;
//! - [`explore`], [`stored`]: what the screens read from it.
//!
//! Each part is held to the Python service's recorded answers (`golden/`).

pub mod datalog;
pub mod explore;
pub mod graph;
pub mod index;
pub mod infer;
pub mod judge;
pub mod ontology;
pub mod profile;
pub mod project;
pub mod rules;
mod similar;
pub mod storage;
pub mod stored;
pub mod text;
