//! Search from the admin's phone: a typed reference, a title, or words from
//! a verse or song, all in one box.

use crate::content::lyrics::{CLOSE, SURE};
use crate::content::model::{plain_letters, ItemType, SearchHit};
use crate::content::seed::{bible_of, BIBLES};
use crate::content::{ContentError, ContentStore};
use crate::intelligence::{canonical_book_slug, parse_references, Reference};
use regex::Regex;
use serde::Serialize;
use std::sync::OnceLock;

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

/// Lower case, plain letters, single spaces: "1Yoh. 4:8" and "1 yoh 4:8" are
/// the same.
fn simple(text: &str) -> String {
    static GLUED: OnceLock<Regex> = OnceLock::new();
    let text: String = plain_letters(text)
        .to_lowercase()
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| if c == '.' { ' ' } else { c })
        .collect();
    let glued = GLUED.get_or_init(|| Regex::new(r"^\s*([1-3])([a-z])").unwrap());
    let text = glued.replace(&text, "$1 $2");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "Yohane 3:16" as "John 3:16", with the versions that call the book Yohane.
fn from_local_name(store: &ContentStore, query: &str) -> Result<Option<(String, Vec<String>)>, ContentError> {
    static P: OnceLock<(Regex, Regex)> = OnceLock::new();
    let (chapter, chapter_and_verse) =
        P.get_or_init(|| (Regex::new(r"^\s*\d").unwrap(), Regex::new(r"^\s+\d+[\s:,]+\d").unwrap()));
    let query = simple(query);
    let mut best: Option<(usize, String, Vec<String>)> = None;
    for (name, short, english, version) in store.local_book_names()? {
        for name in [simple(&name), simple(&short)] {
            // The number may come last, as Ewe has it: "Yohanes 1".
            let turned = name.split_once(' ').map(|(n, book)| format!("{book} {n}"));
            for (name, turned) in [(Some(name), false), (turned, true)] {
                let Some(name) = name.filter(|n| !n.is_empty()) else { continue };
                let Some(rest) = query.strip_prefix(&name) else { continue };
                // "yoh 3 16" is John 3:16. Only when a chapter and a verse
                // still follow is the first number part of the name.
                let place = if turned { chapter_and_verse } else { chapter };
                if !place.is_match(rest) {
                    continue;
                }
                // "Mose 1 3:16" is the first book, not a book called Mose.
                match &mut best {
                    Some((len, _, _)) if *len > name.len() => {}
                    Some((len, _, versions)) if *len == name.len() => versions.push(version.clone()),
                    _ => best = Some((name.len(), format!("{english} {}", rest.trim()), vec![version.clone()])),
                }
            }
        }
    }
    Ok(best.map(|(_, english, versions)| (english, versions)))
}

/// Bible references someone typed, in English, Twi or Ewe, and the versions
/// to look in: those of the language that was typed come first.
pub fn typed_references(store: &ContentStore, text: &str) -> Result<(Vec<Reference>, Vec<&'static str>), ContentError> {
    let mut versions: Vec<&'static str> = BIBLES.iter().map(|b| b.code).collect();
    let mut found = parse_references(&as_reference(text));
    // "1 Ti 2:3" is 1 Timothy, not Titus with something in front.
    let numbered = |s: &str| s.trim_start().starts_with(|c: char| c.is_ascii_digit());
    if found.first().is_none_or(|r| numbered(text) && !numbered(&r.book)) {
        if let Some((english, first)) = from_local_name(store, text)? {
            found = parse_references(&as_reference(&english));
            versions.sort_by_key(|v| !first.iter().any(|f| f == v));
        }
    }
    Ok((found, versions))
}

