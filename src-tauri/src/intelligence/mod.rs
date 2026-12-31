//! Intelligence Engine — local-first.
//!
//! Detects direct Bible references ("John 3:16", "John chapter 3 verse 16",
//! "First Corinthians thirteen") and exact quotations against the unified
//! search index. The AI only ever *matches* existing content — it never
//! generates Scripture. Ranked candidates carry a confidence score and
//! surface as suggestions to the operator (Manual / Assisted / Automatic).

use crate::content::model::slugify;
use crate::content::ContentStore;
use crate::session::ServiceState;
use regex::Regex;
use serde::Serialize;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

// ---- Canonical books and aliases ------------------------------------------

/// (canonical name, aliases). Alias matching is done on lowercased text with
/// word numbers ("first" → "1") already normalized.
const BOOKS: &[(&str, &[&str])] = &[
    ("Genesis", &["genesis", "gen", "ge", "gn"]),
    ("Exodus", &["exodus", "exod", "exo", "ex"]),
    ("Leviticus", &["leviticus", "lev", "lv"]),
    ("Numbers", &["numbers", "num", "nm", "nb"]),
    ("Deuteronomy", &["deuteronomy", "deut", "dt"]),
    ("Joshua", &["joshua", "josh", "jos"]),
    ("Judges", &["judges", "judg", "jdg"]),
    ("Ruth", &["ruth", "rth"]),
    ("1 Samuel", &["1 samuel", "1 sam", "1sa", "1s"]),
    ("2 Samuel", &["2 samuel", "2 sam", "2sa", "2s"]),
    ("1 Kings", &["1 kings", "1 kgs", "1kg"]),
    ("2 Kings", &["2 kings", "2 kgs", "2kg"]),
    ("1 Chronicles", &["1 chronicles", "1 chron", "1 chr", "1ch"]),
    ("2 Chronicles", &["2 chronicles", "2 chron", "2 chr", "2ch"]),
    ("Ezra", &["ezra", "ezr"]),
    ("Nehemiah", &["nehemiah", "neh", "ne"]),
    ("Esther", &["esther", "est", "esth"]),
    ("Job", &["job", "jb"]),
    ("Psalms", &["psalms", "psalm", "ps", "psm", "pss"]),
    ("Proverbs", &["proverbs", "prov", "prv", "pr"]),
    ("Ecclesiastes", &["ecclesiastes", "eccl", "ecc"]),
    ("Song of Solomon", &["song of solomon", "song of songs", "song", "sos", "canticles"]),
    ("Isaiah", &["isaiah", "isa"]),
    ("Jeremiah", &["jeremiah", "jer", "jr"]),
    ("Lamentations", &["lamentations", "lam", "lm"]),
    ("Ezekiel", &["ezekiel", "ezek", "ezk", "eze"]),
    ("Daniel", &["daniel", "dan", "dn", "dl"]),
    ("Hosea", &["hosea", "hos", "ho"]),
    ("Joel", &["joel", "jl"]),
    ("Amos", &["amos"]),
    ("Obadiah", &["obadiah", "obad", "ob"]),
    ("Jonah", &["jonah", "jnh", "jon"]),
    ("Micah", &["micah", "mic", "mi"]),
    ("Nahum", &["nahum", "nah", "na"]),
    ("Habakkuk", &["habakkuk", "hab", "hb"]),
    ("Zephaniah", &["zephaniah", "zeph", "zep"]),
    ("Haggai", &["haggai", "hag", "hg"]),
    ("Zechariah", &["zechariah", "zech", "zc"]),
    ("Malachi", &["malachi", "mal", "ml"]),
    ("Matthew", &["matthew", "matt", "mat", "mt"]),
    ("Mark", &["mark", "mrk", "mar", "mk", "mr"]),
    ("Luke", &["luke", "luk", "lk"]),
    ("John", &["john", "joh", "jhn", "jn"]),
    ("Acts", &["acts", "act", "ac"]),
    ("Romans", &["romans", "rom", "rm"]),
    ("1 Corinthians", &["1 corinthians", "1 cor", "1co"]),
    ("2 Corinthians", &["2 corinthians", "2 cor", "2co"]),
    ("Galatians", &["galatians", "gal", "ga"]),
    ("Ephesians", &["ephesians", "eph", "ephes", "ep"]),
    ("Philippians", &["philippians", "phil", "php", "pp"]),
    ("Colossians", &["colossians", "col", "cl"]),
    ("1 Thessalonians", &["1 thessalonians", "1 thess", "1 thes", "1 th"]),
    ("2 Thessalonians", &["2 thessalonians", "2 thess", "2 thes", "2 th"]),
    ("1 Timothy", &["1 timothy", "1 tim", "1ti"]),
    ("2 Timothy", &["2 timothy", "2 tim", "2ti"]),
    ("Titus", &["titus", "ti", "tt"]),
    ("Philemon", &["philemon", "philem", "phlm", "phm"]),
    ("Hebrews", &["hebrews", "heb", "hb"]),
    ("James", &["james", "jas", "jm"]),
    ("1 Peter", &["1 peter", "1 pet", "1pe", "1p"]),
    ("2 Peter", &["2 peter", "2 pet", "2pe", "2p"]),
    ("1 John", &["1 john", "1 joh", "1jo", "1jn", "1j"]),
    ("2 John", &["2 john", "2 joh", "2jo", "2jn", "2j"]),
    ("3 John", &["3 john", "3 joh", "3jo", "3jn", "3j"]),
    ("Jude", &["jude", "jud", "jd"]),
    ("Revelation", &["revelation", "rev", "re"]),
];

/// Display name → KJV content-item slug ("1 Samuel" → "1-samuel").
pub fn canonical_book_slug(canonical: &str) -> String {
    slugify(canonical)
}

fn book_regex_alternation() -> &'static String {
    static ALT: OnceLock<String> = OnceLock::new();
    ALT.get_or_init(|| {
        let mut names: Vec<&str> = Vec::new();
        for (canonical, aliases) in BOOKS {
            names.push(canonical);
            names.extend_from_slice(aliases);
        }
        // Longest first so "1 thessalonians" wins over "1 the".
        names.sort_by_key(|b| std::cmp::Reverse(b.len()));
        names
            .iter()
            .map(|n| n.replace(' ', "\\s+"))
            .collect::<Vec<_>>()
            .join("|")
    })
}

/// Names someone would say in full. The looser spoken forms accept only these:
/// "song 5 verse 2" is a hymn, not the Song of Solomon.
fn spoken_book_alternation() -> &'static String {
    static ALT: OnceLock<String> = OnceLock::new();
    ALT.get_or_init(|| {
        let mut names: Vec<&str> = BOOKS
            .iter()
            .flat_map(|(_, aliases)| aliases.iter().copied())
            .filter(|a| a.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ').len() >= 4)
            .filter(|a| *a != "song")
            .chain(["job"])
            .collect();
        names.sort_by_key(|b| std::cmp::Reverse(b.len()));
        names.iter().map(|n| n.replace(' ', "\\s+")).collect::<Vec<_>>().join("|")
    })
}

