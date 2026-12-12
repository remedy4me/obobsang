CREATE TABLE workspaces(id INTEGER PRIMARY KEY, imported INTEGER NOT NULL DEFAULT (unixepoch()));
ALTER TABLE books ADD COLUMN workspace INTEGER REFERENCES workspaces(id);
ALTER TABLE books ADD COLUMN source_path TEXT;
ALTER TABLE notes ADD COLUMN parent INTEGER REFERENCES notes(id);
ALTER TABLE notes ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
ALTER TABLE notes ADD COLUMN source_path TEXT;
CREATE INDEX tree_order ON notes(book,parent,position);
CREATE TABLE resources(
 id INTEGER PRIMARY KEY,workspace INTEGER NOT NULL REFERENCES workspaces(id),
 path TEXT NOT NULL, data BLOB NOT NULL, UNIQUE(workspace,path)
);
PRAGMA user_version=3;
