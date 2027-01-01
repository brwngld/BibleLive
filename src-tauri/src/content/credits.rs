//! Who wrote a song, who owns it and under which licence it is shown. The
//! details are read from song files and pasted words, kept in the item's
//! metadata (`author`, `copyright`, `ccli`) and shown as one small line under
//! songs that are not free to use.

use super::model::{ContentItem, ItemType};
use serde::Serialize;
use serde_json::Value;

/// The setting that holds the church's own licence, such as "CCLI Licence 12345".
pub const CHURCH_LICENCE: &str = "church_licence";

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Credits {
    pub author: String,
    /// Year and owner, without the ©.
    pub copyright: String,
    /// The number of the song in the CCLI catalogue.
    pub ccli: String,
}

impl Credits {
    pub fn new(author: &str, copyright: &str, ccli: &str) -> Self {
        Self {
            author: author.trim().into(),
            copyright: clean_copyright(copyright),
            ccli: ccli.chars().filter(char::is_ascii_digit).collect(),
        }
    }

    /// Write them into a new item. A song that names its owner is not of
    /// "unknown" licence; one the person chose stays as it is.
    pub fn apply(self, item: &mut ContentItem) {
        if !self.copyright.is_empty() && item.license == "unknown" {
            item.license = "copyrighted".into();
        }
        for (key, value) in [("author", self.author), ("copyright", self.copyright), ("ccli", self.ccli)] {
            if !value.is_empty() {
                item.metadata[key] = value.into();
            }
        }
    }
}

/// "© 2012 Some Music. All rights reserved." -> "2012 Some Music". Empty when
/// it says the song is in the public domain.
fn clean_copyright(s: &str) -> String {
    let mut s = s.trim();
    loop {
        let before = s;
        for mark in ["©", "(c)", "copyright", ":"] {
            if s.get(..mark.len()).is_some_and(|m| m.eq_ignore_ascii_case(mark)) {
                s = s[mark.len()..].trim_start();
            }
        }
        if s == before {
            break;
        }
    }
    let lower = s.to_ascii_lowercase();
    if lower.contains("public domain") {
        return String::new();
    }
    let end = lower.find("all rights reserved").unwrap_or(s.len());
    s[..end].trim_end_matches([' ', '.', ',', ';', '|', '(']).into()
}

enum Line {
    Ccli(String),
    Copyright(String),
    Small,
}

/// A line that can only be small print.
fn small_print(line: &str) -> Option<Line> {
    let l = line.trim().to_ascii_lowercase();
    let digit = l.contains(|c: char| c.is_ascii_digit());
    if l.starts_with("ccli") {
        let number = l.rsplit(|c: char| !c.is_ascii_digit()).find(|n| !n.is_empty()).unwrap_or("").to_string();
        let church = l.contains("licen");
        return (church || digit).then(|| if church { Line::Small } else { Line::Ccli(number) });
    }
    // "(C)" alone can name a chorus, and lyrics can use the word.
    if l.starts_with('©') || (digit && (l.starts_with("(c)") || l.starts_with("copyright"))) {
        return Some(Line::Copyright(clean_copyright(line)));
    }
    let small = l.starts_with("for use solely")
        || l.starts_with("all rights reserved")
        || l.starts_with("note: reproduction")
        || l.contains("www.ccli.com");
    small.then_some(Line::Small)
}

/// "Words and music by A and B" -> "A and B".
fn named_writer(line: &str) -> Option<&str> {
    let line = line.trim();
    ["words and music", "words & music", "lyrics and music", "words", "lyrics", "written", "writers", "writer", "author"]
        .iter()
        .find_map(|p| {
            let rest = line.get(..p.len()).filter(|s| s.eq_ignore_ascii_case(p)).map(|_| line[p.len()..].trim_start())?;
            let by = rest.strip_prefix(':').or_else(|| rest.get(..3).filter(|b| b.eq_ignore_ascii_case("by ")).map(|_| &rest[3..]))?;
            Some(by.trim_start_matches(':').trim()).filter(|w| !w.is_empty())
        })
}

