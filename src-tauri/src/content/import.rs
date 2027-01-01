//! Content importers — plain text and Word .docx (v1 formats).
//!
//! Every import carries a license field and defaults visibility to
//! `private` when the license is copyrighted, per the licensing decision
//! in docs/DECISIONS.md.

use super::credits::{take_credits, Credits};
use super::model::{ContentItem, ItemType, Section};
use super::ContentError;
use std::io::Read;
use std::path::Path;

/// Detect visibility from license: copyrighted content stays private.
pub fn visibility_for_license(license: &str) -> &'static str {
    match license {
        "public-domain" | "cc0" | "cc-by" | "cc-by-sa" => "public",
        "copyrighted" | "unknown" => "private",
        _ => "private",
    }
}

/// Import plain text. Sections are split on blank lines (a blank line
/// separates stanzas / paragraphs); optional "[Verse 1]" / "Chorus:" style
/// headers become section labels.
pub fn import_text(
    id: String,
    title: String,
    item_type: ItemType,
    text: &str,
    language: &str,
    license: &str,
) -> Result<ContentItem, ContentError> {
    let (body, credits) = if matches!(item_type, ItemType::Song | ItemType::Hymn) {
        let (words, credits) = take_credits(text);
        (song_body(song_from_text(&words)), credits)
    } else {
        (serde_json::json!({ "sections": sections_from_text(text) }), Credits::default())
    };
    if body["sections"].as_array().is_none_or(Vec::is_empty) {
        return Err(ContentError::Other("no content found in text".into()));
    }
    let mut item = ContentItem {
        id,
        item_type,
        title,
        language: language.to_string(),
        license: license.to_string(),
        visibility: visibility_for_license(license).to_string(),
        metadata: serde_json::json!({ "source": "text-import" }),
        body,
    };
    credits.apply(&mut item);
    Ok(item)
}

/// Import a file: dispatch on extension (.txt, .docx).
pub fn import_file(
    id: String,
    title: String,
    item_type: ItemType,
    path: &Path,
    language: &str,
    license: &str,
) -> Result<ContentItem, ContentError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "text" | "md" => {
            let text = std::fs::read_to_string(path)?;
            import_text(id, title, item_type, &text, language, license)
        }
        "docx" => {
            let mut text = extract_docx_text(path)?;
            // Songs are usually typed one line per paragraph, with an empty
            // paragraph between the verses.
            if matches!(item_type, ItemType::Song | ItemType::Hymn) && text.contains("\n\n\n\n") {
                text = text.replace("\n\n", "\n");
            }
            import_text(id, title, item_type, &text, language, license)
        }
        "xml" => {
            let text = std::fs::read_to_string(path)?;
            import_song_xml(id, title, item_type, &text, language, license)
        }
        other => Err(ContentError::Other(format!(
            "unsupported file type: .{} (supported: .txt, .docx, .xml)",
            other
        ))),
    }
}

/// Import a song from XML: OpenLyrics (`<lyrics>`) or OpenSong (`<song>`),
/// sniffed from the root element. The file's own title/author win over the
/// dialog's when present.
pub fn import_song_xml(
    id: String,
    title: String,
    item_type: ItemType,
    xml: &str,
    language: &str,
    license: &str,
) -> Result<ContentItem, ContentError> {
    // Sniff the ROOT element: skip the XML declaration, then look at the
    // first tag. (Containment would misroute OpenSong files — they embed a
    // <lyrics> block inside <song>.)
    let rest = xml.trim_start();
    let rest = match rest.strip_prefix("<?xml") {
        Some(after) => match after.find('>') {
            Some(i) => &after[i + 1..],
            None => rest,
        },
        None => rest,
    };
    let head = rest.trim_start();
    if head.starts_with("<lyrics") {
        import_openlyrics(id, title, item_type, xml, language, license)
    } else if head.starts_with("<song") {
        import_opsong(id, title, item_type, xml, language, license)
    } else {
        Err(ContentError::Other(
            "not a recognized song XML (expected OpenLyrics <lyrics> or OpenSong <song>)"
                .into(),
        ))
    }
}

/// Prettify a section tag: "v1" → "Verse 1", "c" → "Chorus"; unknown tags
/// pass through unchanged.
fn prettify_tag(tag: &str) -> String {
    let t = tag.trim();
    let split = t.find(|c: char| c.is_ascii_digit()).unwrap_or(t.len());
    let (letters, num) = t.split_at(split);
    let word = match letters.to_ascii_lowercase().as_str() {
        "v" => "Verse",
        "c" => "Chorus",
        "b" => "Bridge",
        "p" => "Pre-chorus",
        "i" => "Intro",
        "e" => "Ending",
        "o" => "Outro",
        "t" => "Tag",
        _ => return t.to_string(),
    };
    if num.is_empty() {
        word.to_string()
    } else {
        format!("{} {}", word, num)
    }
}