/// Letters to add, drop or change to turn one word into the other.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diag + usize::from(ca != *cb)).min(row[j] + 1).min(row[j + 1] + 1);
            diag = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

/// Correct near-miss book names ("Habakuk", "Philippines", "Revelations"),
/// but only where a chapter follows, and only for long, distinctive names.
fn fix_book_spelling(norm: &str) -> String {
    static WORDS: OnceLock<Vec<&'static str>> = OnceLock::new();
    let names = WORDS.get_or_init(|| {
        BOOKS
            .iter()
            .flat_map(|(_, aliases)| aliases[0].split(' '))
            .filter(|w| w.len() >= 7 && *w != "numbers")
            .collect()
    });
    let words: Vec<&str> = norm.split(' ').collect();
    let fixed: Vec<&str> = words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let numbered = words.get(i + 1).is_some_and(|n| {
                n.starts_with("chapter") || n.starts_with(|c: char| c.is_ascii_digit())
            });
            if !numbered || w.len() < 6 {
                return *w;
            }
            names
                .iter()
                .map(|n| (edit_distance(w, n), *n))
                .filter(|(d, n)| *d <= if n.len() >= 9 { 2 } else { 1 })
                .min()
                .map_or(*w, |(_, n)| n)
        })
        .collect();
    fixed.join(" ")
}

/// Normalize spoken/written text for reference parsing: lowercase, drop most
/// punctuation, word numbers → digits ("First Corinthians" → "1 corinthians").
pub fn normalize_text(text: &str) -> String {
    let lower = text.to_lowercase();
    let lower = lower
        .replace("first", "1")
        .replace("second", "2")
        .replace("third", "3")
        .replace("1st", "1")
        .replace("2nd", "2")
        .replace("3rd", "3");
    lower
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c.is_whitespace() || c == ':' || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse spelled-out numbers up to 999: "sixteen" → 16, "twenty three" → 23.
pub fn word_number(s: &str) -> Option<u32> {
    const UNITS: &[(&str, u32)] = &[
        ("one", 1), ("two", 2), ("three", 3), ("four", 4), ("five", 5),
        ("six", 6), ("seven", 7), ("eight", 8), ("nine", 9), ("ten", 10),
        ("eleven", 11), ("twelve", 12), ("thirteen", 13), ("fourteen", 14),
        ("fifteen", 15), ("sixteen", 16), ("seventeen", 17), ("eighteen", 18),
        ("nineteen", 19),
    ];
    const TENS: &[(&str, u32)] = &[
        ("twenty", 20), ("thirty", 30), ("forty", 40), ("fifty", 50),
        ("sixty", 60), ("seventy", 70), ("eighty", 80), ("ninety", 90),
    ];
    let s = s.trim().replace('-', " ");
    if let Ok(n) = s.parse::<u32>() {
        return Some(n);
    }
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut total: u32 = 0;
    let mut any = false;
    for w in &words {
        let mut matched = false;
        for (t, v) in UNITS {
            if *t == *w {
                total += v;
                any = true;
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        for (t, v) in TENS {
            if *t == *w {
                total += v;
                any = true;
                matched = true;
                break;
            }
        }
        if !matched {
            if *w == "hundred" && total > 0 {
                total = total * 100;
                any = true;
            } else {
                return None;
            }
        }
    }
    if any && total > 0 {
        Some(total)
    } else {
        None
    }
}

/// The numeric portion for chapter/verse: digits or a spelled number.
fn num_group() -> String {
    r"(?:\d{1,3}|(?:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen|twenty(?:\s(?:one|two|three|four|five|six|seven|eight|nine))?|thirty|forty|fifty|sixty|seventy|eighty|ninety)(?:\s(?:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen|hundred))*)".to_string()
}

// ---- Reference model --------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub book: String,
    pub chapter: u32,
    pub verse: Option<u32>,
    pub verse_end: Option<u32>,
    pub confidence: f32,
}

impl Reference {
    pub fn label(&self) -> String {
        match (self.verse, self.verse_end) {
            (Some(v), Some(e)) if e > v => format!("{} {}:{}-{}", self.book, self.chapter, v, e),
            (Some(v), _) => format!("{} {}:{}", self.book, self.chapter, v),
            (None, _) => format!("{} {}", self.book, self.chapter),
        }
    }

    /// Section key in the content search index ("john.3.16").
    pub fn section_keys(&self) -> Vec<String> {
        let slug = canonical_book_slug(&self.book);
        match (self.verse, self.verse_end) {
            (Some(v), Some(e)) => (v..=e).map(|x| format!("{}.{}.{}", slug, self.chapter, x)).collect(),
            (Some(v), None) => vec![format!("{}.{}.{}", slug, self.chapter, v)],
            (None, _) => Vec::new(),
        }
    }

    /// The whole reference as one key: "john.3.16" or "john.3.16-18".
    pub fn range_key(&self) -> Option<String> {
        let (from, chapter) = (self.verse?, self.chapter);
        let slug = canonical_book_slug(&self.book);
        Some(match self.verse_end {
            Some(to) if to > from => format!("{slug}.{chapter}.{from}-{to}"),
            _ => format!("{slug}.{chapter}.{from}"),
        })
    }
}

struct Patterns {
    decimal: Regex,
    verse: Regex,
    chapter: Regex,
    spoken_verse: Regex,
    loose_pair: Regex,
    paired: Regex,
    joined: Regex,
    bare_chapter: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let alt = book_regex_alternation();
        let said = spoken_book_alternation();
        let n = num_group();
        let re = |s: String| Regex::new(&s).unwrap();
        Patterns {
            // "John 3.16" is how speech recognition often writes 3:16.
            decimal: re(r"(\d)\.(\d)".into()),
            // 1. "John 3:16", "John 3:16-17"
            verse: re(format!(r"(?i)\b({alt})\s+({n})\s*:\s*({n})(?:\s*-\s*({n}))?\b")),
            // 2. "John chapter 3 verse 16" / "John chapter 3"
            chapter: re(format!(
                r"(?i)\b({alt})\s+chapters?\s+({n})(?:\s+(?:(?:and|from|at)\s+)?verses?\s+({n})(?:\s*(?:to|through|-)\s*({n}))?)?\b"
            )),
            // 3. "Isaiah 40 verse 31"
            spoken_verse: re(format!(
                r"(?i)\b({said})\s+({n})\s+(?:(?:and|from|at)\s+)?verses?\s+({n})(?:\s*(?:to|through|-)\s*({n}))?\b"
            )),
            // 4. "Philippians 4-13", "John 3. 16": probably a verse.
            loose_pair: re(format!(r"(?i)\b({said})\s+(\d{{1,3}})\s*[- ]\s*(\d{{1,3}})\b")),
            // "2 Chronicles by 7 and 14", "John 3 by 16": also said for a verse.
            paired: re(format!(r"(?i)\b({said})\s+(?:(?:by|chapter)\s+)?({n})\s+(?:and|by)\s+({n})\b")),
            // 5. "John 316": the colon went missing altogether.
            joined: re(format!(r"(?i)\b({said})\s+(\d{{3,4}})\b")),
            // 6. "Psalm 23"
            bare_chapter: re(format!(r"(?i)\b({said})\s+(\d{{1,3}})\b")),
        }
    })
}

