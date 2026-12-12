ALTER TABLE notes ADD COLUMN structure TEXT;
ALTER TABLE history ADD COLUMN structure TEXT;
UPDATE notes SET structure=source WHERE source IS NOT NULL AND revision=1;
CREATE TRIGGER remember_structure AFTER INSERT ON notes WHEN new.source IS NOT NULL BEGIN
 UPDATE notes SET structure=new.source WHERE id=new.id;
END;
DROP TRIGGER update_search;
CREATE TRIGGER update_search AFTER UPDATE OF title,body ON notes BEGIN
 INSERT INTO search(search,rowid,title,body) VALUES('delete',old.id,old.title,old.body);
 INSERT INTO search(rowid,title,body) VALUES(new.id,new.title,new.body);
 INSERT INTO history(note,revision,title,body,updated,structure)
 VALUES(old.id,old.revision,old.title,old.body,old.updated,old.structure);
 DELETE FROM history WHERE note=old.id AND revision NOT IN
 (SELECT revision FROM history WHERE note=old.id ORDER BY revision DESC LIMIT 30);
END;
DROP TRIGGER index_source;
CREATE TRIGGER index_structure AFTER UPDATE OF structure ON notes WHEN new.structure IS NOT old.structure BEGIN
 DELETE FROM source_refs WHERE note=new.id;
 DELETE FROM source_blocks WHERE note=new.id;
 INSERT OR IGNORE INTO source_blocks(block,note)
 SELECT value,new.id FROM json_tree(ltrim(new.structure,char(65279))) WHERE key='ID' AND type='text' AND value<>'';
 INSERT OR IGNORE INTO source_refs(note,target)
 SELECT new.id,value FROM json_tree(ltrim(new.structure,char(65279))) WHERE key='TextMarkBlockRefID' AND type='text' AND value<>'';
END;
PRAGMA user_version=4;
