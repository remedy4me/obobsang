CREATE TABLE source_blocks(
 block TEXT NOT NULL, note INTEGER NOT NULL REFERENCES notes(id),
 PRIMARY KEY(block,note)
);
CREATE INDEX blocks_by_note ON source_blocks(note);
CREATE TABLE source_refs(
 note INTEGER NOT NULL REFERENCES notes(id), target TEXT NOT NULL,
 PRIMARY KEY(note,target)
);
CREATE INDEX refs_by_target ON source_refs(target);
CREATE TRIGGER index_source AFTER INSERT ON notes WHEN new.source IS NOT NULL BEGIN
 INSERT OR IGNORE INTO source_blocks(block,note)
 SELECT value,new.id FROM json_tree(ltrim(new.source,char(65279))) WHERE key='ID' AND type='text' AND value<>'';
 INSERT OR IGNORE INTO source_refs(note,target)
 SELECT new.id,value FROM json_tree(ltrim(new.source,char(65279))) WHERE key='TextMarkBlockRefID' AND type='text' AND value<>'';
END;
INSERT OR IGNORE INTO source_blocks(block,note)
 SELECT tree.value,n.id FROM notes n, json_tree(ltrim(n.source,char(65279))) tree
 WHERE tree.key='ID' AND tree.type='text' AND tree.value<>'';
INSERT OR IGNORE INTO source_refs(note,target)
 SELECT n.id,tree.value FROM notes n, json_tree(ltrim(n.source,char(65279))) tree
 WHERE tree.key='TextMarkBlockRefID' AND tree.type='text' AND tree.value<>'';
PRAGMA user_version=2;
