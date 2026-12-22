//! Reading a program, and every check that needs no facts: arities, unknown
//! predicates, safety and stratification.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::value::Value;
use super::{DatalogError, GRAPH_FACTS, MATCH, is_graph_fact};
use crate::similar::closest;

/// What stands for a value: a constant, a variable by its place in the rule's
/// bindings, or `_`.
#[derive(Debug, Clone)]
pub(super) enum Term {
    Const(Value),
    Var(usize),
    Any,
}

#[derive(Debug)]
pub(super) struct Atom {
    pub pred: String,
    pub args: Vec<Term>,
    pub negated: bool,
    line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug)]
pub(super) enum Literal {
    Atom(Atom),
    Compare {
        op: Op,
        a: Term,
        b: Term,
        line: usize,
    },
    Count {
        out: usize,
        what: Term,
        body: Vec<Literal>,
    },
}

impl Literal {
    /// The positive atom of a relation: what gives variables their values.
    pub(super) fn relation(&self) -> Option<&Atom> {
        match self {
            Self::Atom(a) if !a.negated && a.pred != MATCH => Some(a),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(super) struct Rule {
    pub head: Atom,
    pub body: Vec<Literal>,
    /// The variables' names; a [`Term::Var`] is a place here.
    pub vars: Vec<String>,
}

/// A program that reads and is safe to run.
#[derive(Debug)]
pub struct Program {
    pub(super) rules: Vec<Rule>,
    /// Predicates in the order they are completed.
    pub(super) strata: Vec<Vec<String>>,
}

/// Reads and checks a program.
///
/// # Errors
/// What is wrong with it, a line for each problem found.
pub fn parse(text: &str) -> Result<Program, DatalogError> {
    let tokens = tokens(text)?;
    if tokens.is_empty() {
        return Err(DatalogError(
            "the program is empty: define finding(Subject) :- …".to_owned(),
        ));
    }
    let rules = Parser {
        tokens,
        at: 0,
        vars: Vec::new(),
    }
    .program()?;
    let problems = problems(&rules);
    if !problems.is_empty() {
        return Err(DatalogError(problems.join("\n")));
    }
    let strata = stratify(&rules)?;
    Ok(Program { rules, strata })
}

// -- tokens ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Text(String),
    Number(Value),
    Op,
    Name,
}

#[derive(Debug, Clone)]
struct Token {
    kind: Kind,
    /// As written.
    text: String,
    line: usize,
}

fn tokens(program: &str) -> Result<Vec<Token>, DatalogError> {
    let mut out = Vec::new();
    for (i, raw) in program.split('\n').enumerate() {
        let line = i + 1;
        let mut rest = without_comment(raw).trim_start();
        while !rest.is_empty() {
            let (kind, len) = token(rest, line)?.ok_or_else(|| {
                let shown: String = rest.trim().chars().take(20).collect();
                DatalogError(format!("line {line}: cannot read `{shown}`"))
            })?;
            out.push(Token {
                kind,
                text: rest[..len].to_owned(),
                line,
            });
            rest = rest[len..].trim_start();
        }
    }
    Ok(out)
}

/// The token `s` starts with, and its length in bytes.
fn token(s: &str, line: usize) -> Result<Option<(Kind, usize)>, DatalogError> {
    let b = s.as_bytes();
    if b[0] == b'"' {
        let mut i = 1;
        while i < b.len() {
            match b[i] {
                b'"' => return Ok(Some((Kind::Text(unescape(&s[1..i], line)?), i + 1))),
                b'\\' => i += 2,
                _ => i += 1,
            }
        }
        return Ok(None);
    }
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let sign = usize::from(b[0] == b'-');
    let whole = digits(sign);
    if whole > 0 {
        let mut len = sign + whole;
        if b.get(len) == Some(&b'.') && digits(len + 1) > 0 {
            len += 1 + digits(len + 1);
        }
        let number = &s[..len];
        let value = if number.contains('.') {
            number.parse().map(Value::Float).ok()
        } else {
            number.parse().map(Value::Int).ok()
        };
        return value
            .map(|v| Some((Kind::Number(v), len)))
            .ok_or_else(|| DatalogError(format!("line {line}: `{number}` is too large a number")));
    }
    if let Some(op) = [":-", "!=", "<=", ">="]
        .iter()
        .find(|op| s.starts_with(**op))
    {
        return Ok(Some((Kind::Op, op.len())));
    }
    if b"(),.:=<>".contains(&b[0]) {
        return Ok(Some((Kind::Op, 1)));
    }
    if b[0].is_ascii_alphabetic() || b[0] == b'_' {
        let len = b
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
            .count();
        return Ok(Some((Kind::Name, len)));
    }
    Ok(None)
}

fn without_comment(line: &str) -> &str {
    let (mut quoted, mut before) = (false, ' ');
    for (i, c) in line.char_indices() {
        if c == '"' && before != '\\' {
            quoted = !quoted;
        }
        if !quoted && (c == '%' || line[i..].starts_with("//")) {
            return &line[..i];
        }
        before = c;
    }
    line
}

/// The escapes of a Python string. One it does not know stays as written, so
/// `"\d"` is the regular expression it looks like; `"\b"` is a backspace, and
/// a word boundary is `"\\b"`.
fn unescape(s: &str, line: usize) -> Result<String, DatalogError> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let Some(c) = after.chars().next() else { break };
        let mut used = c.len_utf8();
        match c {
            '\\' | '"' | '\'' => out.push(c),
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'v' => out.push('\x0b'),
            '0'..='7' => {
                let n = after
                    .bytes()
                    .take(3)
                    .take_while(|d| (b'0'..=b'7').contains(d))
                    .count();
                out.extend(
                    u32::from_str_radix(&after[..n], 8)
                        .ok()
                        .and_then(char::from_u32),
                );
                used = n;
            }
            'x' | 'u' | 'U' => {
                let n = match c {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let code = after
                    .get(1..=n)
                    .filter(|h| h.bytes().all(|d| d.is_ascii_hexdigit()))
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .and_then(char::from_u32)
                    .ok_or_else(|| {
                        DatalogError(format!(
                            "line {line}: `\\{c}` takes the {n} digits of a character"
                        ))
                    })?;
                out.push(code);
                used = 1 + n;
            }
            _ => out.extend(['\\', c]),
        }
        rest = &after[used..];
    }
    out.push_str(rest);
    Ok(out)
}

// -- rules ----------------------------------------------------------------------------

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    /// Of the rule being read.
    vars: Vec<String>,
}

