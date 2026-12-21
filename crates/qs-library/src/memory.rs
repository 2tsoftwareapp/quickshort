//! Screenshot Memory: an offline full-text index over the capture library.
//!
//! Each capture's OCR text is stored in a SQLite FTS5 table keyed by
//! (path, mtime), so a scan of the folder only recognizes files that are new
//! or changed since their last indexing. Queries run through FTS5's
//! `unicode61` tokenizer with `remove_diacritics 2`, which is what makes an
//! unaccented query like `loi ket noi` match indexed Vietnamese text
//! ("lỗi kết nối").
//!
//! The index lives at `<state>/quickshort/library.db`. It is pure data — the
//! UI keeps it off the frame path by indexing on a worker thread and reading
//! hits through `search`.

use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use std::path::Path;
use std::time::SystemTime;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS files(
        path TEXT PRIMARY KEY,
        mtime INTEGER NOT NULL
    );
    CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(
        path UNINDEXED,
        text,
        tokenize = 'unicode61 remove_diacritics 2'
    );
";

pub struct Memory {
    db: Connection,
}

impl Memory {
    /// Open (or create) the index at `dir.join("library.db")`.
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).ok();
        let db = Connection::open(dir.join("library.db"))
            .context("opening the search index")?;
        db.execute_batch(SCHEMA).context("search index schema")?;
        Ok(Self { db })
    }

    /// The default index location: `<state>/quickshort`.
    pub fn open_default() -> Result<Self> {
        let dir = qs_platform::paths::state_base()
            .context("no state dir")?
            .join("quickshort");
        Self::open(&dir)
    }

    /// `mtime` seconds for `path`, or `None` when it vanished mid-scan.
    fn mtime_of(path: &Path) -> Option<i64> {
        path.metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
    }

    /// Files whose index entry is missing or stale (mtime changed). The
    /// caller walks the capture dir and feeds candidates here so only new
    /// or edited captures get OCR'd again.
    pub fn stale(&self, path: &Path) -> Result<bool> {
        let Some(mtime) = Self::mtime_of(path) else { return Ok(true) };
        let stored: Option<i64> = self
            .db
            .query_row("SELECT mtime FROM files WHERE path=?1", params![Self::key(path)], |r| {
                r.get(0)
            })
            .ok();
        Ok(stored != Some(mtime))
    }

    /// Record (or replace) `path`'s OCR text at its current mtime.
    pub fn upsert(&self, path: &Path, text: &str) -> Result<()> {
        let key = Self::key(path);
        let mtime = Self::mtime_of(path).context("can't stat indexed file")?;
        self.db.execute(
            "INSERT INTO files(path, mtime) VALUES(?1, ?2)
             ON CONFLICT(path) DO UPDATE SET mtime=excluded.mtime",
            params![key, mtime],
        )?;
        self.db.execute("DELETE FROM fts WHERE path=?1", params![key])?;
        self.db
            .execute("INSERT INTO fts(path, text) VALUES(?1, ?2)", params![key, text])?;
        Ok(())
    }

    /// Drop a deleted file's entries.
    pub fn remove(&self, path: &Path) -> Result<()> {
        let key = Self::key(path);
        self.db.execute("DELETE FROM files WHERE path=?1", params![key])?;
        self.db.execute("DELETE FROM fts WHERE path=?1", params![key])?;
        Ok(())
    }

    /// Paths whose indexed text matches `query`. Each whitespace-separated
    /// word becomes one FTS term — all terms must match (AND). Words are
    /// quoted so FTS syntax characters in the query can't break it.
    pub fn search(&self, query: &str) -> Result<Vec<String>> {
        let terms: Vec<String> = query
            .split_whitespace()
            .filter(|w| !w.is_empty())
            .map(|w| format!("\"{}\"", w.replace('"', "")))
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .db
            .prepare("SELECT path FROM fts WHERE fts MATCH ?1 ORDER BY rank")?;
        let rows = stmt
            .query_map(params![terms.join(" ")], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Number of indexed files — progress display and tests.
    pub fn count(&self) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?)
    }

    /// Empty the index (Settings "clear index"). The next scan re-indexes
    /// only files present on disk.
    pub fn clear(&self) -> Result<()> {
        self.db.execute_batch("DELETE FROM fts; DELETE FROM files;")?;
        Ok(())
    }

    fn key(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(path: &Path) {
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn searches_indexed_text() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.png");
        png(&p);
        let mem = Memory::open(dir.path()).unwrap();
        mem.upsert(&p, "ECONNREFUSED api.internal:8443").unwrap();

        assert_eq!(mem.search("econnrefused").unwrap(), vec![p.to_string_lossy()]);
        assert!(mem.search("nothing here").unwrap().is_empty());
    }

    #[test]
    fn an_unaccented_query_matches_vietnamese_text() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("b.png");
        png(&p);
        let mem = Memory::open(dir.path()).unwrap();
        mem.upsert(&p, "lỗi kết nối máy chủ").unwrap();

        assert_eq!(mem.search("loi ket noi").unwrap().len(), 1);
    }

    #[test]
    fn upserts_reindex_only_changed_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.png");
        png(&p);
        let mem = Memory::open(dir.path()).unwrap();

        assert!(mem.stale(&p).unwrap(), "not indexed yet");
        mem.upsert(&p, "v1").unwrap();
        assert!(!mem.stale(&p).unwrap(), "fresh after upsert");

        // a moved-away file is stale again
        std::fs::remove_file(&p).unwrap();
        assert!(mem.stale(&p).unwrap());

        // a changed mtime is stale too
        png(&p);
        let t = std::fs::FileTimes::new()
            .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000));
        std::fs::File::options().write(true).open(&p).unwrap().set_times(t).unwrap();
        assert!(mem.stale(&p).unwrap());
    }

    #[test]
    fn clear_empties_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("d.png");
        png(&p);
        let mem = Memory::open(dir.path()).unwrap();
        mem.upsert(&p, "hello").unwrap();
        assert_eq!(mem.count().unwrap(), 1);
        mem.clear().unwrap();
        assert_eq!(mem.count().unwrap(), 0);
        assert!(mem.search("hello").unwrap().is_empty());
    }
}
