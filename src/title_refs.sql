-- The title contains a JSON array encoded as a string, so walking the
-- document tree alone misses its outgoing references. Keep both sources
-- in the same trigger to make replacement, undo and sync atomic.
DROP TRIGGER IF EXISTS index_structure;
CREATE TRIGGER index_structure AFTER UPDATE OF structure ON notes
WHEN new.structure IS NOT old.structure BEGIN
 DELETE FROM source_refs WHERE note=new.id;
 DELETE FROM source_blocks WHERE note=new.id;
 INSERT OR IGNORE INTO source_blocks(block,note)
 SELECT value,new.id FROM json_tree(ltrim(new.structure,char(65279)))
 WHERE key='ID' AND type='text' AND value<>'';
 INSERT OR IGNORE INTO source_refs(note,target)
 SELECT new.id,value FROM json_tree(ltrim(new.structure,char(65279)))
 WHERE key='TextMarkBlockRefID' AND type='text' AND value<>'';
 INSERT OR IGNORE INTO source_refs(note,target)
 SELECT new.id,value FROM json_tree(json_extract(ltrim(new.structure,char(65279)), '$.DocumentTitle.content'))
 WHERE key='TextMarkBlockRefID' AND type='text' AND value<>'';
END;
