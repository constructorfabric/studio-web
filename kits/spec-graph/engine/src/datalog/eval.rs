//! Running a program: stratum by stratum, each round joining only with the
//! rows the round before added.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use fancy_regex::{Regex, RegexBuilder};

use super::parse::{Atom, Literal, Op, Program, Rule, Term};
use super::value::{Facts, Row, Value};
use super::{DatalogError, MATCH};

/// What a run may use before it is stopped.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub time: Duration,
    pub derived_facts: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            time: Duration::from_secs(20),
            derived_facts: 2_000_000,
        }
    }
}

/// Every relation after the run: the facts and what the program derived.
///
/// # Errors
/// The budget ran out, a rule cannot be put in an order that binds its
/// variables, or a regular expression cannot be read.
pub fn run(program: &Program, facts: Facts, budget: Budget) -> Result<Facts, DatalogError> {
    let mut rel = facts;
    let limits = Limits {
        until: Instant::now() + budget.time,
        facts: budget.derived_facts,
    };
    let patterns = RefCell::new(HashMap::new());
    let mut derived = 0;
    for stratum in &program.strata {
        let rules: Vec<&Rule> = program
            .rules
            .iter()
            .filter(|r| stratum.contains(&r.head.pred))
            .collect();
        for p in stratum {
            rel.entry(p.clone()).or_default();
        }
        let mut new = Facts::new();
        for r in &rules {
            fire(r, &rel, None, &limits, &patterns, &mut new)?;
        }
        while new.values().any(|rows| !rows.is_empty()) {
            for (p, rows) in &new {
                derived += rows.len();
                rel.entry(p.clone())
                    .or_default()
                    .extend(rows.iter().cloned());
            }
            limits.check(derived)?;
            let delta = std::mem::take(&mut new);
            for r in &rules {
                for l in &r.body {
                    let added = l.relation().and_then(|a| delta.get(&a.pred));
                    if let Some(rows) = added.filter(|rows| !rows.is_empty()) {
                        fire(r, &rel, Some((l, rows)), &limits, &patterns, &mut new)?;
                    }
                }
            }
        }
    }
    Ok(rel)
}

struct Limits {
    until: Instant,
    facts: usize,
}

impl Limits {
    fn check(&self, derived: usize) -> Result<(), DatalogError> {
        if derived > self.facts {
            return Err(DatalogError(format!(
                "budget: more than {} derived facts (a rule may join too widely)",
                self.facts
            )));
        }
        if Instant::now() > self.until {
            return Err(DatalogError(
                "budget: the program ran out of time".to_owned(),
            ));
        }
        Ok(())
    }
}

/// The value of each variable of a rule, where it has one.
type Env = Vec<Option<Value>>;
/// Rows by their values at some of the places.
type ByKey = HashMap<Vec<Value>, Vec<Row>>;
type Indexes = HashMap<(*const Atom, Vec<usize>), Rc<ByKey>>;
type Patterns = RefCell<HashMap<std::sync::Arc<str>, Rc<Regex>>>;

/// Adds to `new` the rows the rule derives and `rel` lacks. With `delta`, one
/// of its atoms reads those rows only.
fn fire(
    rule: &Rule,
    rel: &Facts,
    delta: Option<(&Literal, &HashSet<Row>)>,
    limits: &Limits,
    patterns: &Patterns,
    new: &mut Facts,
) -> Result<(), DatalogError> {
    let join = Join {
        rel,
        delta: delta.map(|(l, rows)| (std::ptr::from_ref(l), rows)),
        limits,
        patterns,
        indexes: RefCell::default(),
        steps: Cell::new(0),
    };
    let known = rel.get(&rule.head.pred);
    let out = new.entry(rule.head.pred.clone()).or_default();
    let body: Vec<&Literal> = rule.body.iter().collect();
    join.solve(&body, &vec![None; rule.vars.len()], &mut |env| {
        let row: Option<Row> = rule.head.args.iter().map(|t| value(t, env)).collect();
        if let Some(row) = row.filter(|r| !known.is_some_and(|k| k.contains(r))) {
            out.insert(row);
            // a wide join is stopped before it fills the memory
            if out.len() > limits.facts {
                limits.check(out.len())?;
            }
        }
        Ok(())
    })
}

