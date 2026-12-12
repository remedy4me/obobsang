-- Expect a notes row n and its books row b. Check the block index first
-- so listing a tree does not parse each note's JSON just to find one root.
CASE WHEN n.parent IS NULL AND EXISTS (
    SELECT 1 FROM source_blocks sb WHERE sb.note=n.id AND sb.block=b.source_path
) THEN coalesce(
    json_extract(ltrim(n.structure,char(65279)),'$.ID')=b.source_path AND
    json_extract(ltrim(n.structure,char(65279)),'$.Properties.custom-hidden')='true',
    0
) ELSE 0 END
