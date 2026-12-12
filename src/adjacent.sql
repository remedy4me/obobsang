-- Resolve each outgoing reference once, respecting workspace and duplicate-ID precedence.
WITH candidates AS (
   SELECT note,target FROM source_refs WHERE note=?1
   UNION
   SELECT r.note,r.target FROM source_blocks b
    JOIN source_refs r ON r.target=b.block WHERE b.note=?1
), ranked AS (
   SELECT r.note AS src,b.note AS dst,r.target AS target,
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
