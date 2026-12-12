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