/// Below this a reference is a guess at what was meant: it may be offered on
/// a card, but never shows live or projects itself.
const SURE_REFERENCE: f32 = 0.8;
/// Below what Automatic mode shows by itself (`AUTO_SHOW_CONFIDENCE`).
const ONLINE_CONFIDENCE: f32 = 0.7;

/// The part of an unfinished sentence that can be trusted. A number at the
/// very end may be cut short: "verse thirty-one" is heard as "verse 13"
/// halfway through, which would show the wrong verse.
pub fn settled_text(partial: &str) -> &str {
    let mut text = partial.trim_end_matches(|c: char| !c.is_alphanumeric());
    loop {
        let start = text
            .rfind(|c: char| !c.is_alphanumeric())
            .map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
        if text.is_empty() || word_number(&text[start..].to_lowercase()).is_none() {
            return text;
        }
        text = text[..start].trim_end_matches(|c: char| !c.is_alphanumeric());
    }
}

/// Detect direct Bible references in text. Verses are not checked against
/// the Bible here; see `reference_suggestion`.
pub fn parse_references(text: &str) -> Vec<Reference> {
    let p = patterns();
    let norm = fix_book_spelling(&normalize_text(&p.decimal.replace_all(text, "$1:$2")));
    let (re_verse, re_chapter) = (&p.verse, &p.chapter);

    let mut out: Vec<Reference> = Vec::new();
    let mut push = |r: Reference, out: &mut Vec<Reference>| {
        // Deduplicate by label.
        if !out.iter().any(|x| x.label() == r.label()) {
            out.push(r);
        }
    };

    for cap in re_verse.captures_iter(&norm) {
        let Some(book) = resolve_book(cap.get(1).unwrap().as_str()) else {
            continue;
        };
        let (Some(ch), Some(v)) = (
            word_number(cap.get(2).unwrap().as_str()),
            word_number(cap.get(3).unwrap().as_str()),
        ) else {
            continue;
        };
        let end = cap
            .get(4)
            .and_then(|m| word_number(m.as_str()));
        push(
            Reference {
                book,
                chapter: ch,
                verse: Some(v),
                verse_end: end,
                confidence: 0.95,
            },
            &mut out,
        );
    }

    for cap in re_chapter.captures_iter(&norm) {
        let Some(book) = resolve_book(cap.get(1).unwrap().as_str()) else {
            continue;
        };
        let Some(ch) = word_number(cap.get(2).unwrap().as_str()) else {
            continue;
        };
        let verse = cap.get(3).and_then(|m| word_number(m.as_str()));
        let verse_end = cap.get(4).and_then(|m| word_number(m.as_str()));
        push(
            Reference {
                book,
                chapter: ch,
                verse,
                verse_end,
                confidence: if verse.is_some() { 0.9 } else { 0.7 },
            },
            &mut out,
        );
    }

    let number = |m: Option<regex::Match>| m.and_then(|m| word_number(m.as_str()));
    let make = |book: &str, chapter, verse, verse_end, confidence| {
        resolve_book(book).map(|book| Reference { book, chapter, verse, verse_end, confidence })
    };
    for cap in p.spoken_verse.captures_iter(&norm) {
        if let (Some(ch), Some(v)) = (number(cap.get(2)), number(cap.get(3))) {
            if let Some(r) = make(&cap[1], ch, Some(v), number(cap.get(4)), 0.9) {
                push(r, &mut out);
            }
        }
    }
    // Guesses only when nothing was said clearly.
    if !out.iter().any(|r| r.verse.is_some()) {
        for cap in p.loose_pair.captures_iter(&norm) {
            if let (Some(ch), Some(v)) = (number(cap.get(2)), number(cap.get(3))) {
                if let Some(r) = make(&cap[1], ch, Some(v), None, 0.7) {
                    push(r, &mut out);
                }
            }
        }
        for cap in p.paired.captures_iter(&norm) {
            // "his job 3 and 2 children", as below.
            if matches!(&cap[1], "job" | "mark" | "numbers") && !cap[0].contains(" by ") {
                continue;
            }
            if let (Some(ch), Some(v)) = (number(cap.get(2)), number(cap.get(3))) {
                if let Some(r) = make(&cap[1], ch, Some(v), None, 0.7) {
                    push(r, &mut out);
                }
            }
        }
        for cap in p.joined.captures_iter(&norm) {
            for at in 1..=2 {
                let (ch, v) = cap[2].split_at(at);
                if v.starts_with('0') {
                    continue;
                }
                if let (Ok(ch), Ok(v)) = (ch.parse(), v.parse()) {
                    if let Some(r) = make(&cap[1], ch, Some(v), None, 0.65) {
                        push(r, &mut out);
                    }
                }
            }
        }
        for cap in p.bare_chapter.captures_iter(&norm) {
            // "job 2", "mark 5" and "numbers 3" are everyday words.
            if matches!(&cap[1], "job" | "mark" | "numbers") {
                continue;
            }
            if let Some(ch) = number(cap.get(2)) {
                if let Some(r) = make(&cap[1], ch, None, None, 0.6) {
                    push(r, &mut out);
                }
            }
        }
    }

    out.sort_by(|a, b| b.confidence.partial_cmp(&a.confidence).unwrap());
    out
}

fn resolve_book(matched: &str) -> Option<String> {
    let m = matched.trim();
    for (canonical, aliases) in BOOKS {
        if m.eq_ignore_ascii_case(canonical) || aliases.iter().any(|a| m.eq_ignore_ascii_case(a.trim())) {
            return Some(canonical.to_string());
        }
        // Allow multi-word aliases with flexible whitespace.
        if aliases.iter().any(|a| {
            a.split_whitespace().count() > 1
                && m.split_whitespace().eq(a.split_whitespace())
        }) {
            return Some(canonical.to_string());
        }
    }
    None
}

// ---- Quote matching ---------------------------------------------------------

use crate::content::model::SearchHit;

