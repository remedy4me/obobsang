CREATE TABLE books (
 id INTEGER PRIMARY KEY,
 name TEXT NOT NULL UNIQUE CHECK (length(trim(name)) > 0)
);
INSERT INTO books(name) VALUES ('我的笔记');

CREATE TABLE notes (
 id INTEGER PRIMARY KEY,
 book INTEGER NOT NULL REFERENCES books(id),
 title TEXT NOT NULL,
 body TEXT NOT NULL,
 revision INTEGER NOT NULL DEFAULT 1,
 updated INTEGER NOT NULL DEFAULT (unixepoch()),
 trash INTEGER NOT NULL DEFAULT 0,
 source_id TEXT UNIQUE,
 source TEXT
);
CREATE INDEX by_book ON notes(trash,book,updated DESC);
CREATE TABLE history (
 note INTEGER REFERENCES notes(id),
 revision INTEGER NOT NULL,
 title TEXT NOT NULL,
 body TEXT NOT NULL,
 updated INTEGER NOT NULL,
 PRIMARY KEY(note,revision)
);
CREATE VIRTUAL TABLE search USING fts5(title,body,content='notes',content_rowid='id',tokenize='trigram');
CREATE TRIGGER insert_search AFTER INSERT ON notes BEGIN
 INSERT INTO search(rowid,title,body) VALUES(new.id,new.title,new.body);
END;
CREATE TRIGGER update_search AFTER UPDATE OF title,body ON notes BEGIN
 INSERT INTO search(search,rowid,title,body) VALUES('delete',old.id,old.title,old.body);
 INSERT INTO search(rowid,title,body) VALUES(new.id,new.title,new.body);
 INSERT INTO history VALUES(old.id,old.revision,old.title,old.body,old.updated);
 DELETE FROM history WHERE note=old.id AND revision NOT IN
 (SELECT revision FROM history WHERE note=old.id ORDER BY revision DESC LIMIT 30);
END;
PRAGMA user_version=1;