/// OpenLyrics (openlyrics.info) — structured XML used by OpenLP and many
/// other worship tools.
pub fn import_openlyrics(
    id: String,
    title: String,
    item_type: ItemType,
    xml: &str,
    language: &str,
    license: &str,
) -> Result<ContentItem, ContentError> {
    use quick_xml::events::Event;

    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut file_title = String::new();
    let mut authors: Vec<String> = Vec::new();
    let (mut copyright, mut ccli) = (String::new(), String::new());
    let (mut in_copyright, mut in_ccli) = (false, false);
    let mut in_title = false;
    let mut in_author = false;
    let mut in_order = false;
    let mut order = String::new();
    let mut sections: Vec<Section> = Vec::new();
    let mut verse_name: Option<String> = None;
    let mut lines_buf: Vec<String> = Vec::new();
    let mut current_line = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.name().as_ref() {
                b"title" => in_title = true,
                b"author" => in_author = true,
                b"copyright" => in_copyright = true,
                b"ccliNo" => in_ccli = true,
                b"verseOrder" => in_order = true,
                b"verse" => {
                    if let Some(n) = verse_name.take() {
                        if !lines_buf.is_empty() {
                            sections.push(Section { label: prettify_tag(&n), lines: std::mem::take(&mut lines_buf) });
                        }
                    }
                    current_line.clear();
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"name" {
                            verse_name = Some(String::from_utf8_lossy(&attr.value).trim().to_string());
                        }
                    }
                }
                b"br" | b"lines" => {}
                _ => {}
            },
            Ok(Event::Empty(e)) if e.name().as_ref() == b"br" => {
                let t = current_line.trim().to_string();
                if !t.is_empty() {
                    lines_buf.push(t);
                }
                current_line.clear();
            }
            Ok(Event::Text(t)) => {
                let text = t
                    .unescape()
                    .map_err(|e| ContentError::Other(format!("openlyrics text error: {}", e)))?;
                if in_title {
                    file_title = text.trim().to_string();
                } else if in_author {
                    let name = text.trim().to_string();
                    if !authors.contains(&name) {
                        authors.push(name);
                    }
                } else if in_copyright {
                    copyright.push_str(&text);
                } else if in_ccli {
                    ccli.push_str(&text);
                } else if in_order {
                    order = text.trim().to_string();
                } else if verse_name.is_some() {
                    if !current_line.is_empty() {
                        current_line.push(' ');
                    }
                    current_line.push_str(text.trim());
                }
            }
            Ok(Event::End(e)) => match e.name().as_ref() {
                b"title" => in_title = false,
                b"author" => in_author = false,
                b"copyright" => in_copyright = false,
                b"ccliNo" => in_ccli = false,
                b"verseOrder" => in_order = false,
                b"lines" => {
                    let t = current_line.trim().to_string();
                    if !t.is_empty() {
                        lines_buf.push(t);
                    }
                    current_line.clear();
                }
                b"verse" => {
                    if let Some(n) = verse_name.take() {
                        let t = current_line.trim().to_string();
                        if !t.is_empty() {
                            lines_buf.push(t);
                        }
                        current_line.clear();
                        if !lines_buf.is_empty() {
                            sections.push(Section { label: prettify_tag(&n), lines: std::mem::take(&mut lines_buf) });
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(ContentError::Other(format!("openlyrics parse error: {}", e)))
            }
            _ => {}
        }
    }

    if sections.is_empty() {
        return Err(ContentError::Other("no verses found in the OpenLyrics file".into()));
    }
    let order = order_from_tags(&order, &sections);
    let mut item = ContentItem {
        id,
        item_type,
        title: if file_title.is_empty() { title } else { file_title },
        language: language.to_string(),
        license: license.to_string(),
        visibility: visibility_for_license(license).to_string(),
        metadata: serde_json::json!({ "source": "openlyrics" }),
        body: song_body((sections, order)),
    };
    Credits::new(&authors.join(", "), &copyright, &ccli).apply(&mut item);
    Ok(item)
}