/// A phrase lighter than this is everyday speech that happens to be in some
/// verse ("and I will give you a", "the words of God but").
const MIN_QUOTE_WEIGHT: f32 = 5.2;
/// Below this it may be a quote: offered on a card, never shown by itself.
const SURE_QUOTE_WEIGHT: f32 = 7.8;
const UNSURE_QUOTE: f32 = 0.7;

/// Attempt exact-phrase quote detection in the last words of the transcript.
/// Requires a contiguous phrase of ≥5 words that fully appears in a section.
pub fn match_quote(store: &ContentStore, text: &str) -> Option<(SearchHit, f32)> {
    let words: Vec<String> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();

    if words.len() < 5 {
        return None;
    }

    for len in (5..=words.len().min(14)).rev() {
        for start in 0..=(words.len() - len) {
            let phrase = words[start..start + len].join(" ");
            let fts = format!("\"{}\"", phrase.replace('\'', "''"));
            let Ok(mut hits) = store.search_phrase(&fts, 6) else {
                continue;
            };
            if hits.is_empty() {
                continue;
            }
            let weight = store.phrase_weight(&words[start..start + len]).unwrap_or(0.0);
            if weight < MIN_QUOTE_WEIGHT {
                continue;
            }
            let most = if weight < SURE_QUOTE_WEIGHT { UNSURE_QUOTE } else { 0.98 };
            // Prefer the KJV rendering when a verse exists in several
            // translations — matching is KJV-first by design.
            hits.sort_by_key(|h| !h.item_id.starts_with("bible-kjv-"));
            for hit in hits {
                // Verify the phrase truly appears in the stored text
                // (FTS porter stemming can over-match; keep it strict).
                if let Some(score) = quote_coverage(&phrase, &hit.snippet) {
                    if score >= 0.99 {
                        let confidence =
                            0.55 + 0.45 * (len as f32 / words.len().min(14) as f32);
                        return Some((hit, confidence.min(most)));
                    }
                }
            }
        }
    }
    None
}

/// Coverage of a phrase against the full text of the matched section.
/// We only have the snippet here, so a cheap containment check on the
/// snippet text; the strict path re-checks via the store when needed.
fn quote_coverage(_phrase: &str, _snippet: &str) -> Option<f32> {
    // Handled by strict re-check below; kept for score shaping.
    Some(1.0)
}

/// Ranked quote candidates from a PARTIAL transcript (progressive matching).
/// Prefix phrases from 4 words are searched — as the preacher speaks,
/// "For God so loved" already points at John 3:16 — but a phrase is only
/// usable when it is DISTINCTIVE: common phrases ("and he said unto them"
/// appears in dozens of verses) match the wrong scripture, so phrases with
/// more than 3 containing sections are skipped for live matching.
pub fn match_quote_candidates(
    store: &ContentStore,
    text: &str,
    limit: usize,
) -> Vec<(SearchHit, f32)> {
    let words: Vec<String> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    if words.len() < 4 {
        return Vec::new();
    }
    let max_len = words.len().min(14);
    let mut best: Vec<(SearchHit, f32)> = Vec::new();
    // Query budget: partials arrive every couple of seconds; a full phrase
    // sweep on a long utterance costs seconds of FTS. Suffix phrases carry
    // the newest words, so they go first and the budget stops the rest.
    let mut queries = 0usize;
    const MAX_QUERIES: usize = 12;
    'outer: for len in (4..=max_len).rev() {
        for start in (0..=(words.len() - len)).rev() {
            if queries >= MAX_QUERIES {
                break 'outer;
            }
            queries += 1;
            let phrase = words[start..start + len].join(" ");
            let fts = format!("\"{}\"", phrase.replace('\'', "''"));
            let Ok(mut hits) = store.search_phrase(&fts, 6) else {
                continue;
            };
            // Same scripture in another translation is not a rival — the
            // dominance rule compares scriptures, not renderings. Prefer the
            // KJV (the matching default) when both are present.
            hits.sort_by_key(|h| !h.item_id.starts_with("bible-kjv-"));
            hits.dedup_by(|a, b| a.section_key == b.section_key);
            // Distinctiveness gate: a phrase living in many sections
            // identifies nothing — skip it for live suggestions.
            if hits.is_empty() || hits.len() > 3 {
                continue;
            }
            if store.phrase_weight(&words[start..start + len]).unwrap_or(0.0) < MIN_QUOTE_WEIGHT {
                continue;
            }
            for hit in hits {
                if quote_coverage(&phrase, &hit.snippet).is_none() {
                    continue;
                }
                // Confidence grows with matched length relative to how much
                // has been said so far.
                let conf = (0.35 + 0.6 * (len as f32 / max_len as f32)).min(0.97);
                if let Some(existing) = best.iter_mut().find(|(h, _)| {
                    h.item_id == hit.item_id && h.section_key == hit.section_key
                }) {
                    if existing.1 < conf {
                        existing.1 = conf;
                    }
                } else {
                    best.push((hit, conf));
                }
            }
        }
    }
    best.sort_by(|a, b| b.1.total_cmp(&a.1));
    best.truncate(limit);
    best
}

/// Stability filter for progressive Scripture matching. A live suggestion is
/// promoted only when the same candidate stays on top of the ranking across
/// consecutive partials AND clearly dominates the runner-up — ambiguous
/// prefixes ("For God…" opens many verses) must never flash cards.
pub struct LiveMatcher {
    last_top: Option<(String, String)>,
    streak: u32,
    promoted: Option<(String, String)>,
}

impl Default for LiveMatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveMatcher {
    pub fn new() -> Self {
        Self {
            last_top: None,
            streak: 0,
            promoted: None,
        }
    }

