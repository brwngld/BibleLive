//! Bundled library seeding: the English, Twi and Ewe Bibles, and public-domain hymns.
//! Runs once on first launch (when the content database is empty), and the
//! Bible half re-runs when the bundled text is newer than the seeded one.

use super::model::{slugify, strip_braces, ContentItem, ItemType};
use super::ContentError;
use rusqlite::{OptionalExtension, Transaction};
use serde_json::json;

/// A Bible that comes with the app. Books are library items named
/// `bible-<code>-<book>`, with the English book name in every language.
pub struct Bible {
    pub code: &'static str,
    /// Shown in menus and above a column on screen.
    pub name: &'static str,
    language: &'static str,
    license: &'static str,
    /// The publisher's notice, where the licence asks for one.
    credit: Option<&'static str>,
    pub(crate) file: &'static str,
}

macro_rules! bundled {
    ($file:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../resources/", $file))
    };
}

const TWI_CREDIT: &str = "© 1996, 2020 Biblica, Inc. Used under CC BY-SA 4.0. Headings and notes left out. The original is free at www.biblica.com and open.bible.";
const EWE_CREDIT: &str = "© 1988, 2006, 2020 Biblica, Inc. Used under CC BY-SA 4.0. Headings and notes left out. The original is free at www.biblica.com and open.bible.";

pub const BIBLES: [Bible; 6] = [
    Bible { code: "kjv", name: "KJV", language: "en", license: "public-domain", credit: None, file: bundled!("kjv.json") },
    Bible { code: "asv", name: "ASV", language: "en", license: "public-domain", credit: None, file: bundled!("asv.json") },
    Bible { code: "web", name: "WEB", language: "en", license: "public-domain", credit: None, file: bundled!("web.json") },
    Bible { code: "asante", name: "Asante Twi", language: "tw", license: "cc-by-sa", credit: Some(TWI_CREDIT), file: bundled!("twi-asante.json") },
    Bible { code: "akuapem", name: "Akuapem Twi", language: "tw", license: "cc-by-sa", credit: Some(TWI_CREDIT), file: bundled!("twi-akuapem.json") },
    Bible { code: "ewe", name: "Ewe", language: "ee", license: "cc-by-sa", credit: Some(EWE_CREDIT), file: bundled!("ewe.json") },
];

impl Bible {
    pub fn is_english(&self) -> bool {
        self.language == "en"
    }
}

pub fn is_bible(code: &str) -> bool {
    BIBLES.iter().any(|b| b.code == code)
}

/// The bundled Bible a library item belongs to.
pub fn bible_of(item_id: &str) -> Option<&'static Bible> {
    let code = item_id.strip_prefix("bible-")?.split('-').next()?;
    BIBLES.iter().find(|b| b.code == code)
}

const HYMNS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../resources/hymns.json"
));

/// Bump when the bundled Bible text changes materially; existing databases
/// re-seed their Bibles (hymns and user content untouched).
pub const BIBLE_TEXT_VERSION: i64 = 4;

/// From this version the library has the Twi and Ewe Bibles, and its search
/// index holds plain letters (see `plain_letters`).
pub const LOCAL_BIBLES_VERSION: i64 = 5;

/// From this version the library has the hymns of the churches, in groups,
/// instead of the first twelve.
pub const HYMNS_VERSION: i64 = 6;

/// Bump when bundled non-Bible seeds change; older databases re-seed the
/// additions (additive, existing items refreshed by id).
pub const SLIDES_VERSION: i64 = 3;

#[derive(serde::Deserialize)]
struct BibleBook {
    name: String,
    /// The book's own name and short name, where the Bible is not English.
    local: Option<String>,
    short: Option<String>,
    #[serde(default)]
    chapters: Vec<Vec<String>>,
}

#[derive(serde::Deserialize)]
struct HymnSeed {
    title: String,
    #[serde(default = "default_language")]
    language: String,
    license: String,
    #[serde(default)]
    metadata: serde_json::Value,
    sections: Vec<serde_json::Value>,
    /// The singing order, where it is not the order of the sections.
    order: Option<Vec<usize>>,
}

