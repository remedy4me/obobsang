use crate::{Error, Result, Store};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Graph {
    pub id: i64,
    pub title: String,
    pub total: usize,
    pub neighbors: Vec<Neighbor>,
}

#[derive(Debug, Serialize)]
pub struct Neighbor {
    pub id: i64,
    pub title: String,
    pub book: String,
    pub incoming: usize,
    pub outgoing: usize,
}

impl Store {
    /// One hop around the selected note. Each edge counts distinct target
    /// blocks, since source_refs has a unique (note, target) index.
    pub fn graph(&self, id: i64) -> Result<Graph> {
        // Match resolve_block's workspace and duplicate-ID precedence before
        // counting edges, even when the current note is a potential target.
        // Count over the narrow set of IDs. A window on the outer query
        // would buffer the root title once for every neighbor before LIMIT.
        let mut query = self.0.prepare(
            "WITH candidates AS (
                SELECT note,target FROM source_refs WHERE note=?1
                UNION
                SELECT r.note,r.target FROM source_blocks b
                 JOIN source_refs r ON r.target=b.block WHERE b.note=?1
             ), ranked AS (
                SELECT r.note AS src,b.note AS dst,
                  row_number() OVER (
                    PARTITION BY r.note,r.target
                    ORDER BY b.note=r.note DESC, dest.book=origin.book DESC,b.note
                  ) AS priority
                FROM candidates r
                JOIN source_blocks b ON b.block=r.target
                JOIN notes origin ON origin.id=r.note AND origin.trash=0
                JOIN books ob ON ob.id=origin.book
                JOIN notes dest ON dest.id=b.note AND dest.trash=0
                JOIN books db ON db.id=dest.book AND db.workspace IS ob.workspace
             ), adjacent AS (
                SELECT CASE WHEN src=?1 THEN dst ELSE src END AS other,
                       sum(dst=?1) AS incoming, sum(src=?1) AS outgoing
                FROM ranked
                WHERE priority=1 AND src<>dst AND (src=?1 OR dst=?1)
                GROUP BY other
             )
             SELECT root.title, (SELECT count(*) FROM adjacent), n.id,n.title,b.name,
                    a.incoming,a.outgoing
             FROM notes root LEFT JOIN adjacent a ON TRUE
             LEFT JOIN notes n ON n.id=a.other LEFT JOIN books b ON b.id=n.book
             WHERE root.id=?1 AND root.trash=0
             ORDER BY a.incoming+a.outgoing DESC,n.title,n.id LIMIT 250",
        )?;
        let mut rows = query.query([id])?;
        let first = rows
            .next()?
            .ok_or(Error::Invalid("笔记不存在或已移入回收站"))?;
        let mut graph = Graph {
            id,
            title: first.get(0)?,
            total: first.get(1)?,
            neighbors: Vec::new(),
        };
        if graph.total != 0 {
            let neighbor = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Neighbor> {
                Ok(Neighbor {
                    id: r.get(2)?,
                    title: r.get(3)?,
                    book: r.get(4)?,
                    incoming: r.get(5)?,
                    outgoing: r.get(6)?,
                })
            };
            graph.neighbors.push(neighbor(first)?);
            while let Some(row) = rows.next()? {
                graph.neighbors.push(neighbor(row)?);
            }
        }
        Ok(graph)
    }
}