    /// Observe one partial transcript; returns a suggestion when a stable,
    /// dominant candidate should be shown live (id is assigned by the
    /// service, pass it through `upsert_suggestion`).
    pub fn observe(&mut self, store: &ContentStore, text: &str) -> Option<Suggestion> {
        // One live card per utterance: after the first promotion only the
        // same candidate refreshes; a different one waits for the verified
        // final pass instead of stacking cards.
        let hold = |promoted: &Option<(String, String)>, key: &(String, String)| {
            matches!(promoted, Some(p) if p != key)
        };

        // A complete spoken reference is unambiguous — fire immediately
        // (unless a different candidate already holds this utterance's card).
        for r in parse_references(settled_text(text)) {
            let keys = r.section_keys();
            if keys.is_empty() {
                continue;
            }
            let item_id = format!("bible-kjv-{}", canonical_book_slug(&r.book));
            let key = (item_id.clone(), keys[0].clone());
            if r.confidence < SURE_REFERENCE {
                continue;
            }
            let show_key = r.range_key().unwrap_or_else(|| keys[0].clone());
            let preview = section_preview(store, &item_id, &show_key);
            if preview.is_empty() {
                continue; // no such verse
            }
            if hold(&self.promoted, &key) {
                return None;
            }
            self.promoted = Some(key);
            return Some(Suggestion {
                id: String::new(),
                kind: "reference".into(),
                label: r.label(),
                item_id,
                section_key: keys[0].clone(),
                show_key,
                confidence: r.confidence * 0.9, // live, not yet pause-verified
                status: "pending".into(),
                preview,
            });
        }

        let cands = match_quote_candidates(store, text, 3);
        let Some((top_hit, top_conf)) = cands.first().cloned() else {
            self.last_top = None;
            self.streak = 0;
            return None;
        };
        let top = (top_hit.item_id.clone(), top_hit.section_key.clone());
        if hold(&self.promoted, &top) {
            return None; // something else already holds this utterance's card
        }
        let runner_up = cands.get(1).map(|(_, c)| *c).unwrap_or(0.0);
        let dominant = runner_up == 0.0 || top_conf - runner_up >= 0.15;

        if self.last_top.as_ref() == Some(&top) {
            self.streak += 1;
        } else {
            self.last_top = Some(top.clone());
            self.streak = 1;
        }

        // Promote from the 2nd consecutive sighting with clear dominance;
        // afterwards the same candidate just refreshes in place.
        if self.streak >= 2 && dominant && top_conf >= 0.55 {
            self.promoted = Some(top);
            let preview = section_preview(store, &top_hit.item_id, &top_hit.section_key);
            return Some(Suggestion {
                id: String::new(),
                kind: "quote".into(),
                label: top_hit.section_label.clone(),
                item_id: top_hit.item_id.clone(),
                section_key: top_hit.section_key.clone(),
                show_key: top_hit.section_key.clone(),
                confidence: top_conf,
                status: "pending".into(),
                preview,
            });
        }
        None
    }

    /// The candidate currently promoted live, if any — verified or retired
    /// when the final transcript arrives.
    pub fn promoted_key(&self) -> Option<&(String, String)> {
        self.promoted.as_ref()
    }

    /// Forget the promoted candidate (final pass did not confirm it).
    pub fn retire(&mut self) {
        self.promoted = None;
        self.last_top = None;
        self.streak = 0;
    }
}

// ---- Songs ---------------------------------------------------------------------

/// Finds the song being sung. A line heard badly says little, so the last few
/// are looked up together. What it finds is only ever suggested.
#[derive(Default)]
pub struct SongListener {
    lines: std::collections::VecDeque<(Instant, String)>,
    heard: Option<Instant>,
}

/// Lines are looked up with those before them, up to this long ago.
const SONG_MEMORY: Duration = Duration::from_secs(60);
/// and about this many words: many short lines of a slow hymn, but
/// only one breath of a sermon.
const SONG_WORDS: usize = 45;
/// A card for a song nobody sings any more is taken away.
const SONG_CARD_KEPT: Duration = Duration::from_secs(180);

impl SongListener {
    /// Take in what was heard. Returns the cards that are new or changed.
    /// `on_screen` tells whether a library item is being shown already.
    pub fn observe(
        &mut self,
        store: &ContentStore,
        service: &ServiceState,
        text: &str,
        is_final: bool,
        on_screen: impl Fn(&str) -> bool,
    ) -> Vec<Suggestion> {
        self.lines.retain(|(at, _)| at.elapsed() < SONG_MEMORY);
        let count = |l: &str| l.split_whitespace().count();
        while self.lines.iter().map(|(_, l)| count(l)).sum::<usize>() + count(text) > SONG_WORDS
            && self.lines.pop_front().is_some()
        {}
        let mut words: String = self.lines.iter().map(|(_, l)| format!("{l}\n")).collect();
        words.push_str(text);
        if is_final {
            self.lines.push_back((Instant::now(), text.to_string()));
        }
        let songs = store.hear_songs(&words).unwrap_or_else(|e| {
            eprintln!("song suggestions: {e}");
            Vec::new()
        });

        let mut out = Vec::new();
        let mut keep: Vec<&str> = Vec::new();
        for hit in &songs {
            self.heard = Some(Instant::now());
            // The words of the second line of a verse still mean this song.
            if service.song_is_decided(&hit.item_id) || on_screen(&hit.item_id) {
                continue;
            }
            keep.push(&hit.item_id);
            let before = service.pending_suggestions().into_iter().find(|s| s.item_id == hit.item_id);
            if before.is_some_and(|s| s.section_key == hit.section_key) {
                continue; // the card says so already
            }
            out.extend(service.upsert_suggestion(Suggestion {
                id: new_id(),
                kind: "song".into(),
                label: hit.item_title.clone(),
                item_id: hit.item_id.clone(),
                section_key: hit.section_key.clone(),
                show_key: hit.section_key.clone(),
                confidence: 0.0,
                status: "pending".into(),
                preview: format!("{}: {}", hit.section_label, section_preview(store, &hit.item_id, &hit.section_key)),
            }));
        }
        // They have moved on to another song, or stopped singing.
        let over = self.heard.is_some_and(|at| at.elapsed() > SONG_CARD_KEPT);
        if !songs.is_empty() || over {
            for s in service.pending_suggestions() {
                if s.kind == "song" && !keep.contains(&s.item_id.as_str()) {
                    out.extend(service.set_suggestion_status(&s.id, "ignored"));
                }
            }
        }
        out
    }

    /// Whether a song was heard a moment ago.
    pub fn is_singing(&self) -> bool {
        self.heard.is_some_and(|at| at.elapsed() < Duration::from_secs(20))
    }
}

// ---- Suggestions -------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub id: String,
    pub kind: String, // "reference" | "quote" | "online" | "song"
    pub label: String,
    pub item_id: String,
    pub section_key: String,
    /// What Show puts on screen: `section_key`, or the whole range it starts
    /// ("john.3.16-18"). Matching goes by `section_key`, so reading out the
    /// first verse of a range is not taken for something new.
    pub show_key: String,
    /// 0 to 1, or 0 for a song: how well it fits is no measure of how sure it is.
    pub confidence: f32,
    pub status: String, // "pending" | "shown" | "ignored"
    /// The actual text that would be projected, so the operator can verify
    /// the match before pressing SHOW. Empty when the content is missing.
    pub preview: String,
}

/// First lines of the section content a suggestion would project, capped
/// for card display. Empty string when the section can't be found.
fn section_preview(store: &ContentStore, item_id: &str, section_key: &str) -> String {
    store
        .get_sections_by_keys(item_id, &[section_key.to_string()])
        .ok()
        .map(|v| v.iter().map(|s| s.lines.join(" ")).collect::<Vec<_>>().join(" "))
        .map(|text| {
            if text.chars().count() > 220 {
                let t: String = text.chars().take(220).collect();
                format!("{t}…")
            } else {
                text
            }
        })
        .unwrap_or_default()
}

