//! Repositories for the tests.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use spec_graph_engine::project::Repository;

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