fn is_variable(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next_is(&self, text: &str) -> bool {
        self.peek().is_some_and(|t| t.text == text)
    }

    /// The line and the text to name in an error.
    fn here(&self) -> (usize, &str) {
        match self.peek() {
            Some(t) => (t.line, &t.text),
            None => (self.tokens.last().map_or(0, |t| t.line), "end"),
        }
    }

    fn expected(&self, what: &str) -> DatalogError {
        let (line, found) = self.here();
        DatalogError(format!("line {line}: expected {what}, found `{found}`"))
    }

    fn take(&mut self, text: &str) -> Result<(), DatalogError> {
        if !self.next_is(text) {
            return Err(self.expected(&format!("`{text}`")));
        }
        self.at += 1;
        Ok(())
    }

    fn list<T>(
        &mut self,
        mut one: impl FnMut(&mut Self) -> Result<T, DatalogError>,
    ) -> Result<Vec<T>, DatalogError> {
        let mut out = vec![one(self)?];
        while self.next_is(",") {
            self.at += 1;
            out.push(one(self)?);
        }
        Ok(out)
    }

    fn term(&mut self) -> Result<Term, DatalogError> {
        let term = match self.peek() {
            Some(Token {
                kind: Kind::Text(s),
                ..
            }) => Term::Const(Value::from(s.as_str())),
            Some(Token {
                kind: Kind::Number(n),
                ..
            }) => Term::Const(n.clone()),
            Some(Token {
                kind: Kind::Name,
                text,
                ..
            }) if text == "_" => Term::Any,
            Some(Token {
                kind: Kind::Name,
                text,
                ..
            }) if is_variable(text) => {
                let name = text.clone();
                let place = self
                    .vars
                    .iter()
                    .position(|v| *v == name)
                    .unwrap_or(self.vars.len());
                if place == self.vars.len() {
                    self.vars.push(name);
                }
                Term::Var(place)
            }
            _ => return Err(self.expected("a variable (Upper or _) or a \"string\" or number")),
        };
        self.at += 1;
        Ok(term)
    }

    fn atom(&mut self, negated: bool) -> Result<Atom, DatalogError> {
        let (pred, line) = match self.peek() {
            Some(t) if t.kind == Kind::Name => (t.text.clone(), t.line),
            _ => return Err(self.expected("a predicate")),
        };
        self.at += 1;
        if pred.starts_with(|c: char| c.is_ascii_uppercase()) {
            return Err(DatalogError(format!(
                "line {line}: `{pred}` is a variable where a predicate (lower case) is expected"
            )));
        }
        self.take("(")?;
        let args = self.list(Self::term)?;
        self.take(")")?;
        Ok(Atom {
            pred,
            args,
            negated,
            line,
        })
    }

    fn literal(&mut self) -> Result<Literal, DatalogError> {
        if self.next_is("not") {
            self.at += 1;
            return self.atom(true).map(Literal::Atom);
        }
        let called = self.tokens.get(self.at + 1).is_some_and(|t| t.text == "(");
        if called
            && self
                .peek()
                .is_some_and(|t| t.kind == Kind::Name && !is_variable(&t.text))
        {
            return self.atom(false).map(Literal::Atom);
        }
        let a = self.term()?;
        let line = self.here().0;
        let op = match self
            .peek()
            .filter(|t| t.kind == Kind::Op)
            .map(|t| t.text.as_str())
        {
            Some("=") => Op::Eq,
            Some("!=") => Op::Ne,
            Some("<") => Op::Lt,
            Some("<=") => Op::Le,
            Some(">") => Op::Gt,
            Some(">=") => Op::Ge,
            _ => return Err(self.expected("a comparison (= != < <= > >=)")),
        };
        self.at += 1;
        if op != Op::Eq || !self.next_is("count") {
            return Ok(Literal::Compare {
                op,
                a,
                b: self.term()?,
                line,
            });
        }
        self.at += 1;
        self.take("(")?;
        let what = self.term()?;
        self.take(":")?;
        let body = self.list(Self::literal)?;
        self.take(")")?;
        let Term::Var(out) = a else {
            return Err(DatalogError(format!(
                "line {line}: count's result must go into a variable"
            )));
        };
        Ok(Literal::Count { out, what, body })
    }

    fn program(mut self) -> Result<Vec<Rule>, DatalogError> {
        let mut rules = Vec::new();
        while self.peek().is_some() {
            self.vars = Vec::new();
            let head = self.atom(false)?;
            if is_graph_fact(&head.pred) || head.pred == MATCH {
                return Err(DatalogError(format!(
                    "line {}: `{}` is a built-in; rules may not define it",
                    head.line, head.pred
                )));
            }
            let body = if self.next_is(":-") {
                self.at += 1;
                self.list(Self::literal)?
            } else {
                Vec::new()
            };
            self.take(".")?;
            rules.push(Rule {
                head,
                body,
                vars: std::mem::take(&mut self.vars),
            });
        }
        Ok(rules)
    }
}