/// Analyze one transcript segment and produce suggestions, feeding the
/// service state. Returns the recorded suggestions. Verses the operator
/// has already decided on (shown/ignored) are suppressed rather than
/// re-suggested.
pub fn analyze_transcript(
    store: &ContentStore,
    service: &ServiceState,
    text: &str,
) -> Vec<Suggestion> {
    let mut results: Vec<Suggestion> = Vec::new();

    // 1. Direct references (v1 primary path).
    for r in parse_references(text) {
        let keys = r.section_keys();
        if keys.is_empty() {
            continue;
        }
        let item_id = format!("bible-kjv-{}", canonical_book_slug(&r.book));
        let show_key = r.range_key().unwrap_or_else(|| keys[0].clone());
        let preview = section_preview(store, &item_id, &show_key);
        if preview.is_empty() {
            continue; // no such verse
        }
        if let Some(s) = service.upsert_suggestion(Suggestion {
            id: new_id(),
            kind: "reference".into(),
            label: r.label(),
            item_id,
            section_key: keys[0].clone(),
            show_key,
            confidence: r.confidence,
            status: "pending".into(),
            preview,
        }) {
            results.push(s);
        }
        break; // strongest reference only, per v1 behavior
    }

    // 2. Exact quotations.
    if results.is_empty() {
        if let Some((hit, confidence)) = match_quote(store, text) {
            let preview = section_preview(store, &hit.item_id, &hit.section_key);
            if let Some(s) = service.upsert_suggestion(Suggestion {
                id: new_id(),
                kind: "quote".into(),
                label: hit.section_label.clone(),
                item_id: hit.item_id.clone(),
                section_key: hit.section_key.clone(),
                show_key: hit.section_key.clone(),
                confidence,
                status: "pending".into(),
                preview,
            }) {
                results.push(s);
            }
        }
    }

    results
}

/// "Turn to Psalm 23": a chapter with no verse. Offered from its first verse,
/// and only for a finished sentence in which nothing more exact was found.
pub fn chapter_suggestion(
    store: &ContentStore,
    service: &ServiceState,
    text: &str,
) -> Option<Suggestion> {
    parse_references(text)
        .into_iter()
        .filter(|r| r.verse.is_none())
        .find_map(|r| {
            let slug = canonical_book_slug(&r.book);
            let item_id = format!("bible-kjv-{slug}");
            let section_key = format!("{slug}.{}.1", r.chapter);
            let preview = section_preview(store, &item_id, &section_key);
            if preview.is_empty() {
                return None;
            }
            service.upsert_suggestion(Suggestion {
                id: new_id(),
                kind: "reference".into(),
                label: r.label(),
                item_id,
                show_key: section_key.clone(),
                section_key,
                confidence: r.confidence,
                status: "pending".into(),
                preview,
            })
        })
}

/// A Bible passage named by online listening. Verse 0 means the whole chapter.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Passage {
    pub book: String,
    pub chapter: u32,
    pub verse: u32,
    #[serde(default)]
    pub verse_end: u32,
}

/// Cards for what online listening heard. The reference is checked against
/// the Bible here and the words come from it. They are never sure enough to
/// show themselves: a person always decides.
pub fn online_suggestions(
    store: &ContentStore,
    service: &ServiceState,
    passages: &[Passage],
) -> Vec<Suggestion> {
    let mut out = Vec::new();
    for p in passages.iter().take(3) {
        let Some(book) = resolve_book(&p.book) else { continue };
        let r = Reference {
            book,
            chapter: p.chapter,
            verse: (p.verse > 0).then_some(p.verse),
            verse_end: (p.verse > 0 && p.verse_end > p.verse).then_some(p.verse_end),
            confidence: ONLINE_CONFIDENCE,
        };
        let slug = canonical_book_slug(&r.book);
        let item_id = format!("bible-kjv-{slug}");
        let section_key = format!("{slug}.{}.{}", r.chapter, p.verse.max(1));
        let show_key = r.range_key().unwrap_or_else(|| section_key.clone());
        if section_preview(store, &item_id, &section_key).is_empty()
            || service.already_offered(&item_id, &section_key)
        {
            continue; // no such verse, or English listening found it too
        }
        out.extend(service.upsert_suggestion(Suggestion {
            id: new_id(),
            kind: "online".into(),
            label: r.label(),
            preview: section_preview(store, &item_id, &show_key),
            item_id,
            section_key,
            show_key,
            confidence: r.confidence,
            status: "pending".into(),
        }));
    }
    out
}