/// OpenSong — lyrics are plain text with [Tag] section markers inside a
/// simple XML wrapper.
pub fn import_opsong(
    id: String,
    title: String,
    item_type: ItemType,
    xml: &str,
    language: &str,
    license: &str,
) -> Result<ContentItem, ContentError> {
    let file_title = xml_text_between(xml, "<title>", "</title>");
    let credits = Credits::new(
        &xml_text_between(xml, "<author>", "</author>"),
        &xml_text_between(xml, "<copyright>", "</copyright>"),
        &xml_text_between(xml, "<ccli>", "</ccli>"),
    );
    let lyrics = xml_text_between(xml, "<lyrics>", "</lyrics>");
    let order = xml_text_between(xml, "<presentation>", "</presentation>");
    if lyrics.is_empty() {
        return Err(ContentError::Other("no <lyrics> block in the OpenSong file".into()));
    }

    let mut sections: Vec<Section> = Vec::new();
    let mut current_label = String::new();
    let mut current_lines: Vec<String> = Vec::new();

    for raw in lyrics.lines() {
        let t = raw.trim();
        if t.is_empty() || t.starts_with(['.', ';']) {
            continue; // chords and comments
        }
        if t.starts_with('[') && t.ends_with(']') && t.len() > 2 {
            if !current_lines.is_empty() {
                sections.push(Section {
                    label: if current_label.trim().is_empty() {
                        String::new()
                    } else {
                        prettify_tag(current_label.trim())
                    },
                    lines: std::mem::take(&mut current_lines),
                });
            }
            current_label = t[1..t.len() - 1].to_string();
            continue;
        }
        current_lines.push(t.to_string());
    }
    if !current_lines.is_empty() {
        sections.push(Section {
            label: if current_label.trim().is_empty() {
                String::new()
            } else {
                prettify_tag(current_label.trim())
            },
            lines: current_lines,
        });
    }

    // Label any tag-less stanzas sequentially.
    let mut counter = 0;
    for sec in &mut sections {
        if sec.label.is_empty() {
            counter += 1;
            sec.label = format!("Verse {}", counter);
        }
    }
    if sections.is_empty() {
        return Err(ContentError::Other("no lyric lines in the OpenSong file".into()));
    }

    let order = order_from_tags(&order, &sections);
    let mut item = ContentItem {
        id,
        item_type,
        title: if file_title.is_empty() { title } else { file_title },
        language: language.to_string(),
        license: license.to_string(),
        visibility: visibility_for_license(license).to_string(),
        metadata: serde_json::json!({ "source": "opsong" }),
        body: song_body((sections, order)),
    };
    credits.apply(&mut item);
    Ok(item)
}

/// First occurrence of a raw element's inner text (OpenSong files are
/// simple enough that tag matching beats a full XML parse).
fn xml_text_between(xml: &str, open: &str, close: &str) -> String {
    let start = match xml.find(open) {
        Some(i) => i + open.len(),
        None => return String::new(),
    };
    match xml[start..].find(close) {
        Some(end) => {
            let raw = xml[start..start + end].trim();
            quick_xml::escape::unescape(raw).map_or_else(|_| raw.to_string(), |t| t.into_owned())
        }
        None => String::new(),
    }
}

/// The parts of a song, each written once, and the order they are sung in as
/// positions in that list (see `ContentItem::parts`).
pub type SongText = (Vec<Section>, Vec<usize>);

/// The order is only written down when it is not simply top to bottom.
pub fn song_body((sections, order): SongText) -> serde_json::Value {
    let plain = order.iter().copied().eq(0..sections.len());
    let mut body = serde_json::json!({ "sections": sections });
    if !order.is_empty() && !plain {
        body["order"] = serde_json::json!(order);
    }
    body
}

fn is_chorus(label: &str) -> bool {
    let l = label.to_lowercase();
    l.starts_with("chorus") || l.starts_with("refrain")
}

/// A chorus that is written once, among several verses, is sung after each of
/// them, as hymn books mean it.
fn usual_order(sections: &[Section]) -> Vec<usize> {
    let all: Vec<usize> = (0..sections.len()).collect();
    let verses = |s: &Section| s.label.to_lowercase().starts_with("verse");
    let mut choruses = all.iter().copied().filter(|&i| is_chorus(&sections[i].label));
    let (Some(chorus), None) = (choruses.next(), choruses.next()) else { return all };
    if !sections.iter().enumerate().all(|(i, s)| i == chorus || verses(s)) {
        return all;
    }
    let mut out = Vec::new();
    if chorus == 0 {
        out.push(chorus);
    }
    for i in all.into_iter().filter(|&i| i != chorus) {
        out.extend([i, chorus]);
    }
    out
}

/// The order a song file gives, such as "v1 c v2 c".
fn order_from_tags(tags: &str, sections: &[Section]) -> Vec<usize> {
    let order: Vec<usize> = tags
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .filter_map(|t| {
            let label = prettify_tag(t);
            sections.iter().position(|s| s.label.eq_ignore_ascii_case(&label))
        })
        .collect();
    if order.is_empty() { usual_order(sections) } else { order }
}