fn value(t: &Term, env: &Env) -> Option<Value> {
    match t {
        Term::Const(v) => Some(v.clone()),
        Term::Var(v) => env[*v].clone(),
        Term::Any => None,
    }
}

fn known(t: &Term, env: &Env) -> bool {
    match t {
        Term::Var(v) => env[*v].is_some(),
        _ => true,
    }
}

struct Join<'a> {
    rel: &'a Facts,
    delta: Option<(*const Literal, &'a HashSet<Row>)>,
    limits: &'a Limits,
    patterns: &'a Patterns,
    /// By the literal that reads the rows and the places it reads them by.
    indexes: RefCell<Indexes>,
    steps: Cell<u32>,
}

type Each<'a> = dyn FnMut(&Env) -> Result<(), DatalogError> + 'a;

impl Join<'_> {
    /// Calls `each` with every way to give the variables values that satisfies `body`.
    fn solve(&self, body: &[&Literal], env: &Env, each: &mut Each<'_>) -> Result<(), DatalogError> {
        if body.is_empty() {
            return each(env);
        }
        // the clock is read now and then: a step is far shorter than reading it
        if self
            .steps
            .replace(self.steps.get().wrapping_add(1))
            .is_multiple_of(1024)
        {
            self.limits.check(0)?;
        }
        let at = self
            .next(body, env)
            .ok_or_else(|| DatalogError("cannot order the body (unsafe rule)".to_owned()))?;
        let mut rest = body.to_vec();
        let literal = rest.remove(at);
        match literal {
            Literal::Compare { op, a, b, .. } => match (value(a, env), value(b, env)) {
                (Some(x), Some(y)) if holds(*op, &x, &y) => self.solve(&rest, env, each),
                (Some(x), None) => self.bind(b, x, &rest, env, each),
                (None, Some(y)) => self.bind(a, y, &rest, env, each),
                _ => Ok(()),
            },
            Literal::Count { out, what, body } => {
                let (mut distinct, mut all) = (HashSet::new(), 0_i64);
                let inner: Vec<&Literal> = body.iter().collect();
                self.solve(&inner, env, &mut |e| {
                    all += 1;
                    distinct.extend(value(what, e));
                    Ok(())
                })?;
                // `count(_ : …)` and a constant count the solutions
                let n = match what {
                    Term::Var(_) => i64::try_from(distinct.len()).unwrap_or(i64::MAX),
                    _ => all,
                };
                match &env[*out] {
                    Some(v) if *v != Value::Int(n) => Ok(()),
                    _ => self.bind(&Term::Var(*out), Value::Int(n), &rest, env, each),
                }
            }
            Literal::Atom(a) if a.pred == MATCH => {
                if self.matches(a, env)? == a.negated {
                    return Ok(());
                }
                self.solve(&rest, env, each)
            }
            Literal::Atom(a) => self.read(literal, a, &rest, env, each),
        }
    }

    fn bind(
        &self,
        to: &Term,
        v: Value,
        rest: &[&Literal],
        env: &Env,
        each: &mut Each<'_>,
    ) -> Result<(), DatalogError> {
        let mut env = env.clone();
        if let Term::Var(place) = to {
            env[*place] = Some(v);
        }
        self.solve(rest, &env, each)
    }

    /// What to do next: a filter whose variables have values, else the atom
    /// with the most of them. A count waits for every atom, because its body
    /// may share their variables.
    fn next(&self, body: &[&Literal], env: &Env) -> Option<usize> {
        let filter = body.iter().position(|l| match l {
            Literal::Compare {
                op: Op::Eq, a, b, ..
            } => known(a, env) || known(b, env),
            Literal::Compare { a, b, .. } => known(a, env) && known(b, env),
            Literal::Count { .. } => body.iter().all(|x| x.relation().is_none()),
            Literal::Atom(a) => l.relation().is_none() && a.args.iter().all(|t| known(t, env)),
        });
        filter.or_else(|| {
            let score = |l: &Literal| {
                let atom = l.relation()?;
                let given = atom
                    .args
                    .iter()
                    .filter(|t| !matches!(t, Term::Any) && known(t, env));
                let new_rows = self.delta.is_some_and(|(d, _)| std::ptr::eq(d, l));
                Some((new_rows, given.count()))
            };
            let mut best = None;
            for (i, l) in body.iter().enumerate() {
                if let Some(s) = score(l)
                    && best.is_none_or(|(_, b)| s > b)
                {
                    best = Some((i, s));
                }
            }
            best.map(|(i, _)| i)
        })
    }

    fn matches(&self, a: &Atom, env: &Env) -> Result<bool, DatalogError> {
        let (Some(Value::Text(text)), Some(Value::Text(pattern))) =
            (value(&a.args[0], env), value(&a.args[1], env))
        else {
            return Ok(false);
        };
        let unreadable = |e: fancy_regex::Error| DatalogError(format!("match: `{pattern}`: {e}"));
        let known = self.patterns.borrow().get(&pattern).cloned();
        let regex = match known {
            Some(r) => r,
            None => {
                let r = RegexBuilder::new(&pattern).case_insensitive(true).build();
                let r = Rc::new(r.map_err(unreadable)?);
                self.patterns
                    .borrow_mut()
                    .insert(pattern.clone(), Rc::clone(&r));
                r
            }
        };
        regex.is_match(&*text).map_err(unreadable)
    }

    fn read(
        &self,
        literal: &Literal,
        a: &Atom,
        rest: &[&Literal],
        env: &Env,
        each: &mut Each<'_>,
    ) -> Result<(), DatalogError> {
        let new_rows = self
            .delta
            .filter(|(d, _)| std::ptr::eq(*d, literal))
            .map(|(_, rows)| rows);
        let Some(rows) = new_rows.or_else(|| self.rel.get(&a.pred)) else {
            return if a.negated {
                self.solve(rest, env, each)
            } else {
                Ok(())
            };
        };
        let (places, key): (Vec<usize>, Vec<Value>) = a
            .args
            .iter()
            .enumerate()
            .filter_map(|(i, t)| value(t, env).map(|v| (i, v)))
            .unzip();
        if places.is_empty() {
            if a.negated {
                return if rows.is_empty() {
                    self.solve(rest, env, each)
                } else {
                    Ok(())
                };
            }
            return rows
                .iter()
                .try_for_each(|r| self.row(a, r, rest, env, each));
        }
        let index = self.index(a, places, rows);
        let found = index.get(&key).map_or(&[][..], Vec::as_slice);
        if a.negated {
            return if found.is_empty() {
                self.solve(rest, env, each)
            } else {
                Ok(())
            };
        }
        found
            .iter()
            .try_for_each(|r| self.row(a, r, rest, env, each))
    }

    fn index(&self, a: &Atom, places: Vec<usize>, rows: &HashSet<Row>) -> Rc<ByKey> {
        let id = (std::ptr::from_ref(a), places);
        if let Some(known) = self.indexes.borrow().get(&id) {
            return Rc::clone(known);
        }
        let mut by_key = ByKey::new();
        for r in rows {
            let key = id.1.iter().map(|i| r[*i].clone()).collect();
            by_key.entry(key).or_default().push(r.clone());
        }
        let by_key = Rc::new(by_key);
        self.indexes.borrow_mut().insert(id, Rc::clone(&by_key));
        by_key
    }

    fn row(
        &self,
        a: &Atom,
        row: &Row,
        rest: &[&Literal],
        env: &Env,
        each: &mut Each<'_>,
    ) -> Result<(), DatalogError> {
        let mut env = env.clone();
        for (t, v) in a.args.iter().zip(row) {
            if let Term::Var(place) = t {
                match &env[*place] {
                    Some(known) if known != v => return Ok(()),
                    Some(_) => {}
                    None => env[*place] = Some(v.clone()),
                }
            }
        }
        self.solve(rest, &env, each)
    }
}

fn holds(op: Op, a: &Value, b: &Value) -> bool {
    let order = a.compare(b);
    match op {
        Op::Eq => order.is_some_and(std::cmp::Ordering::is_eq),
        Op::Ne => order.is_none_or(std::cmp::Ordering::is_ne),
        Op::Lt => order.is_some_and(std::cmp::Ordering::is_lt),
        Op::Le => order.is_some_and(std::cmp::Ordering::is_le),
        Op::Gt => order.is_some_and(std::cmp::Ordering::is_gt),
        Op::Ge => order.is_some_and(std::cmp::Ordering::is_ge),
    }
}