/// A bounded subgraph of recent documents. Omitted nodes are deliberately not
/// counted: a graph request need not scan the entire reference index.
#[derive(Debug, Serialize)]
pub struct GlobalGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub truncated: bool,
    pub nodes_truncated: bool,
    pub edges_truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct GraphNode {
    pub id: i64,
    pub title: String,
    pub book: String,
    pub book_id: i64,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct GraphEdge {
    pub source: i64,
    pub target: i64,
    pub weight: usize,
}

const MAX_NODES: usize = 400;
const MAX_EDGES: usize = 1200;
// Count actual joined index rows so dangling targets and duplicate block IDs
// also consume the budget. Never guess a winner for a partially read target.
const MAX_CANDIDATES: usize = 8192;

impl Store {
    /// With workspace=false, restrict to book. Otherwise include all notebooks
    /// with the same workspace ID (NULL for locally created notebooks).
    pub fn global_graph(&self, book: i64, workspace: bool) -> Result<GlobalGraph> {
        use rusqlite::{OptionalExtension, params};
        use std::collections::{BTreeMap, HashSet};

        let tx = self.0.unchecked_transaction()?;
        let ws: Option<i64> = tx
            .query_row("SELECT workspace FROM books WHERE id=?", [book], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or(Error::Invalid("笔记本不存在"))?;
        let (scope, key) = if workspace {
            ("b.workspace IS ?1", ws)
        } else {
            ("n.book=?1", Some(book))
        };
        let sql = format!(
            "SELECT n.id,n.title,substr(b.name,1,160),n.book
             FROM notes n JOIN books b ON b.id=n.book
             WHERE n.trash=0 AND {scope} ORDER BY n.updated DESC,n.id DESC LIMIT ?2"
        );
        let mut nodes = tx
            .prepare(&sql)?
            .query_map(params![key, MAX_NODES + 1], |row| {
                Ok(GraphNode {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    book: row.get(2)?,
                    book_id: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let nodes_truncated = nodes.len() > MAX_NODES;
        nodes.truncate(MAX_NODES);
        let visible: HashSet<_> = nodes.iter().map(|n| n.id).collect();
        let mut counts = BTreeMap::new();
        let mut budget = MAX_CANDIDATES;
        let mut edges_truncated = false;
        // source_refs(note,target) emits each target's candidates together.
        // Resolve even offscreen duplicates before filtering to visible nodes.
        let mut query = tx.prepare(
            "SELECT r.rowid,d.id,b.id FROM source_refs r
             LEFT JOIN source_blocks s ON s.block=r.target
             LEFT JOIN notes d ON d.id=s.note AND d.trash=0
             LEFT JOIN books b ON b.id=d.book AND b.workspace IS ?2
             WHERE r.note=?1 ORDER BY r.target LIMIT ?3",
        )?;
        'sources: for node in &nodes {
            let mut rows = query.query(params![node.id, ws, budget + 1])?;
            let mut previous = None;
            let mut best = None;
            let mut record = |choice: Option<(bool, bool, i64)>| {
                if let Some((_, _, target)) = choice
                    && target != node.id
                    && visible.contains(&target)
                {
                    *counts.entry((node.id, target)).or_insert(0usize) += 1;
                }
            };
            while let Some(row) = rows.next()? {
                let reference: i64 = row.get(0)?;
                if previous != Some(reference) {
                    record(best.take());
                    previous = Some(reference);
                }
                if budget == 0 {
                    edges_truncated = true;
                    break 'sources;
                }
                budget -= 1;
                if let Some(target_book) = row.get::<_, Option<i64>>(2)? {
                    let id: i64 = row.get(1)?;
                    // Same precedence as resolve_block: self, same book, lowest ID.
                    let priority = (id != node.id, target_book != node.book_id, id);
                    if best.is_none_or(|old| priority < old) {
                        best = Some(priority);
                    }
                }
            }
            record(best);
        }
        let mut edges: Vec<_> = counts
            .into_iter()
            .map(|((source, target), weight)| GraphEdge {
                source,
                target,
                weight,
            })
            .collect();
        edges.sort_by_key(|e| std::cmp::Reverse(e.weight));
        edges_truncated |= edges.len() > MAX_EDGES;
        edges.truncate(MAX_EDGES);
        Ok(GlobalGraph {
            nodes,
            edges,
            truncated: nodes_truncated || edges_truncated,
            nodes_truncated,
            edges_truncated,
        })
    }
}