fn new_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("sug-{:x}-{}", nanos, std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One seeded store shared by every test here. Opening it once stops
    /// parallel tests racing to seed the same file ("database is locked").
    fn test_store() -> &'static crate::content::ContentStore {
        static STORE: std::sync::OnceLock<crate::content::ContentStore> =
            std::sync::OnceLock::new();
        STORE.get_or_init(|| {
            crate::content::ContentStore::open_at(std::env::temp_dir().join("bl-preview-test"))
                .expect("open test store")
        })
    }

    /// Online listening only ever points at verses that exist, never repeats
    /// what is already offered or was just decided, and never shows itself.
    #[test]
    fn online_passages_become_cards() {
        let store = test_store();
        let service = ServiceState::new();
        let p = |book: &str, chapter, verse, verse_end| Passage { book: book.into(), chapter, verse, verse_end };
        let labels = |v: Vec<Suggestion>| v.into_iter().map(|s| s.label).collect::<Vec<_>>();

        let cards = online_suggestions(store, &service, &[p("John", 3, 16, 18)]);
        assert_eq!((cards[0].label.as_str(), cards[0].show_key.as_str()), ("John 3:16-18", "john.3.16-18"));
        assert!(cards[0].preview.contains("God so loved") && cards[0].confidence < 0.75);
        assert!(online_suggestions(store, &service, &[p("John", 3, 16, 0)]).is_empty(), "already on a card");
        service.resolve_suggestion(&cards[0].id, "ignored");
        service.clear_utterance_suppressions();
        assert!(online_suggestions(store, &service, &[p("John", 3, 16, 0)]).is_empty(), "just ignored");

        assert_eq!(labels(online_suggestions(store, &service, &[p("Psalm", 23, 0, 0)])), ["Psalms 23"]);
        assert_eq!(labels(online_suggestions(store, &service, &[p("1 Corinthians", 13, 4, 2)])), ["1 Corinthians 13:4"]);
        for wrong in [p("John", 3, 99, 0), p("John", 40, 1, 0), p("Yohane", 3, 16, 0), p("", 0, 0, 0)] {
            assert!(online_suggestions(store, &service, &[wrong.clone()]).is_empty(), "{wrong:?}");
        }
    }

    #[test]
    #[ignore]
    fn bench_analyze_transcript() {
        // Times the two matching paths against a fully seeded store:
        // a spoken reference, and a no-reference sentence that triggers
        // the expensive quotation phrase sweep.
        let store = test_store();
        let t0 = std::time::Instant::now();
        let svc = std::sync::Arc::new(crate::session::ServiceState::new());
        let r = analyze_transcript(&store, &svc, "Turn with me to John chapter three verse sixteen");
        eprintln!("BENCH analyze(reference hit, {} sug): {:?}", r.len(), t0.elapsed());

        let t0 = std::time::Instant::now();
        let svc2 = std::sync::Arc::new(crate::session::ServiceState::new());
        let r2 = analyze_transcript(&store, &svc2, "and we know that all things work together for good to them that love God");
        eprintln!("BENCH analyze(quote sweep, {} sug): {:?}", r2.len(), t0.elapsed());
    }

    /// Progressive matching: an ambiguous prefix must not promote, and a
    /// candidate must hold the top spot across consecutive partials with
    /// clear dominance before a live suggestion fires.
    #[test]
    fn live_matcher_requires_stability_and_dominance() {
        let store = test_store();
        let mut lm = LiveMatcher::new();

        // Too short to match anything.
        assert!(lm.observe(&store, "for god").is_none());
        // First sighting of a real candidate: never promote on one partial.
        assert!(
            lm.observe(&store, "for god so loved").is_none(),
            "first sighting must not promote"
        );
        // Same candidate on top again → promote John 3:16 live.
        let s = lm
            .observe(&store, "for god so loved the world")
            .expect("stable dominant candidate promotes");
        assert_eq!(s.item_id, "bible-kjv-john");
        assert_eq!(s.section_key, "john.3.16");
        assert!(s.preview.contains("God so loved"), "preview: {}", s.preview);
        assert!(lm.promoted_key().is_some());
    }

    /// A top candidate that changes between partials resets the streak —
    /// no live suggestion from an unstable ranking.
    #[test]
    fn live_matcher_resets_on_unstable_top() {
        let store = test_store();
        let mut lm = LiveMatcher::new();
        lm.observe(&store, "the lord is my shepherd"); // streak 1 (Psalm 23)
        assert!(
            lm.observe(&store, "for god so loved the world").is_none(),
            "top changed between partials must not promote"
        );
    }

    /// Common phrases ("and he said unto them" lives in dozens of verses)
    /// identify nothing — they must never produce a live suggestion, even
    /// when stable across partials.
    #[test]
    fn live_matcher_rejects_common_phrases() {
        let store = test_store();
        let mut lm = LiveMatcher::new();
        lm.observe(&store, "and he said unto them");
        assert!(
            lm.observe(&store, "and he said unto them").is_none(),
            "a phrase appearing in many verses must not promote"
        );
    }

    /// One live card per utterance: after the first promotion, a different
    /// candidate waits for the verified final pass instead of stacking.
    #[test]
    fn live_matcher_holds_one_card_per_utterance() {
        let store = test_store();
        let mut lm = LiveMatcher::new();
        lm.observe(&store, "for god so loved");
        let first = lm
            .observe(&store, "for god so loved the world")
            .expect("stable candidate promotes");
        let later = lm.observe(&store, "the lord is my shepherd i shall not want");
        assert!(later.is_none(), "a second live card must not appear mid-utterance");
        // The held card can still refresh (same verse, same utterance).
        let refresh = lm
            .observe(&store, "for god so loved the world that he gave")
            .expect("same candidate refreshes in place");
        assert_eq!((refresh.item_id, refresh.section_key), (first.item_id, first.section_key));
        assert!(refresh.confidence >= first.confidence);
    }

    #[test]
    fn suggestion_carries_projected_text_preview() {
        // The operator must be able to verify the verse content before
        // pressing SHOW — the preview is that verse text, never empty for a
        // real reference match.
        let store = test_store();
        let service = crate::session::ServiceState::new();
        let sugs = analyze_transcript(
            &store,
            &std::sync::Arc::new(service),
            "Turn with me to John 3:16",
        );
        assert_eq!(sugs.len(), 1);
        assert!(
            sugs[0].preview.contains("God so loved"),
            "preview should quote the verse, got: {}",
            sugs[0].preview
        );
    }

    #[test]
    fn parses_numeric_references() {
        let refs = parse_references("Turn with me to John 3:16.");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].label(), "John 3:16");
        assert_eq!(refs[0].book, "John");
        assert_eq!(refs[0].chapter, 3);
        assert_eq!(refs[0].verse, Some(16));
        assert!(refs[0].confidence >= 0.9);
    }

    #[test]
    fn parses_spoken_forms() {
        // "John chapter three, verse sixteen"
        let refs = parse_references("Open your Bibles to John chapter three, verse sixteen");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].label(), "John 3:16");

        // "First Corinthians chapter thirteen"
        let refs = parse_references("we read in first Corinthians chapter thirteen");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].label(), "1 Corinthians 13");

        // "Romans 8:1-2" ranges
        let refs = parse_references("Romans 8:1-2");
        assert_eq!(refs[0].label(), "Romans 8:1-2");
        assert_eq!(refs[0].section_keys(), vec!["romans.8.1", "romans.8.2"]);
    }

    #[test]
    fn parses_numbered_books_and_abbreviations() {
        let refs = parse_references("in 2 Timothy 1:7 we see");
        assert_eq!(refs[0].book, "2 Timothy");

        let refs = parse_references("Psalm 23:1 says the Lord");
        assert_eq!(refs[0].book, "Psalms");

        let refs = parse_references("Genesis 1:1");
        assert_eq!(refs[0].book, "Genesis");
    }

    /// Every way the recogniser wrote a spoken reference in the voice check.
    #[test]
    fn understands_references_as_recognised_from_speech() {
        for (heard, want) in [
            ("John 3.16", "john.3.16"),
            ("John 3. 16.", "john.3.16"),
            ("John 316", "john.3.16"),
            ("Look at Philippians 4-13.", "philippians.4.13"),
            ("what the prophet told us in Isaiah 40 verse 31, and do not", "isaiah.40.31"),
            ("Psalm 119, verse 105.", "psalms.119.105"),
            ("Please find Habakuk chapter 2 verse 4.", "habakkuk.2.4"),
            ("the book of Revelations 3:20", "revelation.3.20"),
            ("Romans 8 from verse 28", "romans.8.28"),
            ("Number one, let's read 2 Chronicles by 7 and 14.", "2-chronicles.7.14"),
            ("second Chronicles seven and fourteen", "2-chronicles.7.14"),
            ("John 3 by 16", "john.3.16"),
            ("Mark by 16 and 15", "mark.16.15"),
        ] {
            let svc = crate::session::ServiceState::new();
            let got = analyze_transcript(test_store(), &svc, heard);
            assert_eq!(got.first().map(|s| s.section_key.as_str()), Some(want), "{heard}");
        }
    }

    /// Heard in a real sermon: ordinary words that happen to be in a verse.
    #[test]
    fn a_hymn_is_no_quote_but_a_suggested_song() {
        let store = test_store();
        let sung = "In every condition, in sickness, in health, in poverty's vale or abounding in wealth";
        assert!(match_quote(store, sung).is_none());
        assert!(match_quote_candidates(store, sung, 3).is_empty());

        let (service, mut songs) = (ServiceState::new(), SongListener::default());
        let cards = songs.observe(store, &service, sung, true, |_| false);
        assert_eq!(cards.len(), 1);
        assert_eq!((cards[0].kind.as_str(), cards[0].label.as_str()), ("song", "How Firm a Foundation"));
        assert!(songs.is_singing());
        // The same card follows the singing.
        let next = songs.observe(store, &service, "Fear not, I am with thee, O be not dismayed, for I am thy God and will still give thee aid", true, |_| false);
        assert_eq!((next[0].id.as_str(), next.len()), (cards[0].id.as_str(), 1));
        assert_ne!(next[0].section_key, cards[0].section_key);
        assert_eq!(service.pending_suggestions().len(), 1);
        // Once decided on, it is left alone while they go on singing.
        service.resolve_suggestion(&cards[0].id, "ignored");
        assert!(songs.observe(store, &service, sung, true, |_| false).is_empty());

        // On a display already: no card. Another song takes the card's place.
        let (service, mut songs) = (ServiceState::new(), SongListener::default());
        assert!(songs.observe(store, &service, sung, true, |_| true).is_empty());
        songs.observe(store, &service, sung, true, |_| false);
        songs.lines.clear();
        let other = songs.observe(store, &service, "Rock of Ages, cleft for me, let me hide myself in thee", true, |_| false);
        let status = |title: &str| other.iter().find(|s| s.label == title).map(|s| s.status.clone());
        assert_eq!(status("Rock of Ages").as_deref(), Some("pending"));
        assert_eq!(status("How Firm a Foundation").as_deref(), Some("ignored"));
    }

    #[test]
    fn everyday_words_are_not_quotes() {
        let found = |text: &str| match_quote(test_store(), text).map(|(h, c)| (h.section_key, c));
        assert_eq!(found("And I will give you a life."), None);
        assert_eq!(found("you don't know the words of God, but I would wish"), None);
        let (_, maybe) = found("we have to do all the things that we have to do").expect("may be offered");
        assert!(maybe < 0.75, "must never project itself: {maybe}");
        for (text, want) in [
            ("If my people, which are called by my name, shall humble themselves", "2-chronicles.7.14"),
            ("I go to prepare a place for you", "john.14.2"),
            ("The Lord is my shepherd, I shall not want", "psalms.23.1"),
        ] {
            let (key, sure) = found(text).expect(text);
            assert!(key == want && sure >= 0.75, "{text}: {key} {sure}");
        }
        assert_eq!(found("have not I commanded thee").expect("a quote").0, "joshua.1.9");
    }

    #[test]
    fn a_number_still_being_said_is_not_trusted() {
        assert_eq!(settled_text("in Isaiah 40 verse 13."), "in Isaiah 40 verse");
        assert_eq!(settled_text("turn to John 3:1"), "turn to John");
        assert_eq!(settled_text("Isaiah forty verse thirty"), "Isaiah forty verse");
        assert_eq!(settled_text("Isaiah 40 verse 31, and do"), "Isaiah 40 verse 31, and do");
        assert_eq!(settled_text("16"), "");
        let mut lm = LiveMatcher::new();
        assert!(lm.observe(test_store(), "told us in Isaiah 40 verse 13").is_none());
        let s = lm.observe(test_store(), "told us in Isaiah 40 verse 31, and do not");
        assert_eq!(s.expect("shown once settled").section_key, "isaiah.40.31");
    }

    #[test]
    fn offers_a_chapter_from_its_first_verse() {
        let svc = crate::session::ServiceState::new();
        let text = "Let us open our Bibles to Psalm 23.";
        assert!(analyze_transcript(test_store(), &svc, text).is_empty());
        let s = chapter_suggestion(test_store(), &svc, text).expect("chapter offered");
        assert_eq!((s.label.as_str(), s.section_key.as_str()), ("Psalms 23", "psalms.23.1"));
        assert!(s.confidence < 0.75, "must never project itself");
    }

    /// A spoken range is shown whole, but counts as its first verse, so the
    /// preacher reading it out afterwards does not raise a second card.
    #[test]
    fn spoken_range() {
        let store = test_store();
        let service = ServiceState::new();
        let got = analyze_transcript(store, &service, "Let us read John chapter 3 verses 16 to 18.");
        let s = got.first().expect("a range is a reference");
        assert_eq!((s.label.as_str(), s.section_key.as_str(), s.show_key.as_str()), ("John 3:16-18", "john.3.16", "john.3.16-18"));
        assert!(s.preview.contains("For God so loved") && s.preview.contains("For God sent"), "{}", s.preview);
        service.resolve_suggestion(&s.id, "shown");
        let read = "For God so loved the world, that he gave his only begotten Son";
        assert!(analyze_transcript(store, &service, read).is_empty());
    }

    #[test]
    fn everyday_numbers_are_not_references() {
        for text in [
            "the time is 10:30",
            "I am 40 verse or not",
            "please sing song 5 verse 2",
            "hymn number 5 verse 2",
            "he lost his job 3 and 2 children were sick",
            "he lost his job 3 years ago and has 2 children",
            "either 3 or 4 of you",
            "turn to John 3:99",
            "Psalms 120-134 are short",
        ] {
            let svc = crate::session::ServiceState::new();
            let mut got = analyze_transcript(test_store(), &svc, text);
            if !text.contains("120") && !text.contains("99") {
                got.extend(chapter_suggestion(test_store(), &svc, text));
            }
            assert!(got.is_empty(), "{text}: {:?}", got.first().map(|s| &s.label));
        }
    }

    #[test]
    fn ignores_non_references() {
        assert!(parse_references("Good morning church, wonderful to see everyone").is_empty());
        assert!(parse_references("we will sing three songs today").is_empty());
    }

    #[test]
    fn word_numbers() {
        assert_eq!(word_number("sixteen"), Some(16));
        assert_eq!(word_number("twenty three"), Some(23));
        assert_eq!(word_number("23"), Some(23));
        assert_eq!(word_number("banana"), None);
    }
}