fn default_language() -> String {
    "en".to_string()
}

/// Ewe puts the number last ("Mose 1"), which cannot be told from a chapter
/// in "Mose 1 3:16". Shown as "1 Mose 3:16", the way Twi and English do it.
fn number_first(name: &str) -> String {
    match name.rsplit_once(' ') {
        Some((book, n)) if n.len() == 1 && n.starts_with(|c: char| c.is_ascii_digit()) => format!("{n} {book}"),
        _ => name.to_string(),
    }
}

/// Seed one Bible: one content item per book (66 items), every verse indexed.
fn seed_bible(tx: &Transaction, bible: &Bible) -> Result<(), ContentError> {
    let books: Vec<BibleBook> = serde_json::from_str(bible.file.trim_start_matches('\u{feff}'))?;

    for (book_num, book) in books.iter().enumerate() {
        let slug = slugify(&book.name);
        let name = number_first(book.local.as_deref().unwrap_or(&book.name));
        let chapters: Vec<Vec<String>> = book
            .chapters
            .iter()
            .map(|ch| ch.iter().map(|v| strip_braces(v)).collect())
            .collect();
        let mut metadata = json!({
            "translation": bible.name,
            "book": name,
            "bookNumber": book_num + 1,
        });
        if book.local.is_some() {
            metadata["slug"] = json!(slug);
            metadata["english"] = json!(book.name);
            metadata["short"] = json!(book.short);
        }
        if let Some(credit) = bible.credit {
            metadata["credit"] = json!(credit);
        }

        let item = ContentItem {
            id: format!("bible-{}-{}", bible.code, slug),
            item_type: ItemType::Bible,
            title: format!("{} ({})", name, bible.name),
            language: bible.language.to_string(),
            license: bible.license.to_string(),
            visibility: "public".to_string(),
            metadata,
            body: json!({
                "translation": bible.name,
                "book": name,
                "chapters": chapters,
            }),
        };

        tx.execute(
            "INSERT INTO content_items
                (id, item_type, title, language, license, visibility, metadata, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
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
            super::insert_search_row(tx, &item.id, &s.key, &s.label, &s.text)?;
        }
    }

    Ok(())
}

/// Seed every bundled Bible the library does not have yet.
pub fn seed_bibles(tx: &Transaction) -> Result<(), ContentError> {
    for bible in &BIBLES {
        let there: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM content_items WHERE id LIKE ?1)",
            [format!("bible-{}-%", bible.code)],
            |r| r.get(0),
        )?;
        if !there {
            seed_bible(tx, bible)?;
        }
    }
    Ok(())
}

/// Legacy entry point (empty database): bibles + hymns.
pub fn seed_kjv(tx: &Transaction) -> Result<(), ContentError> {
    seed_bibles(tx)
}