/// Read a song as people type it: a blank line starts a new part, "Chorus:",
/// "[Verse 2]" or a line with only a number names it. A chorus typed out
/// again, or only named again, is the same part sung again.
pub fn song_from_text(text: &str) -> SongText {
    // (name, lines); a name without lines points back to an earlier part.
    let mut typed: Vec<(Option<String>, Vec<String>)> = Vec::new();
    let mut open = false;
    for line in text.lines().map(str::trim) {
        let number = line.trim_end_matches(['.', ')']);
        let is_number = !number.is_empty() && number.len() <= 2 && number.bytes().all(|b| b.is_ascii_digit());
        if line.is_empty() {
            open = false;
        } else if let Some(name) = parse_section_header(line).or(is_number.then(|| format!("Verse {number}"))) {
            typed.push((Some(name), Vec::new()));
            open = true;
        } else {
            // A blank line between a new name and its words changes nothing.
            let waiting = typed.last().is_some_and(|(name, lines)| {
                lines.is_empty() && name.as_ref().is_some_and(|n| {
                    !typed[..typed.len() - 1].iter().any(|(o, _)| o.as_ref().is_some_and(|o| o.eq_ignore_ascii_case(n)))
                })
            });
            if !open && !waiting {
                typed.push((None, Vec::new()));
            }
            open = true;
            if let Some((_, lines)) = typed.last_mut() {
                lines.push(line.to_string());
            }
        }
    }

    let mut sections: Vec<Section> = Vec::new();
    let mut order = Vec::new();
    let mut again = false;
    let mut verse = 0;
    for (name, lines) in typed {
        let same_name = |s: &Section| name.as_ref().is_some_and(|n| s.label.eq_ignore_ascii_case(n));
        let known = if lines.is_empty() {
            sections.iter().position(same_name)
        } else {
            sections.iter().position(|s| s.lines == lines && (name.is_none() || same_name(s)))
        };
        if let Some(i) = known {
            order.push(i);
            again = true;
            continue;
        }
        if lines.is_empty() {
            continue;
        }
        let label = name.unwrap_or_else(|| format!("Verse {}", verse + 1));
        if label.to_lowercase().starts_with("verse") {
            verse += 1;
        }
        order.push(sections.len());
        sections.push(Section { label, lines });
    }
    let order = if again { order } else { usual_order(&sections) };
    (sections, order)
}

/// Split raw text into labeled sections on blank lines.
pub fn sections_from_text(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut current_lines: Vec<String> = Vec::new();
    let mut current_label: Option<String> = None;

    let flush = |lines: &mut Vec<String>, label: &mut Option<String>, out: &mut Vec<Section>| {
        let trimmed: Vec<String> = lines
            .iter()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        if !trimmed.is_empty() {
            out.push(Section {
                label: label.take().unwrap_or_default(),
                lines: trimmed,
            });
        }
        lines.clear();
        *label = None;
    };

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            flush(&mut current_lines, &mut current_label, &mut sections);
            continue;
        }
        // Optional explicit headers: "[Verse 1]", "Verse 1", "Chorus:"
        if let Some(label) = parse_section_header(line) {
            flush(&mut current_lines, &mut current_label, &mut sections);
            current_label = Some(label);
            continue;
        }
        current_lines.push(line.to_string());
    }
    flush(&mut current_lines, &mut current_label, &mut sections);

    // Give unlabeled sections sequential labels.
    let mut counter = 0;
    for s in &mut sections {
        if s.label.is_empty() {
            counter += 1;
            s.label = format!("Section {}", counter);
        }
    }
    sections
}

fn parse_section_header(line: &str) -> Option<String> {
    let known = [
        "verse", "chorus", "bridge", "refrain", "intro", "outro", "coda", "pre-chorus",
        "v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8",
    ];
    let cleaned = line
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches(':')
        .trim()
        .to_lowercase();
    if cleaned.is_empty() {
        return None;
    }
    // A header is a short line that starts with a known marker (optionally
    // numbered, e.g. "Verse 2", "chorus 1").
    if cleaned.len() <= 16 {
        for k in known {
            if cleaned == k || cleaned.starts_with(&format!("{} ", k)) {
                return Some(
                    line.trim()
                        .trim_start_matches('[')
                        .trim_end_matches(']')
                        .trim_end_matches(':')
                        .trim()
                        .to_string(),
                );
            }
        }
    }
    None
}

