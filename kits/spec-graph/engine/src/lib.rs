//! The Spec graph kit's engine, ported from the Python service step by step.
//!
//! What is here:
//! - [`profile`]: how one repository writes its specifications;
//! - [`project`]: a repository at a commit as a graph;
//! - [`graph`]: the graph the rules read;
//! - [`rules`]: what is wrong in it, without a model;
//! - [`datalog`]: the rules people write as programs;
//! - [`text`]: what a document or a code file says.
//!
//! Each part is held to the Python service's recorded answers (`golden/`).

pub mod datalog;
pub mod graph;
pub mod profile;
pub mod project;
pub mod rules;
mod similar;
pub mod text;