/// Seed the built-in starter slide sets — editable examples so the Slide
/// category is never empty. Re-runs refresh these ids in place; user-made
/// slides are never touched.
pub fn seed_slides(tx: &Transaction) -> Result<(), ContentError> {
    let sets: [(&str, &str, &str, &[(&str, &[&str])]); 3] = [
        (
            "slide-welcome",
            "Welcome",
            "Starter set — edit for your church",
            &[("Welcome", &["Welcome!", "We're glad you're here"])],
        ),
        (
            "slide-announcements",
            "Announcements",
            "Starter set — edit for your church",
            &[
                ("Announcement 1", &["Bible study", "Friday · 6 pm"]),
                ("Announcement 2", &["Choir practice", "Saturday · 10 am"]),
            ],
        ),
        (
            "slide-sermon-points",
            "Sermon points",
            "Starter set — edit for your church",
            &[
                ("Point 1", &["1. God's grace reaches everyone"]),
                ("Point 2", &["2. Grace transforms us"]),
                ("Point 3", &["3. Grace sends us out"]),
            ],
        ),
    ];

    for (id, title, note, sections) in sets {
        // Refresh in place: these three ids are ours to manage.
        tx.execute("DELETE FROM search_index WHERE item_id = ?1", rusqlite::params![id])?;
        tx.execute("DELETE FROM search_fts WHERE item_id = ?1", rusqlite::params![id])?;
        tx.execute("DELETE FROM content_items WHERE id = ?1", rusqlite::params![id])?;

        let secs: Vec<serde_json::Value> = sections
            .iter()
            .map(|(label, lines)| {
                json!({
                    "label": label,
                    "lines": lines.iter().map(|l| l.to_string()).collect::<Vec<_>>(),
                })
            })
            .collect();
        tx.execute(
            "INSERT INTO content_items
                (id, item_type, title, language, license, visibility, metadata, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                id,
                "slide",
                title,
                "en",
                "public-domain",
                "public",
                json!({ "note": note }).to_string(),
                json!({ "sections": secs }).to_string(),
            ],
        )?;

        for (i, (label, lines)) in sections.iter().enumerate() {
            let text = lines.join(" ");
            let key = super::model::section_key(label, i);
            tx.execute(
                "INSERT INTO search_index (item_id, section_key, section_label, text)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![id, key, label, text],
            )?;
            tx.execute(
                "INSERT INTO search_fts (text, section_label, item_id, section_key)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![text, label, id, key],
            )?;
        }
    }
    Ok(())
}

/// Seed the public-domain hymn collection.
/// Add the hymns a library lacks. One that is there is replaced only if nobody
/// has changed it. A library that already had the full set is left alone, so
/// a hymn someone deleted stays deleted.
pub fn seed_hymns(tx: &Transaction) -> Result<(), ContentError> {
    const FIRST_HYMNS: usize = 12;
    #[derive(serde::Deserialize)]
    struct HymnFile {
        items: Vec<HymnSeed>,
    }
    let file: HymnFile = serde_json::from_str(HYMNS_JSON)?;

    // Whether each bundled hymn is there, and if so whether it was changed.
    let mut there = std::collections::HashMap::new();
    for hymn in &file.items {
        let id = format!("hymn-{}", slugify(&hymn.title));
        let changed = tx
            .query_row("SELECT updated_at <> created_at FROM content_items WHERE id = ?1", [&id], |r| r.get::<_, bool>(0))
            .optional()?;
        if let Some(changed) = changed {
            there.insert(id, changed);
        }
    }
    if there.len() > FIRST_HYMNS {
        return Ok(());
    }
    let old: Vec<&str> = there.iter().filter(|(_, changed)| !**changed).map(|(id, _)| id.as_str()).collect();
    if !old.is_empty() {
        let old = serde_json::to_string(&old)?;
        for (table, column) in [("search_index", "item_id"), ("search_fts", "item_id"), ("content_items", "id")] {
            tx.execute(&format!("DELETE FROM {table} WHERE {column} IN (SELECT value FROM json_each(?1))"), [&old])?;
        }
    }

    for hymn in file.items {
        let id = format!("hymn-{}", slugify(&hymn.title));
        if there.get(&id) == Some(&true) {
            continue;
        }
        let mut body = json!({ "sections": hymn.sections });
        if let Some(order) = hymn.order {
            body["order"] = json!(order);
        }
        let item = ContentItem {
            id,
            item_type: ItemType::Hymn,
            title: hymn.title,
            language: hymn.language,
            license: hymn.license,
            visibility: "public".to_string(),
            metadata: hymn.metadata,
            body,
        };

        tx.execute(
            "INSERT INTO content_items
                (id, item_type, title, language, license, visibility, metadata, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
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
            tx.execute(
                "INSERT INTO search_index (item_id, section_key, section_label, text)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![&item.id, s.key, s.label, s.text],
            )?;
            tx.execute(
                "INSERT INTO search_fts (text, section_label, item_id, section_key)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![s.text, s.label, &item.id, s.key],
            )?;
        }
    }

    Ok(())
}
