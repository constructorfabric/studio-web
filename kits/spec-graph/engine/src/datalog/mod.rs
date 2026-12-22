//! A small Datalog for rules over the specification graph: recursion,
//! stratified negation, comparisons and `count`.
//!
//! ```text
//! reach(D)   :- entry(D).
//! reach(B)   :- reach(A), lnk(A, B).
//! finding(D) :- node(D, "document"), not reach(D).
//! ```
//!
//! The graph gives the facts `node(Key, Type)`, `prop(Key, Field, Value)`,
//! `edge(Type, Src, Dst)`, `edge_prop(Type, Src, Dst, Field, Value)` and
//! `in_doc(Key, Doc)`. Filters: `match(Value, "regex")`, case-insensitive, and
//! `= != < <= > >=`. Aggregate: `N = count(V : body)`.
//!
//! A variable starts with an upper-case letter or `_`, and `_` alone matches
//! anything. `%` and `//` start comments. A program defines `finding(Subject)`
//! or `finding(Subject, Message)`. Every program ends: there are no function
//! symbols, negation and count read only complete predicates, and a run has a
//! budget of time and derived facts.
//!
//! Where this differs from the Python service, on purpose (each has a test):
//! - `not match(…)` negates. Python ignored the `not`.
//! - A text constant keeps its characters. Python garbled any outside ASCII.
//! - `N = count(…)` compares when `N` already has a value. Python replaced it.
//! - `!=` holds between a text and a number. Python answered no.
//! - A regular expression that cannot be read is a [`DatalogError`].

mod eval;
mod facts;
mod parse;
mod value;

pub use eval::{Budget, run};
pub use facts::facts_of;
pub use parse::{Program, parse};
pub use value::{Facts, Row, Value};

/// Why a program does not read or does not finish, for the person who wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatalogError(pub String);

impl std::fmt::Display for DatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DatalogError {}

/// The facts a graph gives, with the arity of each.
const GRAPH_FACTS: [(&str, usize); 5] = [
    ("node", 2),
    ("prop", 3),
    ("edge", 3),
    ("edge_prop", 5),
    ("in_doc", 2),
];
const MATCH: &str = "match";

fn is_graph_fact(name: &str) -> bool {
    GRAPH_FACTS.iter().any(|(p, _)| *p == name)
}