// -- checks ---------------------------------------------------------------------------

fn vars_of<'a>(terms: impl IntoIterator<Item = &'a Term>) -> BTreeSet<usize> {
    terms
        .into_iter()
        .filter_map(|t| match t {
            Term::Var(v) => Some(*v),
            _ => None,
        })
        .collect()
}

/// Every atom of a body, those a count reads included.
fn atoms<'a>(body: &'a [Literal], out: &mut Vec<&'a Atom>) {
    for l in body {
        match l {
            Literal::Atom(a) => out.push(a),
            Literal::Count { body, .. } => atoms(body, out),
            Literal::Compare { .. } => {}
        }
    }
}

fn problems(rules: &[Rule]) -> Vec<String> {
    let mut found = Vec::new();
    let defined: BTreeSet<&str> = rules.iter().map(|r| r.head.pred.as_str()).collect();
    let mut arity: HashMap<&str, usize> = GRAPH_FACTS.into_iter().chain([(MATCH, 2)]).collect();
    for r in rules {
        let mut used = vec![&r.head];
        atoms(&r.body, &mut used);
        for a in used {
            let (name, n) = (a.pred.as_str(), a.args.len());
            let takes = *arity.entry(name).or_insert(n);
            if takes != n {
                found.push(format!(
                    "line {}: `{name}` takes {takes} argument(s), here {n}",
                    a.line
                ));
            }
            if !defined.contains(name) && !is_graph_fact(name) && name != MATCH {
                let known = defined
                    .iter()
                    .copied()
                    .chain(GRAPH_FACTS.map(|(p, _)| p))
                    .chain([MATCH]);
                let hint = closest(name, known).map_or_else(
                    || {
                        let given = GRAPH_FACTS.map(|(p, k)| format!("{p}/{k}")).join(", ");
                        format!("; the graph gives {given}")
                    },
                    |near| format!("; did you mean `{near}`?"),
                );
                found.push(format!(
                    "line {}: `{name}` is used but never defined{hint}",
                    a.line
                ));
            }
        }
    }
    if !defined.contains("finding") {
        found.push(
            "the program must define finding(Subject) or finding(Subject, Message)".to_owned(),
        );
    } else if !matches!(arity.get("finding"), Some(1 | 2)) {
        found.push("finding takes 1 (Subject) or 2 (Subject, Message) arguments".to_owned());
    }
    for r in rules {
        unsafe_vars(r, &mut found);
    }
    found
}

