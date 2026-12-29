//! Search from the admin's phone: a typed reference, a title, or words from
//! a verse or song, all in one box.

use crate::content::model::{ItemType, SearchHit};
use crate::content::{ContentError, ContentStore};
use crate::intelligence::{canonical_book_slug, parse_references};
use regex::Regex;
use serde::Serialize;
use std::sync::OnceLock;

const VERSIONS: [&str; 3] = ["kjv", "asv", "web"];
const MAX_TITLES: usize = 5;
const MAX_SONGS: usize = 5;
const MAX_VERSES: usize = 12;

/// One result. Matching words in `text` are marked with [ ].
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub item_id: String,
    pub key: String,
    pub label: String,
    /// Bible version, or what kind of item this is.
    pub source: String,
    pub text: String,
}

/// Typing on a phone skips the colon: "jn 3 16" means John 3:16 and "ps 23"
/// means Psalm 23. Anything that is not a Bible book is ignored later on.
fn as_reference(query: &str) -> String {
    static P: OnceLock<(Regex, Regex)> = OnceLock::new();
    let (verse, chapter) = P.get_or_init(|| {
        (
            Regex::new(r"^(.*[A-Za-z])\.?\s*(\d{1,3})[\s:.,]+(\d{1,3})(\s*-\s*\d{1,3})?$").unwrap(),
            Regex::new(r"^(.*[A-Za-z])\.?\s*(\d{1,3})$").unwrap(),
        )
    });
    let q = query.trim();
    if verse.is_match(q) {
        verse.replace(q, "$1 $2:$3$4").into()
    } else {
        chapter.replace(q, "$1 chapter $2").into()
    }
}

fn version_of(item_id: &str) -> String {
    item_id.split('-').nth(1).unwrap_or_default().to_uppercase()
}

fn is_song(kind: ItemType) -> bool {
    matches!(kind, ItemType::Hymn | ItemType::Song | ItemType::Slide)
}

fn kind_name(kind: ItemType) -> String {
    match kind {
        ItemType::Hymn => "Hymn",
        ItemType::Slide => "Slide",
        _ => "Song",
    }
    .into()
}

pub fn find(store: &ContentStore, query: &str) -> Result<Vec<Found>, ContentError> {
    let query = query.trim();
    if query.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();

    // 1. A reference, in each version that has the verse.
    for r in parse_references(&as_reference(query)).into_iter().take(2) {
        let slug = canonical_book_slug(&r.book);
        let key = format!("{slug}.{}.{}", r.chapter, r.verse.unwrap_or(1));
        for version in VERSIONS {
            let item_id = format!("bible-{version}-{slug}");
            if let Some(s) = store.get_sections_by_keys(&item_id, &[key.clone()])?.into_iter().next() {
                out.push(Found {
                    item_id,
                    key: key.clone(),
                    label: r.label(),
                    source: version.to_uppercase(),
                    text: s.lines.join(" "),
                });
            }
        }
    }

    // "John 3 16" was a reference and nothing else.
    if !out.is_empty() && query.ends_with(|c: char| c.is_ascii_digit()) {
        return Ok(out);
    }

    // 2. Titles, starting at the first part.
    let mut titles = 0;
    for kind in [ItemType::Hymn, ItemType::Song, ItemType::Slide] {
        for i in store.list_items(Some(&kind), Some(query), None, "title", MAX_TITLES as i64, 0)? {
            let Some(item) = store.get_item(&i.id)?.filter(|_| titles < MAX_TITLES) else { continue };
            let Some(first) = item.search_sections().into_iter().next() else { continue };
            titles += 1;
            out.push(Found {
                item_id: i.id,
                key: first.key,
                label: i.title,
                source: kind_name(kind),
                text: first.text.replace('\n', " "),
            });
        }
    }

    // 3. Words: the exact phrase first, then the same words in any order.
    // Songs come before verses, one result per song. The Bible versions often
    // share the wording, so each verse is listed once.
    let (mut songs, mut verses) = (0, 0);
    // For a single word the two are the same search.
    let passes: &[bool] = if query.contains(char::is_whitespace) { &[true, false] } else { &[false] };
    for &exact in passes {
        for h in store.search_kind(query, false, exact, 60)? {
            if songs < MAX_SONGS && is_song(h.item_type) && !out.iter().any(|f| f.item_id == h.item_id) {
                songs += 1;
                let label = format!("{}, {}", h.item_title, h.section_label);
                out.push(from_hit(h, label));
            }
        }
        for h in store.search_kind(query, true, exact, 40)? {
            if verses < MAX_VERSES && !out.iter().any(|f| f.key == h.section_key) {
                verses += 1;
                let label = h.section_label.clone();
                out.push(from_hit(h, label));
            }
        }
    }
    Ok(out)
}

fn from_hit(h: SearchHit, label: String) -> Found {
    Found {
        source: if h.item_type == ItemType::Bible { version_of(&h.item_id) } else { kind_name(h.item_type) },
        item_id: h.item_id,
        key: h.section_key,
        label,
        text: h.snippet.replace('\n', " "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs on the library that comes with the app.
    #[test]
    fn finds_references_titles_and_words() {
        let dir = std::env::temp_dir().join(format!("biblelive-phonesearch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = ContentStore::open_at(dir).unwrap();
        let search = |q: &str| {
            let t = std::time::Instant::now();
            let found = find(&s, q).unwrap();
            println!("{q:?}: {} results in {} ms", found.len(), t.elapsed().as_millis());
            for f in found.iter().take(4) {
                println!("    {} | {} | {}", f.label, f.source, f.text.chars().take(70).collect::<String>());
            }
            found
        };

        for q in ["John 3:16", "john 3 16", "jn 3 16", "Jn. 3.16", "john3:16", "john 3 16-18"] {
            let found = search(q);
            let ids: Vec<_> = found.iter().take(3).map(|f| f.item_id.as_str()).collect();
            assert_eq!(ids, ["bible-kjv-john", "bible-asv-john", "bible-web-john"], "{q}");
            assert!(found[..3].iter().all(|f| f.key == "john.3.16"), "{q}");
        }
        assert_eq!(search("1 cor 13")[0].key, "1-corinthians.13.1", "a chapter starts at verse 1");
        assert_eq!(search("ps 23")[0].key, "psalms.23.1");
        assert!(search("john 3:99").is_empty(), "no such verse");

        let title = search("amazing grace");
        assert_eq!((title[0].label.as_str(), title[0].source.as_str()), ("Amazing Grace", "Hymn"));
        let words = search("saved a wretch");
        assert!(words[0].label.starts_with("Amazing Grace, "), "{}", words[0].label);

        let verses = search("for god so loved the wor");
        assert_eq!(verses[0].key, "john.3.16");
        let mut keys: Vec<_> = verses.iter().map(|f| &f.key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), verses.len(), "each verse once");

        assert_eq!(search("john 3 16").len(), 3, "a reference and nothing else");
        search("the");
        search("lo");
        assert!(search("a").is_empty() && search("  ").is_empty() && search("\"*(").is_empty());
    }
}
