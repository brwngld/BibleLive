//! Finding a song by its words when they are not quite right: remembered
//! badly, misspelt, heard wrongly or pasted from somewhere else.
//!
//! The words are compared with every song in the library, in order. The score
//! is the share of the typed words that a song has in the same order, where
//! rare words count for more than "the" and "and".

use super::model::{plain_letters, ItemType, SearchHit};
use super::{ContentError, ContentStore};
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Songs with a lower score are not worth showing.
const LEAST: f32 = 0.5;
/// Only the songs that share the most words are compared in order.
const COMPARED: usize = 60;
const MAX_WORDS: usize = 400;

/// A word of a song: which one, in which part, and where in its text.
struct Word {
    id: usize,
    part: usize,
    at: Range<usize>,
}

struct Part {
    key: String,
    label: String,
    text: String,
}

struct Song {
    id: String,
    kind: ItemType,
    title: String,
    parts: Vec<Part>,
    /// The title first, as part `TITLE`, then the words of every part.
    words: Vec<Word>,
}

const TITLE: usize = usize::MAX;

/// Every song of the library, divided into words.
pub(super) struct Index {
    songs: Vec<Song>,
    /// Each different word, and the songs that have it.
    vocabulary: Vec<(String, Vec<usize>)>,
    by_word: HashMap<String, usize>,
    by_stem: HashMap<String, Vec<usize>>,
}

/// "Blessèd" is typed as "blessed", and Ewe "xexẽame" as "xexeame".
fn without_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' => 'a',
        'è' | 'é' | 'ê' | 'ẽ' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ĩ' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ũ' | 'ü' => 'u',
        _ => c,
    }
}

/// Lower case, plain letters, no apostrophes, with their places in `text`.
fn words_of(text: &str) -> Vec<(String, Range<usize>)> {
    let is_mark = |c: char| matches!(c, '\'' | '’' | '‘' | 'ʼ') || ('\u{300}'..='\u{36f}').contains(&c);
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (c.is_alphanumeric() || is_mark(c), start) {
            (true, None) => start = Some(i),
            (false, Some(from)) => {
                start = None;
                let word: String = plain_letters(&text[from..i].to_lowercase()).chars().filter(|c| !is_mark(*c)).map(without_accent).collect();
                if !word.is_empty() {
                    out.push((word, from..i));
                }
            }
            _ => {}
        }
    }
    out
}

/// What different forms of a word have in common: "follows" and "follow",
/// but also "thy" and "your", which people swap when they sing from memory.
fn stem(word: &str) -> &str {
    match word {
        "thy" | "thine" | "your" | "yours" => return "your",
        "thou" | "thee" | "ye" | "you" => return "you",
        "hath" | "has" | "hast" | "have" => return "have",
        "doth" | "does" | "dost" | "do" => return "do",
        "art" | "are" | "is" => return "is",
        "shall" | "shalt" | "will" | "wilt" => return "will",
        "oer" | "over" => return "over",
        "heavn" | "heaven" | "heavens" => return "heaven",
        "eer" | "ever" => return "ever",
        "neer" | "never" => return "never",
        "gonna" | "going" => return "go",
        _ => {}
    }
    for end in ["ings", "ing", "eth", "est", "ed", "es", "s", "e"] {
        if let Some(rest) = word.strip_suffix(end) {
            if rest.chars().count() >= 3 && !(end == "s" && rest.ends_with('s')) {
                return rest;
            }
        }
    }
    word
}