/// Every variable of the head, of a negation, a filter or a comparison must
/// get its value from a positive atom, a count or an `=` of the same body.
fn unsafe_vars(r: &Rule, found: &mut Vec<String>) {
    let named = |vars: &BTreeSet<usize>| {
        let names: BTreeSet<&str> = vars.iter().map(|v| r.vars[*v].as_str()).collect();
        let quoted: Vec<String> = names.iter().map(|n| format!("'{n}'")).collect();
        format!("[{}]", quoted.join(", "))
    };
    let mut bound = BTreeSet::new();
    for l in &r.body {
        if let Some(a) = l.relation() {
            bound.extend(vars_of(&a.args));
        } else if let Literal::Count { out, .. } = l {
            bound.insert(*out);
        }
    }
    let given: Vec<usize> = r
        .body
        .iter()
        .filter_map(|l| match l {
            Literal::Compare {
                op: Op::Eq,
                a: Term::Var(v),
                b,
                ..
            } if vars_of([b]).is_subset(&bound) => Some(*v),
            _ => None,
        })
        .collect();
    bound.extend(given);
    for l in &r.body {
        let (vars, line, kind, any) = match l {
            Literal::Atom(a) if l.relation().is_none() => (
                vars_of(&a.args),
                a.line,
                if a.negated { "a negation" } else { "match" },
                a.pred == MATCH && a.args.iter().any(|t| matches!(t, Term::Any)),
            ),
            Literal::Compare { op, a, b, line } => {
                let one_side = |t| vars_of([t]).is_subset(&bound);
                let settled = *op == Op::Eq && (one_side(a) || one_side(b));
                let vars = if settled {
                    BTreeSet::new()
                } else {
                    vars_of([a, b])
                };
                (
                    vars,
                    *line,
                    "a comparison",
                    [a, b].iter().any(|t| matches!(t, Term::Any)),
                )
            }
            _ => continue,
        };
        if any {
            found.push(format!(
                "line {line}: `_` has no value for {kind} to read; name the variable"
            ));
        }
        let free: BTreeSet<usize> = vars.difference(&bound).copied().collect();
        if !free.is_empty() {
            found.push(format!(
                "line {line}: variable(s) {} in {kind} must also appear in a positive atom of the rule \
                 (an unbound variable has no finite set of values)",
                named(&free)
            ));
        }
    }
    let (line, pred) = (r.head.line, &r.head.pred);
    if r.head.args.iter().any(|t| matches!(t, Term::Any)) {
        found.push(format!(
            "line {line}: `_` has no value for the head of `{pred}`; name the variable"
        ));
    }
    let free: BTreeSet<usize> = vars_of(&r.head.args).difference(&bound).copied().collect();
    if !free.is_empty() {
        found.push(format!(
            "line {line}: head variable(s) {} of `{pred}` do not appear in its body",
            named(&free)
        ));
    }
}

/// Puts a predicate read under `not` or `count` in an earlier stratum than its reader.
fn stratify(rules: &[Rule]) -> Result<Vec<Vec<String>>, DatalogError> {
    fn reads<'a>(body: &'a [Literal], counted: bool, out: &mut Vec<(&'a str, bool)>) {
        for l in body {
            match l {
                Literal::Atom(a) => out.push((&a.pred, a.negated || counted)),
                Literal::Count { body, .. } => reads(body, true, out),
                Literal::Compare { .. } => {}
            }
        }
    }
    let mut level: BTreeMap<&str, usize> =
        rules.iter().map(|r| (r.head.pred.as_str(), 0)).collect();
    let mut needs = Vec::new();
    for r in rules {
        let mut read = Vec::new();
        reads(&r.body, false, &mut read);
        let known = read.into_iter().filter(|(p, _)| level.contains_key(p));
        needs.extend(known.map(|(p, complete)| (r.head.pred.as_str(), p, complete)));
    }
    let mut settled = false;
    for _ in 0..=level.len() {
        settled = true;
        for (reader, read, complete) in &needs {
            let least = level[read] + usize::from(*complete);
            if level[reader] < least {
                level.insert(reader, least);
                settled = false;
            }
        }
        if settled {
            break;
        }
    }
    if !settled {
        let through: BTreeSet<&str> = needs.iter().filter(|n| n.2).map(|n| n.0).collect();
        let through = through.into_iter().collect::<Vec<_>>().join(", ");
        return Err(DatalogError(format!(
            "negation or count inside recursion (through {through}): not stratifiable"
        )));
    }
    let mut strata: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (p, k) in level {
        strata.entry(k).or_default().push(p.to_owned());
    }
    Ok(strata.into_values().collect())
}
