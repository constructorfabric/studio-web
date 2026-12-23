//! graph-storage in memory: the same as `Memory` in `golden/record.py`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use spec_graph_engine::graph::Payload;
use spec_graph_engine::storage::{
    Batch, Direction, Link, Row, Storage, StorageError, Walk, Walked,
};

const PHANTOM: &str = "gts.cf.core.graph.node.v1~cf.core.graph.phantom_node.v1~";

#[derive(Default)]
pub struct Tables {
    pub rows: BTreeMap<String, Row>,
    pub links: BTreeMap<String, (Link, Payload)>,
    /// The size of each batch written, and of the first ones refused.
    pub batches: Vec<usize>,
    /// Batches with more nodes to embed than this run out of time.
    pub slow_over: Option<usize>,
    near: Option<Arc<HashMap<String, Vec<String>>>>,
}

#[derive(Default)]
pub struct Memory(Mutex<Tables>);

impl Memory {
    pub fn tables(&self) -> MutexGuard<'_, Tables> {
        self.0.lock().unwrap()
    }
}

/// Nothing here waits: a future is ready when first asked.
pub fn now<F: Future>(f: F) -> F::Output {
    match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(out) => out,
        Poll::Pending => panic!("a storage in memory waited"),
    }
}

impl Tables {
    fn delete(&mut self, key: &str) {
        assert!(self.rows.remove(key).is_some(), "no {key}");
        self.links.retain(|_, (l, _)| l.src != key && l.dst != key);
        self.near = None;
    }

    fn near(&mut self) -> Arc<HashMap<String, Vec<String>>> {
        let links = &self.links;
        let near = self.near.get_or_insert_with(|| {
            let mut near: HashMap<String, Vec<String>> = HashMap::new();
            for (key, (link, _)) in links {
                for end in BTreeSet::from([&link.src, &link.dst]) {
                    near.entry(end.clone()).or_default().push(key.clone());
                }
            }
            Arc::new(near)
        });
        Arc::clone(near)
    }
}

impl Storage for Memory {
    async fn register_types(&self) -> Result<(), StorageError> {
        Ok(())
    }

    async fn nodes(&self, types: &str) -> Result<Vec<Row>, StorageError> {
        let all = types.ends_with('*');
        let tables = self.tables();
        let rows = tables.rows.values().filter(|r| all || r.type_id == types);
        Ok(rows.cloned().collect())
    }

    async fn node(&self, key: &str) -> Result<Row, StorageError> {
        let row = self.tables().rows.get(key).cloned();
        row.ok_or_else(|| StorageError::Missing(key.to_owned()))
    }

    async fn edge(&self, key: &str) -> Result<Payload, StorageError> {
        let link = self.tables().links.get(key).cloned();
        link.map(|(_, p)| p)
            .ok_or_else(|| StorageError::Missing(key.to_owned()))
    }

    async fn walk(&self, walk: Walk) -> Result<Walked, StorageError> {
        let mut tables = self.tables();
        let near = tables.near();
        let mut have = BTreeSet::new();
        let mut found: Vec<String> = walk.seeds;
        found.retain(|k| tables.rows.contains_key(k) && have.insert(k.clone()));
        let (mut wave, mut edges, mut truncated) = (found.clone(), BTreeMap::new(), false);
        for _ in 0..walk.depth {
            let mut after = Vec::new();
            for here in &wave {
                for key in near.get(here).into_iter().flatten() {
                    let link = &tables.links[key].0;
                    if !walk.edge_types.is_empty() && !walk.edge_types.contains(&link.type_id) {
                        continue;
                    }
                    for (way, a, b) in [
                        (Direction::Out, &link.src, &link.dst),
                        (Direction::In, &link.dst, &link.src),
                    ] {
                        if a != here || ![way, Direction::Either].contains(&walk.direction) {
                            continue;
                        }
                        if !have.contains(b) {
                            let kind = &tables.rows[b].type_id;
                            if !walk.node_types.is_empty() && !walk.node_types.contains(kind) {
                                continue;
                            }
                            if have.len() >= walk.max_nodes as usize {
                                truncated = true;
                                continue;
                            }
                            have.insert(b.clone());
                            after.push(b.clone());
                        }
                        edges.insert(key.clone(), link.clone());
                    }
                }
            }
            found.extend(after.iter().cloned());
            wave = after;
        }
        Ok(Walked {
            nodes: found.iter().map(|k| tables.rows[k].clone()).collect(),
            edges: edges.into_values().collect(),
            truncated,
        })
    }

    async fn search(
        &self,
        query: &str,
        types: &[String],
        limit: u32,
    ) -> Result<Vec<Row>, StorageError> {
        let query = query.to_lowercase();
        let named = |r: &&Row| {
            let name = r.name.as_deref().unwrap_or("").to_lowercase();
            name.contains(&query) && (types.is_empty() || types.contains(&r.type_id))
        };
        let tables = self.tables();
        Ok(tables
            .rows
            .values()
            .filter(named)
            .take(limit as usize)
            .cloned()
            .collect())
    }

    async fn write(&self, batch: Batch) -> Result<(), StorageError> {
        let mut tables = self.tables();
        tables.batches.push(batch.nodes.len());
        let new = batch
            .nodes
            .iter()
            .filter(|n| tables.rows.get(&n.key) != Some(n))
            .count();
        if tables.slow_over.is_some_and(|most| new > most) {
            return Err(StorageError::OutOfTime);
        }
        if let Some(replace) = batch.replace {
            let kept: BTreeSet<&str> = batch.nodes.iter().map(|n| n.key.as_str()).collect();
            let mut old: Vec<String> = tables.rows.keys().cloned().collect();
            old.retain(|k| {
                let scope = tables.rows[k].payload.get("scope").and_then(|s| s.as_str());
                scope == Some(&replace.scope)
            });
            let gone: BTreeSet<&String> = old.iter().collect();
            tables
                .links
                .retain(|_, (l, _)| !gone.contains(&l.src) || !l.type_id.contains("static_edge"));
            for key in old.iter().filter(|k| !kept.contains(k.as_str())) {
                tables.delete(key);
            }
        }
        for n in batch.nodes {
            tables.rows.insert(n.key.clone(), n);
        }
        for e in batch.edges {
            for end in [&e.src, &e.dst] {
                tables.rows.entry(end.clone()).or_insert_with(|| Row {
                    key: end.clone(),
                    type_id: PHANTOM.to_owned(),
                    name: None,
                    payload: Payload::new(),
                });
            }
            let at = e.discriminator.unwrap_or_default();
            let link = Link {
                key: format!("{}|{}|{}|{at}", e.type_id, e.src, e.dst),
                type_id: e.type_id,
                src: e.src,
                dst: e.dst,
            };
            tables.links.insert(link.key.clone(), (link, e.payload));
        }
        tables.near = None;
        Ok(())
    }

    async fn delete_node(&self, key: &str) -> Result<(), StorageError> {
        self.tables().delete(key);
        Ok(())
    }

    async fn delete_edge(&self, key: &str) -> Result<(), StorageError> {
        let mut tables = self.tables();
        tables.near = None;
        let link = tables.links.remove(key);
        link.map(|_| ())
            .ok_or_else(|| StorageError::Missing(key.to_owned()))
    }
}