/// Take the small print out of the words of a song, as song sites add it below
/// them. Text without any comes back as it was.
pub fn take_credits(text: &str) -> (String, Credits) {
    let mut lines: Vec<&str> = text.lines().collect();
    let kinds: Vec<Option<Line>> = lines.iter().map(|l| small_print(l)).collect();
    let mut credits = Credits::default();
    let mut owners: Vec<String> = Vec::new();
    for kind in kinds.iter().flatten() {
        match kind {
            Line::Ccli(n) if credits.ccli.is_empty() => credits.ccli = n.clone(),
            Line::Copyright(c) if !c.is_empty() && !owners.contains(c) => owners.push(c.clone()),
            _ => {}
        }
    }
    credits.copyright = owners.join("; ");

    let Some(first) = kinds.iter().position(Option::is_some) else { return (text.into(), credits) };
    let blank = |i: usize| lines.get(i).is_none_or(|l| l.trim().is_empty());
    let lone = |i: usize| (i == 0 || blank(i - 1) || kinds[i - 1].is_some()) && (blank(i + 1) || kinds[i + 1].is_some());
    // The writers stand next to the small print, named as such or alone on a
    // line beside the song's number.
    let writer = (first.saturating_sub(3)..lines.len())
        .filter(|&i| kinds[i].is_none())
        .find_map(|i| named_writer(lines[i]).map(|w| (i, w)))
        .or_else(|| {
            let number = kinds.iter().position(|k| matches!(k, Some(Line::Ccli(_))))?;
            let after = (number + 1..lines.len()).find(|&i| !blank(i));
            let more = |i: usize| kinds[i + 1..].iter().any(Option::is_some);
            let after = after.filter(|&i| kinds[i].is_none() && lone(i) && more(i));
            let before = number.checked_sub(1).filter(|&i| kinds[i].is_none() && !blank(i) && lone(i));
            after.or(before).map(|i| (i, lines[i].trim()))
        });
    let writer_line = writer.map(|(i, _)| i);
    if let Some((_, w)) = writer {
        credits.author = w.split('|').map(str::trim).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", ");
    }
    let mut i = 0;
    lines.retain(|_| {
        i += 1;
        kinds[i - 1].is_none() && writer_line != Some(i - 1)
    });
    (lines.join("\n"), credits)
}

/// The church's licence as it is shown. A bare number is a CCLI one.
pub fn church_licence(typed: &str) -> String {
    let t: String = typed.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) { format!("CCLI Licence {t}") } else { t }
}

