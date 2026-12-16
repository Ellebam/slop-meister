CREATE TABLE IF NOT EXISTS question (
    number INTEGER PRIMARY KEY AUTOINCREMENT,
    run TEXT NOT NULL,
    environment TEXT NOT NULL,
    title TEXT NOT NULL,
    context TEXT NOT NULL,
    recommendation TEXT NOT NULL,
    options TEXT NOT NULL,
    token TEXT NOT NULL,
    posted INTEGER NOT NULL,
    answer TEXT,
    details TEXT NOT NULL DEFAULT '{}',
    notified INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS image (
    number INTEGER NOT NULL,
    position INTEGER NOT NULL,
    type TEXT NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (number, position)
);
CREATE TRIGGER IF NOT EXISTS image_removed AFTER DELETE ON question
BEGIN DELETE FROM image WHERE number = OLD.number; END;
CREATE TRIGGER IF NOT EXISTS image_closed AFTER UPDATE OF answer ON question
WHEN NEW.answer IS NOT NULL BEGIN DELETE FROM image WHERE number = NEW.number; END;
