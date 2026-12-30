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
    /// The scope each edge was brought by.
    owners: BTreeMap<String, String>,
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

    /// What graph-storage removes: the static edges the scope no longer brings
    /// and those at a node it no longer brings, then these nodes, but for the
    /// ones a conclusion is still about.
    fn replace(&mut self, scope: &str, nodes: &BTreeSet<String>, edges: &BTreeSet<String>) {
        let of = |r: &Row| r.payload.get("scope").and_then(|s| s.as_str()) == Some(scope);
        let gone = self
            .rows
            .iter()
            .filter(|(k, r)| of(r) && !nodes.contains(*k));
        let gone: BTreeSet<String> = gone.map(|(k, _)| k.clone()).collect();
        let owners = &self.owners;
        self.links.retain(|key, (l, _)| {
            let dropped = owners.get(key).is_some_and(|o| o == scope) && !edges.contains(key);
            let left = dropped || gone.contains(&l.src) || gone.contains(&l.dst);
            !(left && l.type_id.contains("static_edge"))
        });
        let ends = self.links.values().flat_map(|(l, _)| [&l.src, &l.dst]);
        let ends: BTreeSet<&String> = ends.collect();
        self.rows
            .retain(|k, _| !gone.contains(k) || ends.contains(k));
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
        let mut found: Vec<String> = walk.seeds.clone();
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
        if !walk.node_types.is_empty() {
            let kind = |k: &String| &tables.rows[k].type_id;
            found.retain(|k| walk.seeds.contains(k) || walk.node_types.contains(kind(k)));
            let shown: BTreeSet<&String> = found.iter().collect();
            edges.retain(|_, l| shown.contains(&l.src) && shown.contains(&l.dst));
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
        // what the storage takes at once
        if batch.nodes.len() > 10_000 || batch.edges.len() > 20_000 {
            return Err(StorageError::Other("out_of_range".into()));
        }
        let new = batch
            .nodes
            .iter()
            .filter(|n| tables.rows.get(&n.key) != Some(n))
            .count();
        if tables.slow_over.is_some_and(|most| new > most) {
            return Err(StorageError::OutOfTime);
        }
        let scope = batch.replace.map(|r| r.scope);
        let kept: BTreeSet<String> = batch.nodes.iter().map(|n| n.key.clone()).collect();
        let mut brought = BTreeSet::new();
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
            brought.insert(link.key.clone());
            if let Some(scope) = &scope {
                let had = tables.links.contains_key(&link.key);
                let owner = tables.owners.insert(link.key.clone(), scope.clone());
                if let Some(owner) = owner.filter(|o| had && o != scope) {
                    let refusal = format!("{} is {owner}'s, not {scope}'s", link.key);
                    return Err(StorageError::Other(refusal.into()));
                }
            }
            tables.links.insert(link.key.clone(), (link, e.payload));
        }
        if let Some(scope) = scope {
            tables.replace(&scope, &kept, &brought);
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
