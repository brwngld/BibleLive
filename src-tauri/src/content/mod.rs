//! Content Engine — unified content store.
//!
//! One underlying Content Item model (id, type, title, language, license,
//! visibility, structured body) with a full-text search index across all
//! content types (FTS5). Bible, songs, hymns, books and documents all live
//! in `content_items`; searchable sections live in `search_index` and the
//! `search_fts` index.

pub mod credits;
pub mod import;
pub mod quotes;
pub mod lyrics;
pub mod model;
pub mod seed;

use model::{ContentItem, ContentSummary, Hymnal, ItemType, LabeledSection, SearchHit};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

#[derive(Debug, thiserror::Error)]
pub enum ContentError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("{0}")]
    Other(String),
}

impl serde::Serialize for ContentError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS content_items (
    id          TEXT PRIMARY KEY,
    item_type   TEXT NOT NULL,                -- bible | song | hymn | book | document
    title       TEXT NOT NULL,
    language    TEXT NOT NULL DEFAULT 'en',
    license     TEXT NOT NULL DEFAULT 'unknown',
    visibility  TEXT NOT NULL DEFAULT 'public',
    metadata    TEXT NOT NULL DEFAULT '{}',   -- JSON
    body        TEXT NOT NULL,                -- JSON, type-specific structure
    created_at  TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS search_index (
    item_id       TEXT NOT NULL REFERENCES content_items(id) ON DELETE CASCADE,
    section_key   TEXT NOT NULL,              -- e.g. 'john.3.16' or 'verse-1'
    section_label TEXT NOT NULL,              -- e.g. 'John 3:16' or 'Verse 1'
    text          TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_search_item ON search_index(item_id);

CREATE VIRTUAL TABLE IF NOT EXISTS search_fts USING fts5(
    text,
    section_label,
    item_id UNINDEXED,
    section_key UNINDEXED,
    tokenize = 'porter unicode61'
);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS service_sessions (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at   TEXT
);

CREATE TABLE IF NOT EXISTS session_items (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES service_sessions(id) ON DELETE CASCADE,
    at         TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
    slot       INTEGER NOT NULL,
    kind       TEXT NOT NULL,
    title      TEXT NOT NULL,
    label      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_session_items ON session_items(session_id);

CREATE TABLE IF NOT EXISTS service_queue (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id TEXT NOT NULL,
    key     TEXT NOT NULL,              -- starting section key (stepping walks the set)
    label   TEXT NOT NULL,              -- "John 3:16-18" / slide heading
    title   TEXT NOT NULL,              -- item title
    kind    TEXT NOT NULL DEFAULT 'scripture',
    pos     INTEGER NOT NULL DEFAULT 0  -- explicit ordering (moves swap pos)
);
"#;

/// Shared, thread-safe handle to the SQLite content database.
#[derive(Clone)]
pub struct ContentStore {
    conn: Arc<parking_lot::Mutex<Connection>>,
    word_counts: Arc<OnceLock<WordCounts>>,
    /// For `find_songs`. Whatever changes the library clears it, while it
    /// still holds `conn`.
    songs: Arc<parking_lot::Mutex<Option<Arc<lyrics::Index>>>>,
}

/// In how many English verses each word appears, and how many there are.
struct WordCounts {
    verses: f32,
    with_word: HashMap<String, f32>,
}

impl ContentStore {
    /// Open (creating if needed) the content database in the app data dir
    /// and seed the bundled library on first run.
    pub fn open() -> Result<Self, ContentError> {
        let dir = default_data_dir()?;
        Self::open_at(dir)
    }

    /// Open the database in a specific directory (used by tests and, later,
    /// by profile handling).
    pub fn open_at(dir: PathBuf) -> Result<Self, ContentError> {
        std::fs::create_dir_all(&dir)?;
        let mut conn = Connection::open(dir.join("biblelive.db"))?;

        // Pre-M1 databases shipped a different search_fts shape; rebuild it.
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 1 {
            conn.execute_batch("DROP TABLE IF EXISTS search_fts;")?;
        }

        conn.execute_batch(SCHEMA)?;

        // Bundled Bible text changed (corrected KJV + ASV added): refresh the
        // seeded Bibles in databases older than the current text version.
        // User content and hymns are untouched.
        if version > 0 && version < seed::BIBLE_TEXT_VERSION {
            conn.execute(
                "DELETE FROM search_index WHERE item_id LIKE 'bible-%'",
                [],
            )?;
            conn.execute("DELETE FROM search_fts WHERE item_id LIKE 'bible-%'", [])?;
            conn.execute("DELETE FROM content_items WHERE id LIKE 'bible-%'", [])?;
            let tx = conn.transaction()?;
            seed::seed_bibles(&tx)?;
            tx.commit()?;
        }

        // Newer bundled seeds (starter slides): additive, refreshes only
        // the built-in ids.
        if version > 0 && version < seed::SLIDES_VERSION {
            let tx = conn.transaction()?;
            seed::seed_slides(&tx)?;
            tx.commit()?;
        }

        if version > 0 && version < seed::LOCAL_BIBLES_VERSION {
            let tx = conn.transaction()?;
            bring_up_to_date(&tx)?;
            tx.commit()?;
        } else if version > 0 && version < seed::HYMNS_VERSION {
            let tx = conn.transaction()?;
            seed::seed_hymns(&tx)?;
            tx.commit()?;
        }

        conn.execute_batch(&format!(
            "PRAGMA user_version = {};",
            seed::HYMNS_VERSION
        ))?;
        let store = Self {
            conn: Arc::new(parking_lot::Mutex::new(conn)),
            word_counts: Arc::default(),
            songs: Arc::default(),
        };

        if store.is_empty()? {
            store.seed()?;
        }

        Ok(store)
    }

    pub fn is_ready(&self) -> bool {
        self.conn.try_lock().is_some()
    }

    /// Direct connection handle — used by the Service Control query layer.
    pub fn conn_handle(&self) -> Arc<parking_lot::Mutex<Connection>> {
        self.conn.clone()
    }

    fn is_empty(&self) -> Result<bool, ContentError> {
        let n: i64 = self
            .conn
            .lock()
            .query_row("SELECT COUNT(*) FROM content_items", [], |r| r.get(0))?;
        Ok(n == 0)
    }

    fn seed(&self) -> Result<(), ContentError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        seed::seed_kjv(&tx)?;
        seed::seed_hymns(&tx)?;
        seed::seed_slides(&tx)?;
        tx.commit()?;
        Ok(())
    }

    // ---- Backup / restore ---------------------------------------------------

    /// Tables making up a complete backup, in dependency order
    /// (content first, sessions last).
    const BACKUP_TABLES: [&str; 7] = [
        "content_items",
        "search_index",
        "search_fts",
        "settings",
        "service_sessions",
        "session_items",
        "service_queue",
    ];

    /// Full snapshot of every content/settings/session table as JSON.
    pub fn export_all(&self) -> Result<serde_json::Value, ContentError> {
        let conn = self.conn.lock();
        let mut out = serde_json::json!({ "format": "biblelive-backup", "version": 1 });
        for table in Self::BACKUP_TABLES {
            let mut stmt = conn.prepare(&format!("SELECT * FROM {table}"))?;
            let cols: Vec<String> = stmt.column_names().iter().map(|c| c.to_string()).collect();
            let mut rows = Vec::new();
            let mut r = stmt.query([])?;
            while let Some(row) = r.next()? {
                let mut obj = serde_json::Map::new();
                for (i, col) in cols.iter().enumerate() {
                    let v = match row.get_ref(i)? {
                        rusqlite::types::ValueRef::Null => serde_json::Value::Null,
                        rusqlite::types::ValueRef::Integer(x) => x.into(),
                        rusqlite::types::ValueRef::Real(x) => x.into(),
                        rusqlite::types::ValueRef::Text(t) => String::from_utf8_lossy(t).into(),
                        rusqlite::types::ValueRef::Blob(b) => String::from_utf8_lossy(b).into(),
                    };
                    obj.insert(col.clone(), v);
                }
                rows.push(serde_json::Value::Object(obj));
            }
            out[table] = rows.into();
        }
        Ok(out)
    }

    /// Replace all content/settings/sessions with a backup snapshot.
    /// Validates the file shape BEFORE wiping anything.
    pub fn import_all(&self, data: &serde_json::Value) -> Result<(), ContentError> {
        if data.get("format").and_then(|v| v.as_str()) != Some("biblelive-backup") {
            return Err(ContentError::Other("not a BibleLive backup file".into()));
        }
        for table in Self::BACKUP_TABLES {
            if data.get(table).and_then(|v| v.as_array()).is_none() {
                return Err(ContentError::Other(format!(
                    "backup is missing the '{table}' section"
                )));
            }
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        for table in Self::BACKUP_TABLES.iter().rev() {
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
        for table in Self::BACKUP_TABLES {
            for row in data[table].as_array().unwrap() {
                let Some(obj) = row.as_object() else { continue };
                let cols: Vec<&str> = obj.keys().map(|s| s.as_str()).collect();
                if cols.is_empty() {
                    continue;
                }
                let placeholders: Vec<String> = (1..=cols.len()).map(|i| format!("?{i}")).collect();
                let sql = format!(
                    "INSERT INTO {table} ({}) VALUES ({})",
                    cols.join(", "),
                    placeholders.join(", ")
                );
                let vals: Vec<rusqlite::types::Value> = obj.values().map(json_to_sql).collect();
                let params: Vec<&dyn rusqlite::ToSql> =
                    vals.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
                tx.execute(&sql, params.as_slice())?;
            }
        }
        // A backup from an older version lacks what was added since.
        bring_up_to_date(&tx)?;
        tx.commit()?;
        *self.songs.lock() = None;
        Ok(())
    }

    // ---- CRUD ------------------------------------------------------------

    pub fn insert_item(&self, item: &ContentItem) -> Result<(), ContentError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO content_items
                (id, item_type, title, language, license, visibility, metadata, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                item.id,
                item.item_type.as_str(),
                item.title,
                item.language,
                item.license,
                item.visibility,
                serde_json::to_string(&item.metadata)?,
                serde_json::to_string(&item.body)?,
            ],
        )?;
        for s in item.search_sections() {
            insert_search_row(&tx, &item.id, &s.key, &s.label, &s.text)?;
        }
        tx.commit()?;
        *self.songs.lock() = None;
        Ok(())
    }

    pub fn update_item(&self, item: &ContentItem) -> Result<(), ContentError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE content_items
             SET item_type = ?2, title = ?3, language = ?4, license = ?5,
                 visibility = ?6, metadata = ?7, body = ?8,
                 updated_at = datetime('now')
             WHERE id = ?1",
            params![
                item.id,
                item.item_type.as_str(),
                item.title,
                item.language,
                item.license,
                item.visibility,
                serde_json::to_string(&item.metadata)?,
                serde_json::to_string(&item.body)?,
            ],
        )?;
        if changed == 0 {
            return Err(ContentError::Other(format!("item {} not found", item.id)));
        }
        // Re-index sections from scratch for this item.
        tx.execute("DELETE FROM search_index WHERE item_id = ?1", params![item.id])?;
        tx.execute("DELETE FROM search_fts WHERE item_id = ?1", params![item.id])?;
        for s in item.search_sections() {
            insert_search_row(&tx, &item.id, &s.key, &s.label, &s.text)?;
        }
        tx.commit()?;
        *self.songs.lock() = None;
        Ok(())
    }

    pub fn delete_item(&self, id: &str) -> Result<(), ContentError> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM search_fts WHERE item_id = ?1", params![id])?;
        conn.execute("DELETE FROM content_items WHERE id = ?1", params![id])?;
        *self.songs.lock() = None;
        Ok(())
    }

    pub fn get_item(&self, id: &str) -> Result<Option<ContentItem>, ContentError> {
        let conn = self.conn.lock();
        let row = conn
            .query_row(
                "SELECT id, item_type, title, language, license, visibility, metadata, body
                 FROM content_items WHERE id = ?1",
                params![id],
                |r| {
                    Ok(ContentItem {
                        id: r.get(0)?,
                        item_type: ItemType::from_str_lossy(&r.get::<_, String>(1)?),
                        title: r.get(2)?,
                        language: r.get(3)?,
                        license: r.get(4)?,
                        visibility: r.get(5)?,
                        metadata: parse_json_column(r.get::<_, String>(6)?)?,
                        body: parse_json_column(r.get::<_, String>(7)?)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_items(
        &self,
        item_type: Option<&ItemType>,
        title_query: Option<&str>,
        testament: Option<&str>,
        sort: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<ContentSummary>, ContentError> {
        let conn = self.conn.lock();
        let mut sql = String::from(
            "SELECT id, item_type, title, language, license, visibility, created_at,
                    json_extract(metadata, '$.hymnals')
             FROM content_items WHERE 1=1",
        );
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(t) = item_type {
            args.push(Box::new(t.as_str().to_string()));
            sql.push_str(&format!(" AND item_type = ?{}", args.len()));
        }
        if let Some(q) = title_query {
            if !q.trim().is_empty() {
                args.push(Box::new(format!("%{}%", q.trim())));
                sql.push_str(&format!(" AND title LIKE ?{}", args.len()));
            }
        }
        if let Some(t) = testament {
            // Old Testament = books 1–39, New Testament = 40–66 (canonical
            // bookNumber stored in metadata at seed time).
            let clause = match t {
                "ot" => " AND (item_type != 'bible' OR CAST(json_extract(metadata, '$.bookNumber') AS INTEGER) BETWEEN 1 AND 39)",
                "nt" => " AND (item_type != 'bible' OR CAST(json_extract(metadata, '$.bookNumber') AS INTEGER) BETWEEN 40 AND 66)",
                _ => "",
            };
            sql.push_str(clause);
        }
        // Canonical order = Bible books Genesis→Revelation first (by
        // bookNumber), then everything else alphabetically.
        sql.push_str(match sort {
            "title-desc" => " ORDER BY title COLLATE NOCASE DESC",
            "added-desc" => " ORDER BY created_at DESC, title COLLATE NOCASE",
            "added-asc" => " ORDER BY created_at ASC, title COLLATE NOCASE",
            "canonical" => " ORDER BY CASE WHEN item_type = 'bible' THEN 0 ELSE 1 END,
                CASE WHEN item_type = 'bible'
                     THEN CAST(json_extract(metadata, '$.bookNumber') AS INTEGER) END,
                title COLLATE NOCASE",
            _ => " ORDER BY title COLLATE NOCASE ASC",
        });
        args.push(Box::new(limit));
        sql.push_str(&format!(" LIMIT ?{}", args.len()));
        args.push(Box::new(offset));
        sql.push_str(&format!(" OFFSET ?{}", args.len()));

        let mut stmt = conn.prepare(&sql)?;
        let refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|a| a.as_ref()).collect();
        let rows = stmt.query_map(refs.as_slice(), |r| {
            Ok(ContentSummary {
                id: r.get(0)?,
                item_type: ItemType::from_str_lossy(&r.get::<_, String>(1)?),
                title: r.get(2)?,
                language: r.get(3)?,
                license: r.get(4)?,
                visibility: r.get(5)?,
                created_at: r.get(6)?,
                hymnals: r
                    .get::<_, Option<String>>(7)?
                    .and_then(|h| serde_json::from_str(&h).ok())
                    .unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- Search ----------------------------------------------------------

    /// Full-text search across ALL content types. Terms are AND-combined with
    /// prefix matching ("amaz*" "grac*").
    pub fn search(&self, query: &str, limit: i64) -> Result<Vec<SearchHit>, ContentError> {
        let fts_query = build_fts_query(query);
        if fts_query.is_empty() {
            return Ok(Vec::new());
        }
        self.search_where(&fts_query, "", limit)
    }

    /// Hymns by their place in a hymn book: "MHB 427", "methodist 427" or
    /// just "427".
    pub fn find_hymn_number(&self, query: &str) -> Result<Vec<SearchHit>, ContentError> {
        if !query.trim().ends_with(|c: char| c.is_ascii_alphanumeric())
            || !query.contains(|c: char| c.is_ascii_digit())
        {
            return Ok(Vec::new());
        }
        let ids: Vec<(String, Hymnal)> = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare(
                "SELECT id, json_extract(metadata, '$.hymnals') FROM content_items
                 WHERE item_type IN ('hymn', 'song') AND json_extract(metadata, '$.hymnals') IS NOT NULL
                 ORDER BY title COLLATE NOCASE",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter_map(|(id, h)| {
                    let places: Vec<Hymnal> = serde_json::from_str(&h).ok()?;
                    places.into_iter().find(|p| p.is_at(query)).map(|p| (id, p))
                })
                .take(20)
                .collect()
        };
        let mut out = Vec::new();
        for (id, place) in ids {
            let Some(item) = self.get_item(&id)? else { continue };
            let Some(first) = item.parts().into_iter().next() else { continue };
            out.push(SearchHit {
                item_id: id,
                section_key: first.key,
                section_label: item.title,
                snippet: first.lines.first().cloned().unwrap_or_default(),
                rank: 0.0,
                item_type: item.item_type,
                item_title: format!("{} {}", place.book, place.number),
                score: None,
            });
        }
        Ok(out)
    }

    /// FTS search with a raw (already-quoted) FTS5 query, e.g. exact phrases
    /// used by quote matching. Only the English Bible: a line of a hymn is no
    /// quote, and must not show itself as one. See `hear_songs` for those.
    pub fn search_phrase(&self, fts_query: &str, limit: i64) -> Result<Vec<SearchHit>, ContentError> {
        self.search_where(fts_query, "AND ci.item_type = 'bible' AND ci.language = 'en'", limit)
    }

    /// How much a phrase says about where it comes from: rare words weigh
    /// more. "and I will give you a" is about 5, "the Lord is my shepherd I
    /// shall not want" about 11. `words` are lowercase.
    pub fn phrase_weight(&self, words: &[String]) -> Result<f32, ContentError> {
        let counts = match self.word_counts.get() {
            Some(c) => c,
            None => {
                let c = self.count_words()?;
                self.word_counts.get_or_init(|| c)
            }
        };
        let weight = |w: &String| {
            let with = counts.with_word.get(w).copied().unwrap_or(0.0);
            (counts.verses / (with + 1.0)).log10().max(0.0)
        };
        Ok(words.iter().map(weight).sum())
    }

    /// Takes a moment, so it is done once, when a phrase is first weighed.
    fn count_words(&self) -> Result<WordCounts, ContentError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT text FROM search_index WHERE item_id LIKE ?1")?;
        let mut counts = WordCounts { verses: 0.0, with_word: HashMap::new() };
        for bible in seed::BIBLES.iter().filter(|b| b.is_english()) {
            let mut rows = stmt.query([format!("bible-{}-%", bible.code)])?;
            while let Some(row) = rows.next()? {
                counts.verses += 1.0;
                let text = row.get::<_, String>(0)?.to_lowercase().replace('’', "'");
                let words = text.split(|c: char| !(c.is_alphanumeric() || c == '\''));
                for w in words.filter(|w| !w.is_empty()).collect::<HashSet<_>>() {
                    match counts.with_word.get_mut(w) {
                        Some(n) => *n += 1.0,
                        None => {
                            counts.with_word.insert(w.to_string(), 1.0);
                        }
                    }
                }
            }
        }
        Ok(counts)
    }

    /// Like `search`, but only in the Bible or only in everything else, so
    /// the many verses cannot crowd out the songs.
    /// `exact` wants the words side by side in this order.
    pub fn search_kind(
        &self,
        query: &str,
        bible: bool,
        exact: bool,
        limit: i64,
    ) -> Result<Vec<SearchHit>, ContentError> {
        let mut fts_query = build_fts_query(query);
        if exact {
            // "a"* "b"* becomes "a b"*
            fts_query = fts_query.replace("\"* \"", " ");
        }
        if fts_query.is_empty() {
            return Ok(Vec::new());
        }
        let only = if bible { "AND ci.item_type = 'bible'" } else { "AND ci.item_type != 'bible'" };
        self.search_where(&fts_query, only, limit)
    }

    /// `only` is extra SQL from this file, never from a user.
    fn search_where(&self, fts_query: &str, only: &str, limit: i64) -> Result<Vec<SearchHit>, ContentError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "SELECT fts.item_id, fts.section_key, fts.section_label,
                    snippet(search_fts, 0, '[', ']', '…', 14) AS snip,
                    bm25(search_fts) AS rank,
                    ci.item_type, ci.title,
                    ci.item_type = 'bible' AND ci.language = 'en'
             FROM search_fts fts
             JOIN content_items ci ON ci.id = fts.item_id
             WHERE search_fts MATCH ?1 {only}
             ORDER BY rank
             LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![fts_query, limit], |r| {
            let hit = SearchHit {
                item_id: r.get(0)?,
                section_key: r.get(1)?,
                section_label: r.get(2)?,
                snippet: r.get(3)?,
                rank: r.get(4)?,
                item_type: ItemType::from_str_lossy(&r.get::<_, String>(5)?),
                item_title: r.get(6)?,
                score: None,
            };
            Ok((hit, r.get::<_, bool>(7)?))
        })?;
        let hits = rows.collect::<Result<Vec<_>, _>>()?;

        // The index holds plain letters; give back the real spelling. The
        // English Bibles have none of these letters.
        let mut original = conn.prepare(
            "SELECT section_label, text FROM search_index WHERE item_id = ?1 AND section_key = ?2",
        )?;
        let mut out = Vec::with_capacity(hits.len());
        for (mut hit, english) in hits {
            if !english {
                let row = original
                    .query_row(params![hit.item_id, hit.section_key], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    })
                    .optional()?;
                if let Some((label, text)) = row {
                    hit.section_label = label;
                    hit.snippet = original_spelling(&hit.snippet, &text);
                }
            }
            out.push(hit);
        }
        Ok(out)
    }

    /// Every name of every book in the Bibles that are not English, as (name,
    /// short name, English name, version code).
    pub fn local_book_names(&self) -> Result<Vec<(String, String, String, String)>, ContentError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT json_extract(metadata, '$.book'), COALESCE(json_extract(metadata, '$.short'), ''),
                    json_extract(metadata, '$.english'), id
             FROM content_items
             WHERE item_type = 'bible' AND json_extract(metadata, '$.english') IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            let id: String = r.get(3)?;
            let code = id.split('-').nth(1).unwrap_or_default().to_string();
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, code))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- Section retrieval (for the Display Engine) -----------------------

    /// Fetch named sections (e.g. specific Bible verses) from the search
    /// index, returned in the order requested. Scripture verses are single
    /// lines.
    pub fn get_sections_by_keys(
        &self,
        item_id: &str,
        keys: &[String],
    ) -> Result<Vec<LabeledSection>, ContentError> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        for k in keys.iter().flat_map(|k| model::verse_keys(k)) {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT section_label, text FROM search_index
                     WHERE item_id = ?1 AND section_key = ?2",
                    params![item_id, k],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((label, text)) = row {
                out.push(LabeledSection {
                    key: k,
                    label,
                    lines: vec![text],
                    verses: Vec::new(),
                });
            }
        }
        Ok(out)
    }

    /// Fetch all sections of a song/hymn/book/document item from its body
    /// (preserving line breaks), plus the index of the requested key.
    pub fn get_song_sections(
        &self,
        item_id: &str,
        key: &str,
    ) -> Result<Option<(usize, Vec<LabeledSection>)>, ContentError> {
        let Some(item) = self.get_item(item_id)? else {
            return Ok(None);
        };
        let parts = item.parts();
        // A part that is sung, else any written part: then the song is walked
        // as it is written.
        if let Some(i) = parts.iter().position(|p| p.key == key) {
            return Ok(Some((i, parts)));
        }
        let mut plain = item;
        if let Some(body) = plain.body.as_object_mut() {
            body.remove("order");
        }
        let written = plain.parts();
        Ok(match written.iter().position(|p| p.key == key) {
            Some(i) => Some((i, written)),
            // The song was edited since it was queued: start at the beginning.
            None if !parts.is_empty() => Some((0, parts)),
            None => None,
        })
    }

    /// Fetch ALL verses of the chapter that `key` belongs to ("john.3.16" →
    /// all of John 3, in verse order), plus the index of the requested verse.
    /// Lets the operator step through the chapter with Next/Prev.
    pub fn get_chapter_sections(
        &self,
        item_id: &str,
        key: &str,
    ) -> Result<Option<(usize, Vec<LabeledSection>)>, ContentError> {
        let parts: Vec<&str> = key.split('.').collect();
        if parts.len() != 3 {
            return Ok(None);
        }
        let prefix = format!("{}.{}.", parts[0], parts[1]);
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT section_key, section_label, text FROM search_index
             WHERE item_id = ?1 AND section_key LIKE ?2
             ORDER BY rowid",
        )?;
        let pattern = format!("{prefix}%");
        let rows = stmt.query_map(params![item_id, pattern], |r| {
            Ok(LabeledSection {
                key: r.get(0)?,
                label: r.get(1)?,
                lines: vec![r.get::<_, String>(2)?],
                verses: Vec::new(),
            })
        })?;
        let sections: Vec<LabeledSection> = rows.collect::<Result<Vec<_>, _>>()?;
        if sections.is_empty() {
            return Ok(None);
        }
        let index = sections.iter().position(|s| s.key == key).unwrap_or(0);
        Ok(Some((index, sections)))
    }

    // ---- Service sessions ---------------------------------------------------

    pub fn insert_session(&self, id: &str, name: &str) -> Result<(), ContentError> {
        self.conn.lock().execute(
            "INSERT INTO service_sessions (id, name, started_at)
             VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
            params![id, name],
        )?;
        Ok(())
    }

    pub fn end_session(&self, id: &str) -> Result<(), ContentError> {
        self.conn.lock().execute(
            "UPDATE service_sessions SET ended_at = strftime('%Y-%m-%dT%H:%M:%SZ','now')
             WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn delete_session(&self, id: &str) -> Result<(), ContentError> {
        self.conn.lock().execute(
            "DELETE FROM service_sessions WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn add_session_item(
        &self,
        session_id: &str,
        slot: u8,
        kind: &str,
        title: &str,
        label: &str,
    ) -> Result<(), ContentError> {
        self.conn.lock().execute(
            "INSERT INTO session_items (session_id, slot, kind, title, label)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, slot, kind, title, label],
        )?;
        Ok(())
    }

    // ---- Service queue -------------------------------------------------------

    pub fn queue_add(
        &self,
        item_id: &str,
        key: &str,
        label: &str,
        title: &str,
        kind: &str,
    ) -> Result<(), ContentError> {
        let mut conn = self.conn.lock();
        let pos: i64 = conn.query_row(
            "SELECT COALESCE(MAX(pos), 0) + 1 FROM service_queue",
            [],
            |r| r.get(0),
        )?;
        conn.execute(
            "INSERT INTO service_queue (item_id, key, label, title, kind, pos)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![item_id, key, label, title, kind, pos],
        )?;
        Ok(())
    }

    pub fn queue_list(&self) -> Result<Vec<QueueItem>, ContentError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, item_id, key, label, title, kind
             FROM service_queue ORDER BY pos, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(QueueItem {
                id: r.get(0)?,
                item_id: r.get(1)?,
                key: r.get(2)?,
                label: r.get(3)?,
                title: r.get(4)?,
                kind: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn queue_remove(&self, id: i64) -> Result<(), ContentError> {
        self.conn
            .lock()
            .execute("DELETE FROM service_queue WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn queue_clear(&self) -> Result<(), ContentError> {
        self.conn.lock().execute("DELETE FROM service_queue", [])?;
        Ok(())
    }

    /// Swap an item's position with its neighbor (delta -1 / +1).
    pub fn queue_move(&self, id: i64, delta: i32) -> Result<(), ContentError> {
        let mut conn = self.conn.lock();
        let items: Vec<(i64, i64)> = {
            let mut stmt = conn.prepare("SELECT id, pos FROM service_queue ORDER BY pos, id")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let Some(idx) = items.iter().position(|(i, _)| *i == id) else {
            return Ok(());
        };
        let other = match delta {
            -1 if idx > 0 => Some(idx - 1),
            1 if idx + 1 < items.len() => Some(idx + 1),
            _ => None,
        };
        if let Some(o) = other {
            let (a, b) = (items[idx], items[o]);
            conn.execute("UPDATE service_queue SET pos = ?1 WHERE id = ?2", params![b.1, a.0])?;
            conn.execute("UPDATE service_queue SET pos = ?1 WHERE id = ?2", params![a.1, b.0])?;
        }
        Ok(())
    }

    // ---- Settings ----------------------------------------------------------

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, ContentError> {
        let conn = self.conn.lock();
        let v = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), ContentError> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    // ---- Stats -----------------------------------------------------------

    pub fn stats(&self) -> Result<serde_json::Value, ContentError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT item_type, COUNT(*) FROM content_items GROUP BY item_type")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut by_type = serde_json::Map::new();
        let mut total = 0i64;
        for row in rows {
            let (t, n) = row?;
            total += n;
            by_type.insert(t, serde_json::json!(n));
        }
        Ok(serde_json::json!({ "total": total, "byType": by_type }))
    }
}

fn parse_json_column<T: serde::de::DeserializeOwned>(
    s: String,
) -> rusqlite::Result<T> {
    serde_json::from_str(&s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            Box::new(e),
        )
    })
}

fn insert_search_row(
    tx: &rusqlite::Transaction,
    item_id: &str,
    key: &str,
    label: &str,
    text: &str,
) -> Result<(), ContentError> {
    tx.prepare_cached(
        "INSERT INTO search_index (item_id, section_key, section_label, text)
         VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![item_id, key, label, text])?;
    insert_fts_row(tx, item_id, key, label, text)
}

fn insert_fts_row(
    tx: &rusqlite::Transaction,
    item_id: &str,
    key: &str,
    label: &str,
    text: &str,
) -> Result<(), ContentError> {
    tx.prepare_cached(
        "INSERT INTO search_fts (text, section_label, item_id, section_key)
         VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![model::plain_letters(text), model::plain_letters(label), item_id, key])?;
    Ok(())
}

/// Give a library from an older version, or from an older backup, the Bibles
/// added since and a search index of plain letters.
fn bring_up_to_date(tx: &rusqlite::Transaction) -> Result<(), ContentError> {
    let own: Vec<(String, String, String, String)> = tx
        .prepare(
            "SELECT item_id, section_key, section_label, text FROM search_index
             WHERE item_id NOT LIKE 'bible-%' ORDER BY rowid",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    tx.execute("DELETE FROM search_fts WHERE item_id NOT LIKE 'bible-%'", [])?;
    for (item_id, key, label, text) in &own {
        insert_fts_row(tx, item_id, key, label, text)?;
    }
    seed::seed_hymns(tx)?;
    seed::seed_bibles(tx)
}

/// A search snippet comes from the index, in plain letters. Find the same
/// place in the original text and keep the [ ] marks.
fn original_spelling(snippet: &str, original: &str) -> String {
    let letters: Vec<char> = original.chars().collect();
    let plain: Vec<char> = model::plain_letters(original).chars().collect();
    let inner = snippet.strip_prefix('…').unwrap_or(snippet);
    let inner = inner.strip_suffix('…').unwrap_or(inner);
    let wanted: Vec<char> = inner.chars().filter(|c| !matches!(c, '[' | ']')).collect();
    let place = plain.windows(wanted.len().max(1)).position(|w| w == wanted.as_slice());
    let Some(mut at) = place else { return snippet.to_string() };
    let mut out = String::new();
    let mut take = |c: char| {
        out.push(if matches!(c, '[' | ']') {
            c
        } else {
            at += 1;
            letters[at - 1]
        })
    };
    inner.chars().for_each(&mut take);
    let start = if snippet.starts_with('…') && !snippet.is_empty() && inner.len() < snippet.len() { "…" } else { "" };
    let end = if snippet.ends_with('…') { "…" } else { "" };
    format!("{start}{out}{end}")
}

/// Turn a free-text query into an FTS5 query of prefix-AND terms.
fn build_fts_query(query: &str) -> String {
    model::plain_letters(query)
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{}\"*", w.replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn default_data_dir() -> Result<PathBuf, ContentError> {
    // Windows-first: %APPDATA%\BibleLive. Other platforms fall back sensibly.
    Ok(dirs_fallback())
}

/// Where the database, crash logs and settings live (for the Tools menu).
pub fn data_dir() -> PathBuf {
    default_data_dir().unwrap_or_else(|_| dirs_fallback())
}

/// One planned entry in the service queue (Live page).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueItem {
    pub id: i64,
    pub item_id: String,
    pub key: String,
    pub label: String,
    pub title: String,
    pub kind: String,
}

/// JSON value → SQLite parameter for backup restore (backups only ever
/// contain the text/integral values SQLite produced).
fn json_to_sql(v: &serde_json::Value) -> rusqlite::types::Value {
    match v {
        serde_json::Value::Null => rusqlite::types::Value::Null,
        serde_json::Value::Bool(b) => rusqlite::types::Value::Integer(*b as i64),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                rusqlite::types::Value::Integer(i)
            } else {
                rusqlite::types::Value::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => rusqlite::types::Value::Text(s.clone()),
        other => rusqlite::types::Value::Text(other.to_string()),
    }
}

fn dirs_fallback() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("BibleLive");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".biblelive");
    }
    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_store(tag: &str) -> ContentStore {
        let dir = std::env::temp_dir().join(format!(
            "biblelive-test-{}-{}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        ContentStore::open_at(dir).expect("open test store")
    }

    #[test]
    fn seeds_and_searches_bundled_library() {
        let store = test_store("seed");
        let stats = store.stats().unwrap();
        // 66 books in 6 Bibles + 324 hymns + 3 starter slide sets.
        assert_eq!(stats["total"], serde_json::json!(723));

        // Exact quotation should find John 3:16 in BOTH translations.
        let hits = store.search("For God so loved the world", 10).unwrap();
        assert!(
            hits.iter()
                .any(|h| h.section_key == "john.3.16" && h.item_title.ends_with("(KJV)")),
            "expected KJV John 3:16 in {hits:?}"
        );
        assert!(
            hits.iter()
                .any(|h| h.section_key == "john.3.16" && h.item_title.ends_with("(ASV)")),
            "expected ASV John 3:16 in {hits:?}"
        );

        // Hymn search across content types.
        let hits = store.search("amazing grace how sweet the sound", 5).unwrap();
        assert!(
            hits.iter()
                .any(|h| h.item_title == "Amazing Grace" && h.section_label.contains("Verse 1")),
            "expected Amazing Grace verse 1 in {hits:?}"
        );
    }

    #[test]
    fn canonical_order_and_testaments() {
        let store = test_store("order");
        let bible = model::ItemType::Bible;

        // Bible order: all six Genesis books first, all six Revelations last.
        let items = store.list_items(Some(&bible), None, None, "canonical", 5000, 0).unwrap();
        assert_eq!(items.len(), 396); // 66 books × 6 Bibles
        assert!(items[..6].iter().all(|i| i.id.ends_with("-genesis")));
        assert!(items[390..].iter().all(|i| i.id.ends_with("-revelation")));
        assert!(items[234..240].iter().all(|i| i.id.ends_with("-matthew")));

        // Old Testament: 39 books, Genesis in, Matthew out.
        let ot = store.list_items(Some(&bible), None, Some("ot"), "canonical", 5000, 0).unwrap();
        assert_eq!(ot.len(), 39 * 6);
        assert!(ot.iter().any(|i| i.title == "1 Mose (Asante Twi)"));
        assert!(!ot.iter().any(|i| i.title == "Matthew (KJV)"));

        // New Testament: 27 books, Matthew in, Malachi out.
        let nt = store.list_items(Some(&bible), None, Some("nt"), "canonical", 5000, 0).unwrap();
        assert_eq!(nt.len(), 27 * 6);
        assert!(nt.iter().any(|i| i.title == "Matthew (KJV)"));
        assert!(!nt.iter().any(|i| i.title == "Malachi (KJV)"));

        // Title descending sorts Z→A.
        let desc = store.list_items(Some(&bible), None, None, "title-desc", 200, 0).unwrap();
        assert!(desc[0].title.as_str() > desc[1].title.as_str());
    }

    /// Someone updating, or restoring an old backup, gets the Twi and Ewe
    /// Bibles and keeps their own songs, findable in plain letters.
    #[test]
    fn older_libraries_get_the_new_bibles() {
        let dir = std::env::temp_dir().join(format!("biblelive-test-upgrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = ContentStore::open_at(dir.clone()).unwrap();
        let song = import::import_text(
            "my-song".into(),
            "Me dɔ wo".into(),
            model::ItemType::Song,
            "[Verse 1]\nMeyi wo ayɛ Onyankopɔn",
            "en",
            "unknown",
        )
        .unwrap();
        store.insert_item(&song).unwrap();
        store.set_setting("church", "ours").unwrap();
        {
            // Back to how version 4 left it.
            let conn = store.conn.lock();
            for table in ["search_index", "search_fts"] {
                for code in ["asante", "akuapem", "ewe"] {
                    conn.execute(&format!("DELETE FROM {table} WHERE item_id LIKE 'bible-{code}-%'"), []).unwrap();
                }
            }
            conn.execute("DELETE FROM content_items WHERE language != 'en'", []).unwrap();
            conn.execute("UPDATE search_fts SET text = 'Meyi wo ayɛ Onyankopɔn' WHERE item_id = 'my-song'", []).unwrap();
            conn.execute_batch("PRAGMA user_version = 4;").unwrap();
        }
        let old_backup = store.export_all().unwrap();
        assert_eq!(store.stats().unwrap()["total"], serde_json::json!(526));
        drop(store);

        let check = |store: &ContentStore| {
            assert_eq!(store.stats().unwrap()["total"], serde_json::json!(724));
            for q in ["ayɛ onyankopɔn", "aye onyankopon"] {
                let hits = store.search_kind(q, false, false, 5).unwrap();
                assert_eq!(hits.len(), 1, "{q}");
                assert_eq!(hits[0].snippet, "Meyi wo [ayɛ] [Onyankopɔn]");
            }
            let (_, john) = store.get_chapter_sections("bible-ewe-john", "john.3.16").unwrap().unwrap();
            assert_eq!((john.len(), john[15].label.as_str()), (36, "Yohanes 3:16"));
            assert_eq!(store.get_setting("church").unwrap().as_deref(), Some("ours"));
        };
        let t = std::time::Instant::now();
        let store = ContentStore::open_at(dir.clone()).unwrap();
        println!("update took {} ms", t.elapsed().as_millis());
        check(&store);
        store.import_all(&old_backup).unwrap();
        check(&store);
        let t = std::time::Instant::now();
        drop(store);
        check(&ContentStore::open_at(dir).unwrap());
        println!("next start and checks took {} ms", t.elapsed().as_millis());

        // Speech is English only, so what it hears is not looked up in Twi.
        let store = test_store("heard");
        assert!(store.search_phrase("\"onyankopon\"", 6).unwrap().is_empty());
        assert!(!store.search("onyankopon", 6).unwrap().is_empty());
    }

    #[test]
    fn import_and_reindex() {
        let store = test_store("import");
        let item = import::import_text(
            "test-song-1".into(),
            "Test Song".into(),
            model::ItemType::Song,
            "[Verse 1]\nGrace led me home today\nSafe through storms and wind\n\n[Chorus]\nSing praise to the King",
            "en",
            "public-domain",
        )
        .unwrap();
        store.insert_item(&item).unwrap();

        let hits = store.search("storms wind", 5).unwrap();
        assert!(hits.iter().any(|h| h.item_id == "test-song-1" && h.section_label == "Verse 1"));

        // Copyrighted content must default to private.
        let item = import::import_text(
            "test-doc-1".into(),
            "Private Doc".into(),
            model::ItemType::Document,
            "Some copyrighted text for testing purposes",
            "en",
            "copyrighted",
        )
        .unwrap();
        assert_eq!(item.visibility, "private");

        store.delete_item("test-song-1").unwrap();
        let hits = store.search("storms wind", 5).unwrap();
        assert!(!hits.iter().any(|h| h.item_id == "test-song-1"));
    }

    #[test]
    fn chapter_loading() {
        let store = test_store("chapter");
        let (idx, sections) = store
            .get_chapter_sections("bible-kjv-john", "john.3.16")
            .unwrap()
            .expect("john 3 exists");
        assert_eq!(sections.len(), 36); // John 3 has 36 verses
        assert_eq!(idx, 15); // verse 16 is at index 15
        assert_eq!(sections[0].label, "John 3:1");
        assert_eq!(sections[15].label, "John 3:16");
        assert!(sections[15].lines[0].contains("For God so loved"));
    }

    /// A range is one screen, the verses around it stay single, and a long
    /// one is divided into readable screens.
    #[test]
    fn verses_joined() {
        use model::{join_verses, verse_keys, verse_pages};
        let store = test_store("joined");
        let chapter = |item: &str, key: &str| store.get_chapter_sections(item, key).unwrap().unwrap().1;
        assert_eq!(verse_keys("john.3.16"), ["john.3.16"]);
        assert_eq!(verse_keys("verse-1"), ["verse-1"]);
        assert_eq!(verse_keys("john.3.18-16"), ["john.3.18-16"]);

        let keys = verse_keys("john.3.16-18");
        assert_eq!(keys, ["john.3.16", "john.3.17", "john.3.18"]);
        let john = chapter("bible-kjv-john", "john.3.16");
        let pages = verse_pages(&john, &keys);
        let joined = join_verses(john, &pages);
        assert_eq!(joined.len(), 34);
        assert_eq!((joined[14].label.as_str(), joined[16].label.as_str()), ("John 3:15", "John 3:19"));
        assert_eq!(joined[15].label, "John 3:16-18");
        assert_eq!(joined[15].verses, ["16", "17", "18"]);
        assert_eq!(joined[15].lines.len(), 3);

        let twi = join_verses(chapter("bible-asante-john", "john.3.16"), &pages);
        assert_eq!((twi[15].key.as_str(), twi[15].label.as_str()), ("john.3.16", "Yohane 3:16-18"));

        let psalm = chapter("bible-kjv-psalms", "psalms.119.1");
        let pages = verse_pages(&psalm, &verse_keys("psalms.119.1-176"));
        let joined = join_verses(psalm, &pages);
        assert!(joined.len() > 10 && joined.len() < 60, "{}", joined.len());
        assert!(joined.iter().all(|s| s.lines.join(" ").len() < 700));
        assert_eq!(joined.iter().map(|s| s.lines.len()).sum::<usize>(), 176);
    }

    /// Custom slides: a slide item's sections index, search, and load
    /// through the same section path the projector uses.
    #[test]
    fn slide_sections_roundtrip() {
        let store = test_store("slide");
        let item = model::ContentItem {
            // distinct from the seeded starter ids (slide-welcome etc.)
            id: "slide-test-custom".into(),
            item_type: model::ItemType::Slide,
            title: "Welcome".into(),
            language: "en".into(),
            license: "public-domain".into(),
            visibility: "public".into(),
            metadata: serde_json::json!({}),
            body: serde_json::json!({
                "sections": [
                    { "label": "Welcome", "lines": ["Welcome to church", "We are glad you are here"] },
                    { "label": "Announcement", "lines": ["Bible study on Friday at 6 pm"] },
                ]
            }),
        };
        store.insert_item(&item).unwrap();

        assert_eq!(model::ItemType::from_str_lossy("slide"), model::ItemType::Slide);

        // Searchable like everything else.
        let hits = store.search("glad you are here", 5).unwrap();
        assert!(hits.iter().any(|h| h.item_id == "slide-test-custom" && h.section_label == "Welcome"));

        // The projector loads sections by key ("{slug}-{n}") and walks them.
        let found = store.get_song_sections("slide-test-custom", "welcome-1").unwrap();
        let (idx, sections) = found.expect("slide sections load");
        assert_eq!(idx, 0);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].key, "welcome-1");
        assert_eq!(sections[1].key, "announcement-2");
        assert_eq!(sections[1].label, "Announcement");
        assert_eq!(sections[1].lines, vec!["Bible study on Friday at 6 pm".to_string()]);

        // Starting from the second slide positions there.
        let (idx, _) = store
            .get_song_sections("slide-test-custom", "announcement-2")
            .unwrap()
            .expect("second slide key resolves");
        assert_eq!(idx, 1);
    }

    /// The hymns arrive in a library that had the first twelve. What someone
    /// changed stays, and a hymn deleted later does not come back.
    #[test]
    fn older_libraries_get_the_new_hymns() {
        let path = std::env::temp_dir().join(format!("biblelive-hymns-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let count = |s: &ContentStore| s.list_items(Some(&model::ItemType::Hymn), None, None, "title-asc", 1000, 0).unwrap().len();
        {
            let store = ContentStore::open_at(path.clone()).unwrap();
            let mut item = store.get_item("hymn-amazing-grace").unwrap().unwrap();
            item.title = "Our Amazing Grace".into();
            store.update_item(&item).unwrap();
            let conn = store.conn.lock();
            conn.execute_batch(
                "UPDATE content_items SET updated_at = datetime('now', '+1 day') WHERE id = 'hymn-amazing-grace';
                 UPDATE content_items SET body = '{\"sections\":[]}' WHERE id = 'hymn-blessed-assurance';
                 DELETE FROM content_items WHERE item_type = 'hymn'
                    AND id NOT IN ('hymn-amazing-grace', 'hymn-blessed-assurance');
                 DELETE FROM search_fts WHERE item_id LIKE 'hymn-%';
                 PRAGMA user_version = 5;",
            )
            .unwrap();
        }
        let store = ContentStore::open_at(path.clone()).unwrap();
        assert_eq!(count(&store), 324);
        assert_eq!(store.get_item("hymn-amazing-grace").unwrap().unwrap().title, "Our Amazing Grace");
        assert_eq!(store.get_song_sections("hymn-blessed-assurance", "verse-1-1").unwrap().unwrap().1.len(), 6);
        assert!(!store.search("solid rock i stand", 5).unwrap().is_empty());

        store.delete_item("hymn-and-can-it-be").unwrap();
        store.conn.lock().execute_batch("PRAGMA user_version = 5;").unwrap();
        drop(store);
        let store = ContentStore::open_at(path.clone()).unwrap();
        assert_eq!(count(&store), 323);
        drop(store);
        let _ = std::fs::remove_dir_all(&path);
    }

    /// A chorus is written once and sung after each verse; a hymn is found by
    /// its number; an edited song that was queued still opens.
    #[test]
    fn singing_order_and_hymn_numbers() {
        let store = test_store("singing");
        let mut item = import::import_text(
            "hymn-test-order".into(),
            "Test Hymn".into(),
            model::ItemType::Hymn,
            "1\nfirst verse\n\nChorus:\nsing it again\n\n2\nsecond verse",
            "en",
            "public-domain",
        )
        .unwrap();
        item.metadata["hymnals"] = serde_json::json!([
            { "book": "Methodist Hymn Book", "number": "9427" },
            { "book": "Presbyterian Hymn Book", "number": "9012" }
        ]);
        store.insert_item(&item).unwrap();

        let walk = |key: &str| {
            let (i, parts) = store.get_song_sections("hymn-test-order", key).unwrap().unwrap();
            (i, parts.iter().map(|p| p.label.clone()).collect::<Vec<_>>())
        };
        let sung = ["Verse 1", "Chorus", "Verse 2", "Chorus"].map(String::from).to_vec();
        assert_eq!(walk("chorus-2"), (1, sung.clone()));
        assert_eq!(walk("chorus-2~2"), (3, sung.clone()));
        assert_eq!(walk("old-name-7"), (0, sung));

        for q in ["9427", "MHB 9427", "mhb9427x 9427", "methodist 9427", "phb 9012"] {
            let n = store.find_hymn_number(q).unwrap().len();
            assert_eq!(n, usize::from(!q.contains('x')), "{q}");
        }
        for q in ["phb 9427", "john 9427", "942", "methodist", ""] {
            assert!(store.find_hymn_number(q).unwrap().is_empty(), "{q}");
        }
        let listed = store.list_items(None, Some("Test Hymn"), None, "title-asc", 5, 0).unwrap();
        assert_eq!(listed[0].hymnals[1].number, "9012");

        // Left out of the order: walked as written.
        item.body["order"] = serde_json::json!([0, 2]);
        store.update_item(&item).unwrap();
        assert_eq!(walk("chorus-2"), (1, ["Verse 1", "Chorus", "Verse 2"].map(String::from).to_vec()));
    }

    #[test]
    fn docx_import() {
        // Build a minimal .docx (zip containing word/document.xml) in temp.
        let path = std::env::temp_dir().join(format!("biblelive-test-{}.docx", std::process::id()));
        let xml = r#"<?xml version="1.0"?><w:document xmlns:w="w"><w:body><w:p><w:r><w:t>Praise the Lord in the morning</w:t></w:r></w:p><w:p><w:r><w:t>and bless His holy name forever</w:t></w:r></w:p></w:body></w:document>"#;
        {
            let file = std::fs::File::create(&path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zip, xml.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        let item = import::import_file(
            "test-docx-1".into(),
            "Docx Import".into(),
            model::ItemType::Document,
            &path,
            "en",
            "public-domain",
        )
        .unwrap();
        let _ = std::fs::remove_file(&path);

        let store = test_store("docx");
        store.insert_item(&item).unwrap();
        let hits = store.search("holy name forever", 5).unwrap();
        assert!(
            hits.iter().any(|h| h.item_id == "test-docx-1"),
            "expected docx content searchable"
        );
    }

    /// Backup/restore: a full snapshot round-trips content, settings and
    /// sessions into a fresh store; a bad file is rejected BEFORE wiping.
    #[test]
    fn backup_restore_roundtrip() {
        let source = test_store("backup-src");
        let item = import::import_text(
            "backup-song-1".into(),
            "Backup Song".into(),
            model::ItemType::Song,
            "[Verse 1]\ngrace that keeps on giving",
            "en",
            "public-domain",
        )
        .unwrap();
        source.insert_item(&item).unwrap();
        source.set_setting("display_style_1", r#"{"fontFamily":"x"}"#).unwrap();
        source.insert_session("sess-1", "Sunday").unwrap();

        let snap = source.export_all().unwrap();
        assert_eq!(snap["format"], "biblelive-backup");
        assert!(snap["content_items"].as_array().unwrap().len() > 140);
        assert!(!snap["settings"].as_array().unwrap().is_empty());

        let target = test_store("backup-dst");
        // Store a marker that must disappear on restore.
        target
            .set_setting("restore-should-delete-me", "yes")
            .unwrap();
        target.import_all(&snap).unwrap();

        assert!(target.get_item("backup-song-1").unwrap().is_some());
        assert_eq!(
            target.get_setting("display_style_1").unwrap().as_deref(),
            Some(r#"{"fontFamily":"x"}"#)
        );
        assert!(target.get_setting("restore-should-delete-me").unwrap().is_none());
        let hits = target.search("grace that keeps on giving", 5).unwrap();
        assert!(hits.iter().any(|h| h.item_id == "backup-song-1"));

        // Foreign garbage is refused without touching the target.
        let before = target.get_item("backup-song-1").unwrap().is_some();
        assert!(target.import_all(&serde_json::json!({"nope": true})).is_err());
        assert_eq!(target.get_item("backup-song-1").unwrap().is_some(), before);
    }

    /// Service queue: append order, move up/down swaps neighbors,
    /// remove and clear.
    #[test]
    fn queue_add_move_remove() {
        let store = test_store("queue");
        for (i, label) in ["A", "B", "C"].iter().enumerate() {
            store.queue_add("bible-kjv-john", &format!("john.3.{}", 16 + i), label, "John (KJV)", "scripture").unwrap();
        }
        let q = store.queue_list().unwrap();
        assert_eq!(q.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(), vec!["A", "B", "C"]);

        // Move B to front.
        store.queue_move(q[1].id, -1).unwrap();
        let q = store.queue_list().unwrap();
        assert_eq!(q.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(), vec!["B", "A", "C"]);
        // Moving the first item up is a no-op.
        store.queue_move(q[0].id, -1).unwrap();
        assert_eq!(store.queue_list().unwrap()[0].label, "B");

        store.queue_remove(q[2].id).unwrap();
        assert_eq!(store.queue_list().unwrap().len(), 2);
        store.queue_clear().unwrap();
        assert!(store.queue_list().unwrap().is_empty());
    }

    /// Song XML imports: OpenLyrics (structured) and OpenSong (bracket
    /// markers) both produce labeled sections, and the file's own title
    /// and author win over the dialog's.
    #[test]
    fn openlyrics_and_opsong_import() {
        let openlyrics = r#"<?xml version="1.0" encoding="UTF-8"?>
<lyrics xmlns="http://openlyrics.info/namespace/2009/song" version="0.8">
  <properties>
    <titles><title>Amazing Grace</title></titles>
    <authors><author>John Newton</author></authors>
  </properties>
  <lyrics>
    <verse name="v1">
      <lines>Amazing grace how sweet the sound<br/>That saved a wretch like me</lines>
    </verse>
    <verse name="c1">
      <lines>I once was lost but now am found</lines>
    </verse>
  </lyrics>
</lyrics>"#;
        let item = import::import_song_xml(
            "song-ol".into(),
            "dialog title".into(),
            model::ItemType::Song,
            openlyrics,
            "en",
            "public-domain",
        )
        .unwrap();
        assert_eq!(item.title, "Amazing Grace", "file title wins");
        assert_eq!(item.metadata["author"], "John Newton");
        let secs = item.body["sections"].as_array().unwrap();
        assert_eq!(secs.len(), 2);
        assert_eq!(secs[0]["label"], "Verse 1");
        assert_eq!(secs[0]["lines"].as_array().unwrap().len(), 2, "<br/> splits lines");
        assert_eq!(secs[1]["label"], "Chorus 1");

        let opsong = r#"<song>
  <title>Blessed Assurance</title>
  <author>Fanny Crosby</author>
  <lyrics>[V1]
Blessed assurance Jesus is mine
O what a foretaste of glory divine
.
[C]
This is my story this is my song</lyrics>
</song>"#;
        let item = import::import_song_xml(
            "song-os".into(),
            "dialog title".into(),
            model::ItemType::Song,
            opsong,
            "en",
            "public-domain",
        )
        .unwrap();
        assert_eq!(item.title, "Blessed Assurance");
        let secs = item.body["sections"].as_array().unwrap();
        assert_eq!(secs.len(), 2);
        assert_eq!(secs[0]["label"], "Verse 1");
        assert_eq!(secs[0]["lines"].as_array().unwrap().len(), 2);
        assert_eq!(secs[1]["label"], "Chorus");

        // Unrecognized XML is refused with a clear error.
        assert!(import::import_song_xml(
            "x".into(), "t".into(), model::ItemType::Song, "<root/>", "en", "cc0"
        )
        .is_err());
    }
}