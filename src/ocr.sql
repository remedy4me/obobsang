-- Physical resource IDs are positive, note attachments negative. Never
-- associate cached words by filename alone.
CREATE TABLE IF NOT EXISTS ocr_texts(
    asset INTEGER PRIMARY KEY CHECK(asset<>0), text TEXT NOT NULL,
    version TEXT NOT NULL DEFAULT (hex(randomblob(16))), modified INTEGER NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS ocr_fts USING fts5(
    text,content='ocr_texts',content_rowid='asset',tokenize='trigram'
);
CREATE TRIGGER IF NOT EXISTS ocr_insert AFTER INSERT ON ocr_texts BEGIN
    INSERT INTO ocr_fts(rowid,text) VALUES(new.asset,new.text);
END;
CREATE TRIGGER IF NOT EXISTS ocr_delete AFTER DELETE ON ocr_texts BEGIN
    INSERT INTO ocr_fts(ocr_fts,rowid,text) VALUES('delete',old.asset,old.text);
END;
CREATE TRIGGER IF NOT EXISTS ocr_update AFTER UPDATE OF text ON ocr_texts BEGIN
    INSERT INTO ocr_fts(ocr_fts,rowid,text) VALUES('delete',old.asset,old.text);
    INSERT INTO ocr_fts(rowid,text) VALUES(new.asset,new.text);
END;
CREATE TRIGGER IF NOT EXISTS ocr_detach AFTER DELETE ON attachments BEGIN
    DELETE FROM ocr_texts WHERE asset=-old.id;
END;
CREATE TRIGGER IF NOT EXISTS ocr_forget AFTER DELETE ON resources BEGIN
    DELETE FROM ocr_texts WHERE asset=old.id;
END;
CREATE VIEW IF NOT EXISTS visible_ocr AS
    SELECT l.note,l.asset,l.block FROM ocr_links l
    WHERE NOT EXISTS(SELECT 1 FROM ocr_pending p WHERE p.note=l.note);