/// The small line under a song, or None when it is free to use or nothing is
/// known about it.
pub fn credit_line(item: &ContentItem, church: &str) -> Option<String> {
    if !matches!(item.item_type, ItemType::Song | ItemType::Hymn) {
        return None;
    }
    let text = |key: &str| item.metadata.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let (copyright, ccli) = (clean_copyright(&text("copyright")), text("ccli"));
    let mut author = text("author");
    if author.is_empty() {
        // Older imports kept a list.
        let list = item.metadata.get("authors").and_then(Value::as_array);
        author = list.into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
    }
    let last = match item.license.as_str() {
        "public-domain" | "cc0" => return None,
        "cc-by" => "CC BY",
        "cc-by-sa" => "CC BY-SA",
        "copyrighted" => church,
        _ if copyright.is_empty() && ccli.is_empty() => return None,
        _ => church,
    };
    let parts = [
        author,
        if copyright.is_empty() { copyright } else { format!("© {copyright}") },
        if ccli.is_empty() { ccli } else { format!("CCLI Song {ccli}") },
        last.trim().to_string(),
    ];
    let line = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ");
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::import::{import_song_xml, import_text};

    #[test]
    fn small_print_is_taken_out_of_the_words() {
        let sheet = "Verse 1\nLine one\nLine two\n\nChorus\nSing\n\nAda Mensah | Kofi Boateng\nCCLI Song # 1234567\n\
            © 2012 Example Music (Admin. by Other)\nFor use solely with the SongSelect® Terms of Use.  All rights reserved. www.ccli.com\nCCLI License # 98765";
        let (words, c) = take_credits(sheet);
        assert_eq!(words.trim_end(), "Verse 1\nLine one\nLine two\n\nChorus\nSing");
        assert_eq!(c, Credits::new("Ada Mensah, Kofi Boateng", "2012 Example Music (Admin. by Other)", "1234567"));
        // The writers between the number and the owner.
        let (words, c) = take_credits("One\nTwo\n\nCCLI Song # 55\n\nAda Mensah\n\n(c) 1999 A Music\n(c) 2001 B Music");
        assert_eq!(words.trim_end(), "One\nTwo");
        assert_eq!(c, Credits::new("Ada Mensah", "1999 A Music; 2001 B Music", "55"));
        let (words, c) = take_credits("One\nTwo\n\nWords and music by Ada Mensah\nCopyright 1999 A Music. All rights reserved.");
        assert_eq!((words.trim_end(), c), ("One\nTwo", Credits::new("Ada Mensah", "1999 A Music", "")));
    }

    #[test]
    fn words_that_only_look_like_small_print_stay() {
        for text in [
            "(C)\nSing it out\n\nWritten by the hand of God",
            "Copyright of heaven\nWords by which I live",
            "One\r\nTwo\r\n",
            "",
        ] {
            assert_eq!(take_credits(text), (text.to_string(), Credits::default()));
        }
        // The last line of a verse is no writer.
        let (words, c) = take_credits("One\nTwo\nCCLI Song # 5");
        assert_eq!((words.as_str(), c.author.as_str(), c.ccli.as_str()), ("One\nTwo", "", "5"));
        let (words, c) = take_credits("One\nTwo\n© 2001 B\n\nThree\nFour");
        assert_eq!((words.as_str(), c.author.as_str()), ("One\nTwo\n\nThree\nFour", ""));
    }

    #[test]
    fn song_files_bring_their_credits() {
        let xml = "<song><title>T</title><author>A &amp; B</author><copyright>2004 C Music</copyright><ccli>42</ccli><lyrics>[V1]\n one</lyrics></song>";
        let opensong = import_song_xml("x".into(), "t".into(), ItemType::Song, xml, "en", "unknown").unwrap();
        let xml = "<lyrics><properties><authors><author>A</author><author type=\"music\">B</author></authors><copyright>public domain</copyright>\
            <ccliNo>42</ccliNo></properties><verse name=\"v1\"><lines>one</lines></verse></lyrics>";
        let openlyrics = import_song_xml("x".into(), "t".into(), ItemType::Song, xml, "en", "unknown").unwrap();
        assert_eq!(credit_line(&opensong, "").as_deref(), Some("A & B · © 2004 C Music · CCLI Song 42"));
        assert_eq!((opensong.license.as_str(), opensong.visibility.as_str()), ("copyrighted", "private"));
        assert_eq!(openlyrics.metadata["author"], "A, B");
        assert_eq!((openlyrics.license.as_str(), openlyrics.metadata.get("copyright")), ("unknown", None));

        let text = "one\n\n© 2004 C Music";
        let song = import_text("x".into(), "t".into(), ItemType::Song, text, "en", "unknown").unwrap();
        assert_eq!(song.body["sections"].as_array().unwrap().len(), 1);
        assert_eq!(credit_line(&song, "CCLI Licence 7").as_deref(), Some("© 2004 C Music · CCLI Licence 7"));
        // A sermon keeps every line, and shows none of this.
        let doc = import_text("x".into(), "t".into(), ItemType::Document, text, "en", "copyrighted").unwrap();
        assert_eq!((doc.body["sections"].as_array().unwrap().len(), credit_line(&doc, "L")), (2, None));
    }

    #[test]
    fn only_songs_that_belong_to_someone_get_the_line() {
        let mut song = import_text("x".into(), "t".into(), ItemType::Song, "one", "en", "unknown").unwrap();
        song.metadata["author"] = "Ada".into();
        let mut line = |licence: &str| {
            song.license = licence.into();
            credit_line(&song, "CCLI Licence 7")
        };
        assert_eq!(line("public-domain"), None);
        assert_eq!(line("unknown"), None);
        assert_eq!(line("cc-by-sa").as_deref(), Some("Ada · CC BY-SA"));
        assert_eq!(line("copyrighted").as_deref(), Some("Ada · CCLI Licence 7"));

        assert_eq!(church_licence(" 123456 "), "CCLI Licence 123456");
        assert_eq!(church_licence("One  License A-12"), "One License A-12");
        assert_eq!(church_licence("  "), "");
    }
}