fn version_of(item_id: &str) -> String {
    bible_of(item_id).map(|b| b.name.to_string()).unwrap_or_default()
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
    let (references, versions) = typed_references(store, query)?;
    for r in references.into_iter().take(2) {
        let slug = canonical_book_slug(&r.book);
        let key = r.range_key().unwrap_or_else(|| format!("{slug}.{}.1", r.chapter));
        for version in &versions {
            let item_id = format!("bible-{version}-{slug}");
            let verses = store.get_sections_by_keys(&item_id, &[key.clone()])?;
            if let Some(s) = verses.first() {
                out.push(Found {
                    source: version_of(&item_id),
                    label: local_label(&item_id, &s.label, &r),
                    item_id,
                    key: key.clone(),
                    text: verses.iter().map(|s| s.lines.join(" ")).collect::<Vec<_>>().join(" "),
                });
            }
        }
    }

    // "John 3 16" was a reference and nothing else.
    if !out.is_empty() && query.ends_with(|c: char| c.is_ascii_digit()) {
        return Ok(out);
    }

    // A number in a hymn book.
    for h in store.find_hymn_number(query)?.into_iter().take(MAX_SONGS) {
        let label = format!("{}, {}", h.section_label, h.item_title);
        out.push(from_hit(h, label));
    }

    // 2. Titles, starting at the first part.
    let mut titles = 0;
    for kind in [ItemType::Hymn, ItemType::Song, ItemType::Slide] {
        for i in store.list_items(Some(&kind), Some(query), None, "title", MAX_TITLES as i64, 0)? {
            let Some(item) = store.get_item(&i.id)?.filter(|_| titles < MAX_TITLES) else { continue };
            let Some(first) = item.parts().into_iter().next() else { continue };
            titles += 1;
            out.push(Found {
                item_id: i.id,
                key: first.key,
                label: i.title,
                source: kind_name(kind),
                text: first.lines.join(" "),
            });
        }
    }

    // 3. Words: the exact phrase first, then the same words in any order,
    // then songs that only have nearly these words. Songs come before verses,
    // one result per song. The Bible versions often share the wording, so
    // each verse is listed once.
    let (mut songs, mut verses) = (0, 0);
    // For a single word the two are the same search.
    let phrase = query.contains(char::is_whitespace);
    let passes: &[bool] = if phrase { &[true, false] } else { &[false] };
    let mut like = if phrase { store.find_songs(query, MAX_SONGS)? } else { Vec::new() };
    let mut add_songs = |least: f32, out: &mut Vec<Found>, songs: &mut usize| {
        while like.first().is_some_and(|h| h.score >= Some(least)) {
            let h = like.remove(0);
            if *songs < MAX_SONGS && !out.iter().any(|f| f.item_id == h.item_id) {
                *songs += 1;
                let label = format!("{}, {}", h.item_title, h.section_label);
                out.push(from_hit(h, label));
            }
        }
    };
    for &exact in passes {
        add_songs(if exact { SURE } else { CLOSE }, &mut out, &mut songs);
        for h in store.search_kind(query, false, exact, 60)? {
            // Songs with these words somewhere, far apart, are no help.
            let wanted = if phrase { h.item_type == ItemType::Slide } else { is_song(h.item_type) };
            if songs < MAX_SONGS && wanted && !out.iter().any(|f| f.item_id == h.item_id) {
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
    add_songs(0.0, &mut out, &mut songs);
    if songs == 0 && !phrase {
        like = store.find_songs(query, MAX_SONGS)?; // one word, perhaps misspelt
        like.retain(|h| !out.iter().any(|f| f.item_id == h.item_id));
        out.extend(like.into_iter().map(|h| {
            let label = format!("{}, {}", h.item_title, h.section_label);
            from_hit(h, label)
        }));
    }
    Ok(out)
}

/// "Yohane 3:16-18" for a Twi verse and "John 3:16-18" for an English one.
pub fn local_label(item_id: &str, first_verse: &str, r: &Reference) -> String {
    if bible_of(item_id).is_none_or(|b| b.is_english()) {
        return r.label();
    }
    match (r.verse, r.verse_end) {
        (Some(from), Some(to)) if to > from => format!("{first_verse}-{to}"),
        (Some(_), _) => first_verse.to_string(),
        (None, _) => first_verse.trim_end_matches(":1").to_string(),
    }
}

fn from_hit(h: SearchHit, label: String) -> Found {
    let mut source = if h.item_type == ItemType::Bible { version_of(&h.item_id) } else { kind_name(h.item_type) };
    if let Some(score) = h.score.filter(|s| *s < SURE) {
        source = format!("{source}, {:.0}% match", score * 100.0);
    }
    Found {
        source,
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
            let ids: Vec<_> = found.iter().map(|f| f.item_id.as_str()).collect();
            assert_eq!(
                ids,
                ["bible-kjv-john", "bible-asv-john", "bible-web-john", "bible-asante-john", "bible-akuapem-john", "bible-ewe-john"],
                "{q}"
            );
            let key = if q.ends_with("-18") { "john.3.16-18" } else { "john.3.16" };
            assert!(found.iter().all(|f| f.key == key), "{q}");
        }
        assert_eq!(search("1 cor 13")[0].key, "1-corinthians.13.1", "a chapter starts at verse 1");
        assert_eq!(search("ps 23")[0].key, "psalms.23.1");
        assert!(search("john 3:99").is_empty(), "no such verse");

        let title = search("amazing grace");
        assert_eq!((title[0].label.as_str(), title[0].source.as_str()), ("Amazing Grace", "Hymn"));
        let words = search("saved a wretch");
        assert!(words[0].label.starts_with("Amazing Grace, "), "{}", words[0].label);

        let nearly = search("amazing grace so sweet a sound that save a wretch");
        assert!(nearly[0].label.starts_with("Amazing Grace, ") && nearly[0].source.ends_with("% match"));
        assert!(search("amzing").iter().any(|f| f.label.starts_with("Amazing Grace, ")));

        let verses = search("for god so loved the wor");
        assert_eq!(verses[0].key, "john.3.16");
        let verses: Vec<_> = verses.iter().filter(|f| f.item_id.starts_with("bible-")).collect();
        let mut keys: Vec<_> = verses.iter().map(|f| &f.key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), verses.len(), "each verse once");

        assert_eq!(search("john 3 16").len(), 6, "a reference and nothing else");
        search("the");
        search("lo");

        // Twi and Ewe, typed with or without their own letters.
        for (q, first, label) in [
            ("Yohane 3:16", "bible-asante-john", "Yohane 3:16"),
            ("yoh 3 16", "bible-asante-john", "Yohane 3:16"),
            ("yoh 3 16-18", "bible-asante-john", "Yohane 3:16-18"),
            ("Asomafoɔ 2:4", "bible-asante-acts", "Asomafoɔ 2:4"),
            ("asomafoo 2 4", "bible-asante-acts", "Asomafoɔ 2:4"),
            ("Asomafo 2:4", "bible-akuapem-acts", "Asomafo 2:4"),
            ("nnwom 23", "bible-asante-psalms", "Nnwom 23"),
            ("1Mose 1:1", "bible-asante-genesis", "1 Mose 1:1"),
            ("Mose 1 1:1", "bible-asante-genesis", "1 Mose 1:1"),
            ("1 Yohanes 4:8", "bible-ewe-1-john", "1 Yohanes 4:8"),
            ("Yohanes 1 4 8", "bible-ewe-1-john", "1 Yohanes 4:8"),
            ("nyadedefia 22 21", "bible-ewe-revelation", "Nyaɖeɖefia 22:21"),
        ] {
            let found = search(q);
            assert_eq!(found.len(), 6, "{q}");
            assert_eq!((found[0].item_id.as_str(), found[0].label.as_str()), (first, label), "{q}");
        }
        for q in ["onyankopon doo ewiase", "Onyankopɔn dɔɔ ewiase"] {
            let found = search(q);
            assert_eq!((found[0].key.as_str(), found[0].source.as_str()), ("john.3.16", "Asante Twi"), "{q}");
            assert!(found[0].text.contains("[Onyankopɔn dɔɔ ewiase]"), "{}", found[0].text);
            assert_eq!(found[0].label, "Yohane 3:16");
        }
        assert!(search("mawu lo xexea").iter().any(|f| f.key == "john.3.16"), "Ewe words");

        // Every book by each of its names.
        for (name, short, english, version) in s.local_book_names().unwrap() {
            for name in [name, short] {
                let (refs, _) = typed_references(&s, &format!("{name} 1:1")).unwrap();
                assert_eq!(refs.first().map(|r| r.book.as_str()), Some(english.as_str()), "{name} in {version}");
            }
        }

        assert!(search("a").is_empty() && search("  ").is_empty() && search("\"*(").is_empty());
    }
}
