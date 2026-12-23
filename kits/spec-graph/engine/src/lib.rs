//! The Spec graph kit's engine, ported from the Python service step by step.
//!
//! What is here:
//! - [`graph`]: the graph the rules read;
//! - [`datalog`]: the rules people write as programs;
//! - [`text`]: what a document or a code file says.
//!
//! Each part is held to the Python service's recorded answers (`golden/`).

pub mod datalog;
pub mod graph;
mod similar;
pub mod text;
