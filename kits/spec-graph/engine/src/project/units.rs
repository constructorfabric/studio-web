//! Which documents make one specification: a PRD with its design and decision
//! records, by the profile's `documents.units`.

use std::collections::{BTreeMap, BTreeSet};

use crate::graph::{Payload, document_path};
use crate::profile::{Globs, Units};
use crate::text::folder;

/// The units of each document, by its key. One outside every unit has none.
///
/// - `gear`: a gear's documents;
/// - `folder-of` a kind (PRD): the nearest folder up the tree with a document
///   of that kind, so a nested folder with its own PRD is its own unit;
/// - `explicit`: the first named unit one of whose patterns matches.
///
/// A DESIGN or an ADR that links to the document a unit is named by belongs to
/// that unit too, wherever it is.
pub(super) fn units<'a>(
    documents: &BTreeMap<&'a str, &'a Payload>,
    links: impl Iterator<Item = (&'a str, &'a str)>,
    how: &Units,
) -> BTreeMap<String, BTreeSet<String>> {
    let field = |p: &'a Payload, name: &str| p.get(name).and_then(|v| v.as_str()).unwrap_or("");
    let mut out: BTreeMap<String, BTreeSet<String>> = documents
        .keys()
        .map(|k| ((*k).to_owned(), BTreeSet::new()))
        .collect();
    let mut join = |document: &str, unit: &str| {
        if let Some(units) = out.get_mut(document) {
            units.insert(unit.to_owned());
        }
    };
    // a unit's folder to the document that names it
    let mut homes: BTreeMap<&str, &str> = BTreeMap::new();
    match how.by.as_str() {
        "gear" => {
            for (key, p) in documents {
                join(key, field(p, "gear"));
            }
        }
        "folder-of" => {
            let kind = how.kind.as_deref().unwrap_or("PRD");
            for (key, p) in documents
                .iter()
                .filter(|(_, p)| field(p, "doc_kind") == kind)
            {
                homes.insert(folder(field(p, "path")), key);
            }
            for (key, p) in documents {
                let mut at = folder(field(p, "path"));
                while !homes.contains_key(at) && !at.is_empty() {
                    at = folder(at);
                }
                if homes.contains_key(at) {
                    join(key, at);
                }
            }
        }
        "explicit" => {
            let named: Vec<(&String, Globs)> = how
                .units
                .iter()
                .map(|(name, globs)| (name, Globs::new(globs)))
                .collect();
            for (key, p) in documents {
                if let Some((name, _)) = named.iter().find(|(_, g)| g.matches(field(p, "path"))) {
                    join(key, name);
                }
            }
        }
        _ => {}
    }
    let default = ["DESIGN".to_owned(), "ADR".to_owned()];
    let linkers = how.links.as_deref().unwrap_or(&default);
    let unit_named_by: BTreeMap<&str, &str> =
        homes.iter().map(|(unit, key)| (*key, *unit)).collect();
    if !unit_named_by.is_empty() {
        for (src, dst) in links {
            let key = |end: &str| document_path(end).map(|p| format!("doc:{p}"));
            let (Some(src), Some(dst)) = (key(src), key(dst)) else {
                continue;
            };
            let kind = documents
                .get(src.as_str())
                .map_or("", |p| field(p, "doc_kind"));
            if let Some(unit) = unit_named_by
                .get(dst.as_str())
                .filter(|_| linkers.iter().any(|l| l == kind))
            {
                join(&src, unit);
            }
        }
    }
    out
}