/// Extract paragraph text from a .docx (zip of XML) — word/document.xml,
/// one output paragraph per <w:p>, joining all <w:t> runs.
pub fn extract_docx_text(path: &Path) -> Result<String, ContentError> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    let mut xml = String::new();
    archive
        .by_name("word/document.xml")?
        .read_to_string(&mut xml)?;

    let mut reader = quick_xml::Reader::from_str(&xml);
    reader.config_mut().trim_text(false);

    let mut paragraphs: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_t = false;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e)) => match local_name(e.name().as_ref()).as_str() {
                "p" => current.clear(),
                "t" => in_t = true,
                _ => {}
            },
            Ok(quick_xml::events::Event::Empty(e)) if local_name(e.name().as_ref()) == "br" => {
                current.push('\n');
            }
            Ok(quick_xml::events::Event::Text(e)) => {
                if in_t {
                    if let Ok(decoded) = e.unescape() {
                        current.push_str(&decoded);
                    }
                }
            }
            Ok(quick_xml::events::Event::End(e)) => match local_name(e.name().as_ref()).as_str() {
                "p" => paragraphs.push(current.clone()),
                "t" => in_t = false,
                _ => {}
            },
            Ok(quick_xml::events::Event::Eof) => break,
            Err(err) => return Err(ContentError::Other(format!("docx parse error: {}", err))),
            _ => {}
        }
        buf.clear();
    }

    Ok(paragraphs.join("\n\n"))
}

fn local_name(name: &[u8]) -> String {
    let s = String::from_utf8_lossy(name);
    match s.split_once(':') {
        Some((_, local)) => local.to_string(),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> (Vec<String>, Vec<usize>) {
        let (sections, order) = song_from_text(text);
        (sections.into_iter().map(|s| format!("{}: {}", s.label, s.lines.join("/"))).collect(), order)
    }

    #[test]
    fn songs_as_people_type_them() {
        // Numbers over the verses, the chorus once: sung after every verse.
        let (parts, order) = read("1\na\nb\n\nRefrain\nc\n\n2.\nd\n\n3\ne");
        assert_eq!(parts, ["Verse 1: a/b", "Refrain: c", "Verse 2: d", "Verse 3: e"]);
        assert_eq!(order, [0, 1, 2, 1, 3, 1]);
        // Typed out again, or only named again.
        let again = read("[Verse 1]\na\n\n[Chorus]\nc\n\n[Verse 2]\nb\n\n[Chorus]\nc\n\n[Chorus]\n\n[Bridge]\nd");
        assert_eq!(again.0.len(), 4);
        assert_eq!(again.1, [0, 1, 2, 1, 1, 3]);
        // No names at all, and a blank line after a name.
        assert_eq!(read("a\nb\n\nc"), (vec!["Verse 1: a/b".into(), "Verse 2: c".into()], vec![0, 1]));
        assert_eq!(read("Chorus\n\na").0, ["Chorus: a"]);
        // With a bridge nobody knows the order: leave it as typed.
        assert_eq!(read("[Verse 1]\na\n\n[Chorus]\nb\n\n[Verse 2]\nc\n\n[Bridge]\nd").1, [0, 1, 2, 3]);
        assert!(read("  \n\n").0.is_empty());
    }

    #[test]
    fn song_files_keep_their_order() {
        let xml = "<?xml version=\"1.0\"?><song><title>Praise &amp; Joy</title><author>A</author>\
            <presentation>V1 C V2 C C</presentation><lyrics>[V1]\n.G   D\n one\n[C]\n two\n[V2]\n three</lyrics></song>";
        let item = import_song_xml("x".into(), "t".into(), ItemType::Song, xml, "en", "unknown").unwrap();
        assert_eq!(item.title, "Praise & Joy");
        assert_eq!(item.body["sections"][0]["lines"], serde_json::json!(["one"]), "no chords");
        let sung: Vec<_> = item.parts().into_iter().map(|p| p.label).collect();
        assert_eq!(sung, ["Verse 1", "Chorus", "Verse 2", "Chorus", "Chorus"]);

        let xml = "<song xmlns=\"http://openlyrics.info/namespace/2009/song\"/>";
        assert!(import_song_xml("x".into(), "t".into(), ItemType::Song, xml, "en", "unknown").is_err());
        let xml = "<lyrics><properties><verseOrder>c v1 c</verseOrder></properties><verse name=\"v1\"><lines>a</lines></verse>\
            <verse name=\"c\"><lines>b</lines></verse></lyrics>";
        let item = import_song_xml("x".into(), "t".into(), ItemType::Song, xml, "en", "unknown").unwrap();
        assert_eq!(item.body["order"], serde_json::json!([1, 0, 1]));
    }
}
