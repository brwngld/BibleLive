//! Quotation marks that lost their partner. A speech can run over many
//! verses, and a new paragraph in the middle of it opens the marks again, so
//! a verse on its own can begin with “ and never close it. The stored text
//! keeps every mark; only what is shown leaves them out.

/// The lines without the quotation marks whose partner is not among them.
pub fn without_lone_quotes(lines: &[String]) -> Vec<String> {
    let text: Vec<char> = lines.join("\n").chars().collect();
    let mut lone = vec![false; text.len()];
    for (open, close) in [('“', '”'), ('‘', '’')] {
        // Marks opened again in a new paragraph are all closed by one.
        let mut opened: Vec<usize> = Vec::new();
        for (i, &c) in text.iter().enumerate() {
            let before = i.checked_sub(1).map(|b| text[b]);
            let after = text.get(i + 1);
            if c == open {
                opened.push(i);
            } else if c == close {
                // ’ is an apostrophe too: in "don’t", and maybe after a letter.
                let in_word = close == '’' && after.is_some_and(|a| a.is_alphanumeric());
                let maybe = close == '’' && before.is_some_and(char::is_alphanumeric);
                if in_word {
                    continue;
                }
                if opened.is_empty() && !maybe {
                    lone[i] = true;
                }
                opened.clear();
            }
        }
        opened.into_iter().for_each(|i| lone[i] = true);
    }
    if !lone.contains(&true) {
        return lines.to_vec();
    }
    let kept: String = text.iter().zip(&lone).filter(|(_, l)| !**l).map(|(c, _)| c).collect();
    kept.split('\n').map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(lines: &[&str]) -> Vec<String> {
        without_lone_quotes(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn only_marks_without_a_partner_go() {
        assert_eq!(shown(&["“Na sɛdeɛ Onyankopɔn dɔɔ ewiase nie"]), ["Na sɛdeɛ Onyankopɔn dɔɔ ewiase nie"]);
        assert_eq!(shown(&["Nikodemo bisaa no sɛ, “Ɛbɛyɛ dɛn na yei aba mu?”"]), ["Nikodemo bisaa no sɛ, “Ɛbɛyɛ dɛn na yei aba mu?”"]);
        assert_eq!(shown(&["ɔyɛ Onyame apɛdeɛ.”"]), ["ɔyɛ Onyame apɛdeɛ."]);
        assert_eq!(shown(&["“Yes,” he said, “I go"]), ["“Yes,” he said, I go"]);
        // Several verses together: one end closes both beginnings.
        assert_eq!(shown(&["He said, “One", "“two", "three.”"]), ["He said, “One", "“two", "three.”"]);
        assert_eq!(shown(&["“ ‘One", "two"]), ["One", "two"]);
        assert_eq!(shown(&["“He said, ‘Go.’"]), ["He said, ‘Go.’"]);
        assert_eq!(shown(&["he goes.’”"]), ["he goes."]);
    }

    #[test]
    fn apostrophes_stay() {
        for line in ["Don’t take the disciples’ bread", "‘It isn’t so,’ he said", ""] {
            assert_eq!(shown(&[line]), [line]);
        }
        assert_eq!(shown(&["‘It isn’t so"]), ["It isn’t so"]);
    }

    /// In every verse of every Bible the words stay the same and no “ or ” is
    /// left alone.
    #[test]
    fn every_bible_keeps_its_words() {
        let words = |s: &str| s.chars().filter(|c| !"“”‘’".contains(*c) && !c.is_whitespace()).collect::<String>();
        let mut changed = 0;
        for bible in crate::content::seed::BIBLES {
            let books: serde_json::Value = serde_json::from_str(bible.file.trim_start_matches('\u{feff}')).unwrap();
            for verse in books.as_array().unwrap().iter().flat_map(|b| b["chapters"].as_array().unwrap()).flat_map(|c| c.as_array().unwrap()) {
                let verse = verse.as_str().unwrap();
                let out = shown(&[verse]).remove(0);
                assert_eq!(words(&out), words(verse));
                assert_eq!(out.contains('“'), out.contains('”'), "{out}");
                changed += usize::from(out != verse);
            }
        }
        println!("{changed} verses change");
        assert!(changed > 5000);
    }
}
