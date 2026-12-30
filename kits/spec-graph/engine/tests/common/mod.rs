//! Repositories for the tests.
#![allow(dead_code)]

pub mod memory;
pub mod stored;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;
use spec_graph_engine::project::Repository;
use spec_graph_engine::rules::Scope;

/// Files on disk, with the commit the recorded answers name.
pub struct Unpacked {
    pub root: PathBuf,
    pub revision: String,
    pub files: Vec<String>,
}

impl Repository for Unpacked {
    fn revision(&self) -> &str {
        &self.revision
    }
    fn time(&self) -> &'static str {
        "2026-12-23T09:00:00Z"
    }
    fn files(&self) -> Vec<String> {
        self.files.clone()
    }
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        let path = self.root.join(path);
        // git keeps a link as the path it leads to, and a submodule as no file
        if path.is_symlink() {
            return Ok(std::fs::read_link(path)?
                .into_os_string()
                .into_encoded_bytes());
        }
        if path.is_dir() {
            return Ok(Vec::new());
        }
        std::fs::read(path)
    }
}

/// Files kept in memory.
pub struct Files(pub BTreeMap<String, String>);

impl Repository for Files {
    fn revision(&self) -> &'static str {
        "abc"
    }
    fn time(&self) -> &'static str {
        "2026-12-23T09:00:00Z"
    }
    fn files(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        let text = self.0.get(path).ok_or(std::io::ErrorKind::NotFound)?;
        Ok(text.as_bytes().to_vec())
    }
}

pub fn files(texts: &[(&str, &str)]) -> Files {
    Files(
        texts
            .iter()
            .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
            .collect(),
    )
}

pub fn texts(v: &Json) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_owned())
        .collect()
}

pub fn sorted(mut rows: Vec<Json>) -> Vec<Json> {
    rows.sort_by_key(ToString::to_string);
    rows
}

/// The documents with their findings, whatever their order.
pub fn unordered(documents: &Json) -> Vec<Json> {
    let documents = documents.as_array().unwrap().iter().cloned();
    let each = documents.map(|mut d| {
        d["findings"] = sorted(d["findings"].as_array().unwrap().clone()).into();
        d
    });
    sorted(each.collect())
}

pub fn scope(v: &Json) -> Scope {
    if v.get("gears").is_some() {
        return Scope::Gears(texts(&v["gears"]));
    }
    Scope::Documents {
        project: v["project"].as_str().unwrap().to_owned(),
        folders: vec![v["documents"].as_str().unwrap().to_owned()],
        gears: Vec::new(),
    }
}

pub fn faults() -> PathBuf {
    // the same from the kit's gear, whose tests take this module too
    concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/golden/faults").into()
}

/// The sample `golden/faults` with files of `golden/change.json` in their place.
pub struct Changed {
    pub faults: Unpacked,
    pub files: BTreeMap<String, Option<String>>,
}

impl Repository for Changed {
    fn revision(&self) -> &str {
        self.faults.revision()
    }
    fn time(&self) -> &str {
        self.faults.time()
    }
    fn files(&self) -> Vec<String> {
        self.faults.files()
    }
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        match self.files.get(path) {
            Some(Some(text)) => Ok(text.clone().into_bytes()),
            Some(None) => Err(std::io::ErrorKind::NotFound.into()),
            None => self.faults.read(path),
        }
    }
}

pub fn unpacked(root: &Path, commit: &Json) -> Unpacked {
    Unpacked {
        root: root.to_owned(),
        revision: commit["revision"].as_str().unwrap().to_owned(),
        files: texts(&commit["files"]),
    }
}