/// How many letters to add, drop, change or swap to make `b` from `a`, or
/// None when that is more than `most`.
fn letters_apart(a: &[char], b: &[char], most: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > most {
        return None;
    }
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            row[j] = (last[j - 1] + usize::from(a[i - 1] != b[j - 1])).min(last[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        if row.iter().all(|d| *d > most) {
            return None;
        }
        before = std::mem::replace(&mut last, row);
    }
    Some(last[b.len()]).filter(|d| *d <= most)
}

/// "Verse 2", "[Chorus]" or "3." above pasted words is not part of the song.
fn is_heading(line: &str) -> bool {
    let words = words_of(line);
    let named = |w: &str| {
        matches!(w, "verse" | "stanza" | "chorus" | "refrain" | "bridge" | "intro" | "outro" | "ending" | "tag" | "pre" | "prechorus" | "x2" | "x3" | "x4")
    };
    words.len() <= 3 && words.iter().all(|(w, _)| named(w) || w.chars().all(|c| c.is_ascii_digit()))
}

/// The typed words, in groups of a line or so. A group is looked for as a
/// whole, but the groups may come in any order: a chorus pasted after every
/// verse is written only once in the library.
fn groups_of(text: &str) -> Vec<Vec<String>> {
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut group: Vec<String> = Vec::new();
    let mut left = MAX_WORDS;
    // Pasted into a box of one line, "[Verse 2]" is no longer on its own.
    let text = text.replace('[', "\n[").replace(']', "]\n");
    for line in text.lines().filter(|l| !is_heading(l)) {
        for (word, _) in words_of(line).into_iter().take(left) {
            left -= 1;
            group.push(word);
            if group.len() == 10 {
                groups.push(std::mem::take(&mut group));
            }
        }
        if group.len() >= 5 {
            groups.push(std::mem::take(&mut group));
        }
    }
    match groups.last_mut() {
        Some(last) if group.len() < 5 => last.append(&mut group),
        _ => groups.push(group),
    }
    groups.retain(|g| !g.is_empty());
    groups
}

/// A typed word: how much it counts, and the library's words it may be.
struct Asked {
    weight: f32,
    like: Vec<(usize, f32)>,
}

impl Index {
    fn build(conn: &Connection) -> Result<Self, ContentError> {
        let mut index =
            Self { songs: Vec::new(), vocabulary: Vec::new(), by_word: HashMap::new(), by_stem: HashMap::new() };
        let mut stmt = conn.prepare(
            "SELECT c.id, c.item_type, c.title, s.section_key, s.section_label, s.text
             FROM content_items c JOIN search_index s ON s.item_id = c.id
             WHERE c.item_type IN ('hymn', 'song') ORDER BY c.title COLLATE NOCASE, c.id, s.rowid",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            if index.songs.last().is_none_or(|s| s.id != id) {
                let kind = ItemType::from_str_lossy(&r.get::<_, String>(1)?);
                let title: String = r.get(2)?;
                index.songs.push(Song { id, kind, title: title.clone(), parts: Vec::new(), words: Vec::new() });
                index.add_words(&title, TITLE);
            }
            let text: String = r.get(5)?;
            let part = index.songs.last().map_or(0, |s| s.parts.len());
            index.add_words(&text, part);
            if let Some(song) = index.songs.last_mut() {
                song.parts.push(Part { key: r.get(3)?, label: r.get(4)?, text });
            }
        }
        Ok(index)
    }

    /// Add words to the last song.
    fn add_words(&mut self, text: &str, part: usize) {
        let song = self.songs.len() - 1;
        for (word, at) in words_of(text) {
            let id = match self.by_word.get(&word) {
                Some(id) => *id,
                None => {
                    let id = self.vocabulary.len();
                    self.by_stem.entry(stem(&word).to_string()).or_default().push(id);
                    self.by_word.insert(word.clone(), id);
                    self.vocabulary.push((word, Vec::new()));
                    id
                }
            };
            let songs = &mut self.vocabulary[id].1;
            if songs.last() != Some(&song) {
                songs.push(song);
            }
            self.songs[song].words.push(Word { id, part, at });
        }
    }

    fn weight(&self, songs_with: usize) -> f32 {
        (1.0 + self.songs.len() as f32 / songs_with.max(1) as f32).ln()
    }

    /// `last`: still being typed, so it may be the start of a word.
    fn ask(&self, word: &str, last: bool) -> Asked {
        let mut like: Vec<(usize, f32)> = self
            .by_stem
            .get(stem(word))
            .into_iter()
            .flatten()
            .map(|id| (*id, if self.vocabulary[*id].0 == word { 1.0 } else { 0.95 }))
            .collect();
        if like.is_empty() && last && word.chars().count() >= 2 {
            let starts = self.vocabulary.iter().enumerate().filter(|(_, (w, _))| w.starts_with(word));
            like = starts.map(|(id, _)| (id, 0.9)).collect();
        }
        let letters: Vec<char> = word.chars().collect();
        if like.is_empty() && letters.len() >= 4 {
            let most = if letters.len() >= 7 { 2 } else { 1 };
            for (id, (w, _)) in self.vocabulary.iter().enumerate() {
                let other: Vec<char> = w.chars().collect();
                if let Some(apart) = letters_apart(&letters, &other, most) {
                    like.push((id, 1.0 - 0.2 * apart as f32));
                }
            }
        }
        let songs_with: usize = like.iter().map(|(id, _)| self.vocabulary[*id].1.len()).sum();
        // A word no song has says little: it may be a slip of the tongue.
        let weight = if like.is_empty() { self.weight(1).min(2.5) } else { self.weight(songs_with) };
        Asked { weight, like }
    }

    /// The best place for a group of words in a song: how much of the group's
    /// weight is there in this order, and which words of the song they are.
    fn place(asked: &[Asked], song: &Song) -> (f32, Vec<usize>) {
        let columns = song.words.len() + 1;
        let average = asked.iter().map(|a| a.weight).sum::<f32>() / asked.len().max(1) as f32;
        // Leaving out a word of the song costs a little, so that words close
        // together win from the same words scattered over the song.
        let (skip_song, skip_asked) = (0.15 * average, 0.1 * average);
        let mut score = vec![0.0f32; (asked.len() + 1) * columns];
        let mut best = (0.0, 0);
        let mut row = vec![0.0f32; self::vocabulary_size(asked)];
        for (i, a) in asked.iter().enumerate() {
            a.like.iter().for_each(|(id, like)| row[*id] = *like);
            for j in 1..columns {
                let here = (i + 1) * columns + j;
                let like = row.get(song.words[j - 1].id).copied().unwrap_or(0.0);
                let met = if like > 0.0 { score[here - columns - 1] + like * a.weight } else { 0.0 };
                score[here] = met.max(score[here - columns] - skip_asked).max(score[here - 1] - skip_song).max(0.0);
                if score[here] > best.0 {
                    best = (score[here], here);
                }
            }
            a.like.iter().for_each(|(id, _)| row[*id] = 0.0);
        }
        // Walk back over the words that matched.
        let (mut at, mut found) = (best.1, Vec::new());
        while at >= columns && score[at] > 0.0 {
            let (i, j) = (at / columns - 1, at % columns);
            if score[at] == score[at - columns] - skip_asked {
                at -= columns;
            } else if score[at] == score[at - 1] - skip_song {
                at -= 1;
            } else {
                debug_assert!(i < asked.len());
                found.push(j - 1);
                at -= columns + 1;
            }
        }
        found.reverse();
        (best.0, found)
    }

    fn find(&self, text: &str, limit: usize) -> Vec<SearchHit> {
        let groups = groups_of(text);
        let count: usize = groups.iter().map(Vec::len).sum();
        let still_typing = !text.ends_with(char::is_whitespace);
        let mut position = 0;
        let mut known: HashMap<&str, Asked> = HashMap::new();
        let asked: Vec<Vec<Asked>> = groups
            .iter()
            .map(|g| {
                g.iter()
                    .map(|w| {
                        position += 1;
                        let a = if position == count {
                            self.ask(w, still_typing)
                        } else {
                            let a = known.entry(w).or_insert_with(|| self.ask(w, false));
                            Asked { weight: a.weight, like: a.like.clone() }
                        };
                        a
                    })
                    .collect()
            })
            .collect();
        let total: f32 = asked.iter().flatten().map(|a| a.weight).sum();
        if total <= 0.0 {
            return Vec::new();
        }

        // Which songs have these words at all, in any order.
        let mut shared = vec![0.0f32; self.songs.len()];
        for a in asked.iter().flatten() {
            let mut in_song: HashMap<usize, f32> = HashMap::new();
            for (id, like) in &a.like {
                for song in &self.vocabulary[*id].1 {
                    let best = in_song.entry(*song).or_default();
                    *best = best.max(*like);
                }
            }
            in_song.into_iter().for_each(|(song, like)| shared[song] += like * a.weight / total);
        }
        let mut songs: Vec<usize> = (0..self.songs.len()).filter(|s| shared[*s] >= LEAST).collect();
        songs.sort_by(|a, b| shared[*b].total_cmp(&shared[*a]));
        songs.truncate(COMPARED.max(limit));

        let mut found: Vec<(f32, SearchHit)> = Vec::new();
        for s in songs {
            let song = &self.songs[s];
            let places: Vec<(f32, Vec<usize>)> = asked.iter().map(|g| Self::place(g, song)).collect();
            let in_order = places.iter().map(|p| p.0).sum::<f32>() / total;
            let score = (0.85 * in_order + 0.15 * shared[s]).min(1.0);
            let matched: usize = places.iter().map(|p| p.1.len()).sum();
            if score < LEAST || matched < count.min(2) {
                continue;
            }
            // Open the song where the words begin, or else where most are.
            let share = |i: usize| places[i].0 / asked[i].iter().map(|a| a.weight).sum::<f32>();
            let first = (0..places.len()).find(|i| share(*i) >= 0.6);
            let group = first.or((0..places.len()).max_by(|a, b| share(*a).total_cmp(&share(*b)))).unwrap_or(0);
            found.push((score, song.hit(&places[group].1, score)));
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let least = found.first().map_or(0.0, |f| f.0 * 0.6);
        found.into_iter().filter(|f| f.0 >= least).take(limit).map(|f| f.1).collect()
    }

    /// The songs that words heard from singing may come from, the clearest
    /// first. Many of the words are heard wrongly, so what counts is not how
    /// many of them fit, but how unlikely it is that so many fit by chance.
    fn hear(&self, text: &str, limit: usize) -> Vec<Heard> {
        let groups: Vec<Vec<Asked>> =
            groups_of(text).iter().map(|g| g.iter().map(|w| self.ask(w, false)).collect()).collect();
        let last: Vec<String> = groups_of(text).concat();
        let last: Vec<Asked> = last[last.len().saturating_sub(20)..].iter().map(|w| self.ask(w, false)).collect();
        let mut shared = vec![0.0f32; self.songs.len()];
        for a in groups.iter().flatten() {
            let songs: HashSet<usize> = a.like.iter().flat_map(|(id, _)| self.vocabulary[*id].1.iter().copied()).collect();
            songs.into_iter().for_each(|s| shared[s] += a.weight);
        }
        let mut songs: Vec<usize> = (0..self.songs.len()).filter(|s| shared[*s] > 0.0).collect();
        songs.sort_by(|a, b| shared[*b].total_cmp(&shared[*a]));
        songs.truncate(COMPARED);
        let mut found: Vec<Heard> = songs
            .into_iter()
            .filter_map(|s| {
                let song = &self.songs[s];
                let places: Vec<(f32, Vec<usize>)> = groups.iter().map(|g| Self::place(g, song)).collect();
                // "Holy, holy, holy" says no more than one "holy".
                let weigh = |id: usize| self.weight(self.vocabulary[id].1.len());
                let ids: Vec<usize> = places.iter().flat_map(|p| &p.1).map(|i| song.words[*i].id).collect();
                let different: HashSet<usize> = ids.iter().copied().collect();
                let all: f32 = ids.iter().map(|id| weigh(*id)).sum();
                let once: f32 = different.iter().map(|id| weigh(*id)).sum();
                let evidence = places.iter().map(|p| p.0).sum::<f32>() * once / all.max(0.01);
                if evidence <= 0.0 || song.parts.is_empty() {
                    return None;
                }
                // Where they are now. A refrain is in every verse, so the
                // words before it tell which one this is.
                let now = Self::place(&last, song).1;
                let hit = song.hit(&now[now.len().saturating_sub(4)..], 0.0);
                Some(Heard { evidence, hit: SearchHit { score: None, ..hit }, words: different })
            })
            .collect();
        found.sort_by(|a, b| b.evidence.total_cmp(&a.evidence));
        found.truncate(limit);
        found
    }
}

/// A song that may be the one being sung.
struct Heard {
    evidence: f32,
    /// The different words that fit.
    words: HashSet<usize>,
    hit: SearchHit,
}

/// A song must fit this much better than would any other song by chance.
/// Measured on eleven sung hymns, a sermon and Bible readings.
const CLEAR_BY: f32 = 7.0;
/// And this much by itself; more songs give more chances to be wrong.
const CLEAR: f32 = 10.0;

/// One more than the highest word number in a group.
fn vocabulary_size(asked: &[Asked]) -> usize {
    asked.iter().flat_map(|a| &a.like).map(|(id, _)| id + 1).max().unwrap_or(0)
}

impl Song {
    fn hit(&self, matched: &[usize], score: f32) -> SearchHit {
        // The part with most of the matching words; the title is no part.
        let mut in_part = vec![0; self.parts.len()];
        for w in matched.iter().map(|i| &self.words[*i]).filter(|w| w.part != TITLE) {
            in_part[w.part] += 1;
        }
        let most = in_part.iter().copied().max().unwrap_or(0);
        let part = in_part.iter().position(|n| *n == most).unwrap_or(0);
        let here: Vec<&Range<usize>> =
            matched.iter().map(|i| &self.words[*i]).filter(|w| w.part == part).map(|w| &w.at).collect();
        let p = &self.parts[part];
        SearchHit {
            item_id: self.id.clone(),
            section_key: p.key.clone(),
            section_label: p.label.clone(),
            snippet: snippet(&p.text, &here),
            rank: 0.0,
            item_type: self.kind,
            item_title: self.title.clone(),
            score: Some(score),
        }
    }
}

/// About a line and a half around the matching words, marked with [ ].
fn snippet(text: &str, marks: &[&Range<usize>]) -> String {
    let words = words_of(text);
    let place = |at: &Range<usize>| words.iter().position(|(_, w)| w == at).unwrap_or(0);
    let from = marks.first().map_or(0, |m| place(m).saturating_sub(2));
    let to = marks.last().map_or(0, |m| place(m) + 4).max(from + 12).min(from + 24).min(words.len());
    let Some(first) = words.get(from) else { return String::new() };
    let end = if to == words.len() { text.len() } else { words[to - 1].1.end };
    let mut out = String::from(if from > 0 { "…" } else { "" });
    let mut at = if from == 0 { 0 } else { first.1.start };
    for m in marks.iter().filter(|m| m.end <= end) {
        let between = &text[at..m.start];
        // Neighbouring words share one mark.
        if out.ends_with(']') && between.trim().is_empty() {
            out.pop();
            out.push_str(between);
        } else {
            out.push_str(&between.replace(['[', ']'], ""));
            out.push('[');
        }
        out.push_str(&text[m.start..m.end]);
        out.push(']');
        at = m.end;
    }
    out.push_str(&text[at..end].replace(['[', ']'], ""));
    if end < text.len() {
        out.push('…');
    }
    out
}

impl ContentStore {
    /// The songs these words are most likely from, the best first. `score` is
    /// the share of the words found in this order; 1 means all of them.
    pub fn find_songs(&self, text: &str, limit: usize) -> Result<Vec<SearchHit>, ContentError> {
        if text.trim().is_empty() {
            return Ok(Vec::new());
        }
        Ok(self.song_index()?.find(text, limit))
    }

    fn song_index(&self) -> Result<std::sync::Arc<Index>, ContentError> {
        let conn = self.conn.lock();
        let mut index = self.songs.lock();
        Ok(match &*index {
            Some(i) => i.clone(),
            _ => index.insert(std::sync::Arc::new(Index::build(&conn)?)).clone(),
        })
    }

    /// The song being sung, from the words heard so far, or nothing when that
    /// is not clear. More than one when the library has it more than once.
    pub fn hear_songs(&self, text: &str) -> Result<Vec<SearchHit>, ContentError> {
        let index = self.song_index()?;
        let found = index.hear(text, 8);
        let Some(best) = found.first() else { return Ok(Vec::new()) };
        let same = |h: &&Heard| {
            h.evidence >= best.evidence * 0.8
                && h.words.intersection(&best.words).count() * 10 >= best.words.len() * 7
        };
        let next = found.iter().find(|h| !same(h)).map_or(0.0, |h| h.evidence);
        let needed = CLEAR + (index.songs.len() as f32).ln();
        if best.words.len() < 5 || best.evidence < needed || best.evidence - next < CLEAR_BY {
            return Ok(Vec::new());
        }
        Ok(found.iter().filter(same).take(3).map(|h| h.hit.clone()).collect())
    }

    /// Everything the words may be: a hymn number, songs, then verses and the
    /// rest. A song comes up once, at the part with the words.
    pub fn search_everything(&self, query: &str, limit: i64) -> Result<Vec<SearchHit>, ContentError> {
        let loose = self.search(query, limit)?;
        let one_word = words_of(query).len() < 2;
        let is_song = |h: &SearchHit| matches!(h.item_type, ItemType::Hymn | ItemType::Song);
        // One word is looked up as it is, unless no song has it.
        let songs = if one_word && loose.iter().any(is_song) { Vec::new() } else { self.find_songs(query, 20)? };
        // A verse with these very words comes before a song that is only like
        // them: "for God so loved the world".
        let quoted = if one_word { Vec::new() } else { self.search_kind(query, true, true, limit)? };
        let (sure, others): (Vec<_>, Vec<_>) = songs.into_iter().partition(|s| s.score >= Some(SURE));
        let (close, far): (Vec<_>, Vec<_>) = others.into_iter().partition(|s| s.score >= Some(CLOSE));
        let mut out = self.find_hymn_number(query)?;
        let numbered = out.len();
        let mut listed: HashSet<(String, Option<String>)> = HashSet::new();
        for hit in sure.into_iter().chain(quoted).chain(close).chain(loose).chain(far) {
            let song = is_song(&hit) && !one_word;
            if listed.insert((hit.item_id.clone(), (!song).then(|| hit.section_key.clone()))) {
                out.push(hit);
            }
        }
        out.truncate(numbered + limit.max(0) as usize);
        Ok(out)
    }
}

/// From this score a song has the words, give or take a small one.
pub const SURE: f32 = 0.97;
/// From this score a song comes before verses that only share the words.
pub const CLOSE: f32 = 0.75;

#[cfg(test)]
mod tests {
    use super::super::import;
    use super::*;

    fn store(tag: &str) -> ContentStore {
        let dir = std::env::temp_dir().join(format!("biblelive-lyrics-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        ContentStore::open_at(dir).unwrap()
    }

    #[test]
    fn words_and_spelling() {
        let apart = |a: &str, b: &str| letters_apart(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>(), 2);
        assert_eq!(apart("amazing", "amazing"), Some(0));
        assert_eq!(apart("amzing", "amazing"), Some(1));
        assert_eq!(apart("recieve", "receive"), Some(1), "two letters swapped");
        assert_eq!(apart("grace", "stone"), None);
        assert_eq!(stem("follows"), stem("follow"));
        assert_eq!(stem("thy"), stem("your"));
        assert_eq!(stem("cross"), "cross");
        let words: Vec<_> = words_of("Heav’n, Onyankopɔn!").into_iter().map(|w| w.0).collect();
        assert_eq!(words, ["heavn", "onyankopon"]);
        assert!(is_heading("[Verse 2]") && is_heading("Chorus:") && is_heading("3."));
        assert!(!is_heading("Praise Him") && !is_heading("Bridge over water"));
    }

    /// On the hymns that come with the app.
    #[test]
    fn finds_songs_by_almost_the_right_words() {
        let s = store("find");
        let first = |q: &str| {
            let t = std::time::Instant::now();
            let found = s.find_songs(q, 5).unwrap();
            println!("{:?} in {} ms", q.chars().take(60).collect::<String>(), t.elapsed().as_millis());
            for f in &found {
                println!("    {:.2} {} | {} | {}", f.score.unwrap(), f.item_title, f.section_label, f.snippet);
            }
            found.into_iter().next()
        };
        for (q, title, part) in [
            ("amazing grace how sweet the sound", "Amazing Grace", "Verse 1"),
            ("amazing grace so sweet a sound that save a wretch", "Amazing Grace", "Verse 1"),
            ("amzing grase how swet the sound", "Amazing Grace", "Verse 1"),
            ("through many dangers toils and snares", "Amazing Grace", "Verse 3"),
            ("this is my story this is my song", "Blessed Assurance", "Chorus"),
            ("this is my song this is my story praising my savior", "Blessed Assurance", "Chorus"),
            ("blessed asurance jesus is mine", "Blessed Assurance", "Verse 1"),
            ("what a friend we have in jesus all our sins and grief to bear", "What a Friend We Have in Jesus", "Verse 1"),
            ("all your sins and griefs he bears", "What a Friend We Have in Jesus", "Verse 1"),
        ] {
            let hit = first(q).unwrap_or_else(|| panic!("nothing for {q}"));
            assert_eq!((hit.item_title.as_str(), hit.section_label.as_str()), (title, part), "{q}");
        }
        assert!(first("amazing grace how sweet the sound").unwrap().score.unwrap() > 0.99);
        assert!(first("amazing grace how sw").unwrap().score.unwrap() > 0.9, "while still typing");
        for q in ["", "  ", "?!", "quarterly budget spreadsheet meeting", "zzxqj"] {
            assert!(first(q).is_none(), "{q}");
        }
    }

    /// Every hymn, pasted whole with headings and with some words changed.
    #[test]
    fn finds_pasted_songs() {
        let s = store("paste");
        let t = std::time::Instant::now();
        let (mut right, mut total) = (0, 0);
        for i in s.list_items(Some(&ItemType::Hymn), None, None, "title", 1000, 0).unwrap().iter().step_by(4) {
            let item = s.get_item(&i.id).unwrap().unwrap();
            let mut text = String::new();
            for (n, p) in item.parts().iter().enumerate() {
                text += &format!("[{}]\n", p.label);
                for (l, line) in p.lines.iter().enumerate() {
                    // Drop a word here and spoil one there.
                    let words: Vec<_> = line.split(' ').enumerate().filter(|(w, _)| (w + l + n) % 7 != 3).map(|w| w.1).collect();
                    text += &words.join(" ");
                    text += "\n";
                }
            }
            total += 1;
            let found = s.find_songs(&text, 3).unwrap();
            if found.first().is_some_and(|f| f.item_id == i.id) {
                right += 1;
            } else {
                println!("{} came out as {:?}", i.title, found.iter().map(|f| (&f.item_title, f.score)).collect::<Vec<_>>());
            }
        }
        println!("{right} of {total} in {} ms", t.elapsed().as_millis());
        assert!(right * 100 >= total * 98, "{right} of {total}");
    }

    #[test]
    fn follows_changes_and_other_languages() {
        let s = store("change");
        let add = |id: &str, title: &str, text: &str, language: &str| {
            let song = import::import_text(id.into(), title.into(), ItemType::Song, text, language, "unknown").unwrap();
            s.insert_item(&song).unwrap();
        };
        add("s1", "In Kumasi", "[Verse 1]\nSurely goodness and mercy\nShall follow me in Kumasi", "en");
        add("s2", "Onyame ye", "[Verse 1]\nOnyankopɔn yɛ me hwɛfoɔ\nHwee renhia me da", "tw");
        let hit = s.find_songs("Your goodness and mercy follows me in Kumasi", 3).unwrap().remove(0);
        assert_eq!(hit.item_id, "s1");
        assert_eq!(hit.snippet, "Surely [goodness and mercy] Shall [follow me in Kumasi]");
        assert!(hit.score.unwrap() < 1.0);
        let hit = s.find_songs("onyankopon ye me hwefo", 3).unwrap().remove(0);
        assert_eq!((hit.item_id.as_str(), hit.snippet.as_str()), ("s2", "[Onyankopɔn yɛ me hwɛfoɔ] Hwee renhia me da"));
        let mut song = s.get_item("s1").unwrap().unwrap();
        song.title = "In Tamale".into();
        s.update_item(&song).unwrap();
        assert_eq!(s.find_songs("goodness and mercy follow me in Kumasi", 3).unwrap()[0].item_title, "In Tamale");
        let backup = s.export_all().unwrap();
        s.delete_item("s2").unwrap();
        assert!(s.find_songs("onyankopon ye me hwefo", 3).unwrap().is_empty());
        s.import_all(&backup).unwrap();
        assert_eq!(s.find_songs("onyankopon ye me hwefo", 3).unwrap()[0].item_id, "s2");
    }

    /// The words are what the speech model wrote down from real singing.
    #[test]
    fn knows_a_song_from_badly_heard_singing() {
        let s = store("heard");
        let heard = |text: &str| -> Vec<(String, String)> {
            s.hear_songs(text).unwrap().into_iter().map(|h| (h.item_title, h.section_label)).collect()
        };
        for (text, title) in [
            ("Amazing grace, how sweet the sound that says.\nIt are rich like me.\nI once was lost, but now am bound, was blind.", "Amazing Grace"),
            ("Rock of Ages, clapped for me. Let me hide myself in me.\nLet the water and the blood from thy wounded side which flowed, be of", "Rock of Ages"),
            ("I'll firm a foundation he saints of the Lord is laid for your faith in his excellent", "How Firm a Foundation"),
            ("Take away our bento-sitting, how fond, oh, make a be, and a faith.\nWith us it's beginning, said our hearts at liberty.", "Love Divine, All Loves Excelling"),
        ] {
            assert_eq!(heard(text).first().map(|h| h.0.as_str()), Some(title), "{text}");
        }
        // The part they are singing now, not the one they began with.
        let later = heard("Nothing in my hand I bring, simply to the cross I cling.\nWhile I draw this fleeting breath, when my eyes shall close in death.");
        assert_eq!(later[0].0, "Rock of Ages");
        assert_ne!(later[0].1, heard("Rock of Ages, clapped for me. Let me hide myself in me.")[0].1);

        // The refrain is in every verse; this is the second.
        let refrain = heard("The like the wanderer.\nThe sun gone down.\nDarkness be over me.\nMy rest are stone.\nYet in my dreams I'd be near a little my God.\nTo be\nHere are my God to\nTo thee.\nMe, error to thee.");
        assert_eq!(refrain, [("Nearer, My God, to Thee".to_string(), "Verse 2".to_string())]);

        for text in [
            "",
            "holy holy holy holy holy holy holy holy",
            "Thank you. Thank you. Please be seated.",
            "And so the Lord said to him, go and tell the people that the time has come, and they shall see what I will do for them",
            "The offering this morning is for the building fund, and the youth meeting is on Friday at six",
            "For God so loved the world, that he gave his only begotten Son, that whosoever believeth in him should not perish",
        ] {
            assert_eq!(heard(text), [], "{text}");
        }

        // The same song twice in the library: either may be the right one.
        let mut copy = s.get_item(&s.hear_songs("Rock of Ages, clapped for me. Let me hide myself in me.").unwrap()[0].item_id).unwrap().unwrap();
        copy.id = "our-rock".into();
        copy.title = "Rock of Ages (ours)".into();
        s.insert_item(&copy).unwrap();
        assert_eq!(heard("Rock of Ages, clapped for me. Let me hide myself in me.").len(), 2);
    }

    #[test]
    fn everything_in_a_sensible_order() {
        let s = store("everything");
        let first = |q: &str| s.search_everything(q, 50).unwrap().remove(0);
        assert!(first("for God so loved the world that he gave").section_key == "john.3.16");
        assert_eq!(first("amazing grace so sweet the sounds").item_title, "Amazing Grace");
        let hits = s.search_everything("amazing grace", 50).unwrap();
        assert_eq!(hits.iter().filter(|h| h.item_title == "Amazing Grace").count(), 1, "each song once");
        assert!(!s.search_everything("amzing", 50).unwrap().is_empty(), "one misspelt word");
    }

    /// Typing must stay smooth in a library with thousands of songs.
    #[test]
    #[ignore = "makes a big library; run with --release --ignored"]
    fn speed_with_many_songs() {
        let s = store("speed");
        let hymns = s.list_items(Some(&ItemType::Hymn), None, None, "title", 1000, 0).unwrap();
        for copy in 0..15 {
            for i in &hymns {
                let mut item = s.get_item(&i.id).unwrap().unwrap();
                item.id = format!("{}-{copy}", item.id);
                s.insert_item(&item).unwrap();
            }
        }
        for q in ["amazing grace so sweet a sound", "amazing grace so sweet a soun", "all hail the pwer of jesus nam"] {
            let t = std::time::Instant::now();
            let n = s.find_songs(q, 20).unwrap().len();
            println!("{q}: {n} in {} ms", t.elapsed().as_millis());
        }
    }
}
