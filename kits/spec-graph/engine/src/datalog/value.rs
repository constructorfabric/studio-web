use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// A constant of a program or a value of a fact. Numbers compare by value, whole or not.
#[derive(Debug, Clone)]
pub enum Value {
    Text(Arc<str>),
    Int(i64),
    Float(f64),
}

pub type Row = Box<[Value]>;
/// The rows of each predicate.
pub type Facts = HashMap<String, HashSet<Row>>;

impl Value {
    /// `None` between a text and a number.
    pub(super) fn compare(&self, other: &Self) -> Option<Ordering> {
        #[allow(clippy::cast_precision_loss)]
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => Some(a.cmp(b)),
            (Self::Int(a), Self::Int(b)) => Some(a.cmp(b)),
            (Self::Float(a), Self::Float(b)) => a.partial_cmp(b),
            (Self::Int(a), Self::Float(b)) => (*a as f64).partial_cmp(b),
            (Self::Float(a), Self::Int(b)) => a.partial_cmp(&(*b as f64)),
            _ => None,
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        self.compare(other) == Some(Ordering::Equal)
    }
}

// No fact or constant is NaN: neither JSON nor a program can write one.
impl Eq for Value {}

impl Hash for Value {
    fn hash<H: Hasher>(&self, state: &mut H) {
        #[allow(clippy::cast_precision_loss)]
        match self {
            Self::Text(s) => s.hash(state),
            // 1 and 1.0 are equal, and so are 0.0 and -0.0
            Self::Int(n) => (*n as f64 + 0.0).to_bits().hash(state),
            Self::Float(x) => (x + 0.0).to_bits().hash(state),
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Self::Text(s.into())
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(s) => f.write_str(s),
            Self::Int(n) => write!(f, "{n}"),
            Self::Float(x) => write!(f, "{x:?}"),
        }
    }
}
