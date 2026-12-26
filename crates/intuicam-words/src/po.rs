//! Reading a gettext PO file, and the placeholders in its texts.

/// The translations of a PO file, English and then the other language, in its order. Reads
/// `msgid` and `msgstr` with their continued lines; plurals and contexts are not used here.
#[must_use]
pub fn entries(text: &str) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = Vec::new();
    let mut translated = false;
    for line in text.lines().map(str::trim) {
        let quoted = if let Some(rest) = line.strip_prefix("msgid ") {
            all.push(Default::default());
            translated = false;
            rest
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            translated = true;
            rest
        } else if line.starts_with('"') {
            line
        } else {
            continue;
        };
        if let Some(e) = all.last_mut() {
            let to = if translated { &mut e.1 } else { &mut e.0 };
            to.push_str(&unquoted(quoted));
        }
    }
    // the entry without an English text is the file's header
    all.retain(|(english, other)| !english.is_empty() && !other.is_empty());
    all
}

fn unquoted(s: &str) -> String {
    let s = s.strip_prefix('"').unwrap_or(s);
    let s = s.strip_suffix('"').unwrap_or(s);
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(c) => out.push(c),
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

/// The words around the placeholders of a text, and the placeholders' names, `{}` counted from
/// 0 as [`std::fmt`] does.
#[must_use]
pub fn split(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut words, mut names) = (vec![String::new()], Vec::new());
    let mut next = 0;
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        let Some((name, after)) = after.split_once('}') else {
            break;
        };
        if let Some(w) = words.last_mut() {
            w.push_str(before);
        }
        words.push(String::new());
        if name.is_empty() {
            names.push(next.to_string());
            next += 1;
        } else {
            names.push(name.to_string());
        }
        rest = after;
    }
    if let Some(w) = words.last_mut() {
        w.push_str(rest);
    }
    (words, names)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: GNU gettext manual, "The Format of PO Files": strings are written as in C, a
    // string may go on over several lines, the entry with the empty msgid is the header.
    #[test]
    fn a_po_file_is_read() {
        let po = "msgid \"\"\nmsgstr \"Language: de\\n\"\n\n# note\nmsgid \"\"\n\"one \\\"two\\\"\\n\"\n\"three\"\nmsgstr \"eins\"\n";
        assert_eq!(
            entries(po),
            [("one \"two\"\nthree".to_string(), "eins".to_string())]
        );
    }

    // Reference: std::fmt, "Positional parameters": `{}` counts on its own, whatever stands
    // between with a number or a name.
    #[test]
    fn placeholders_are_counted_as_format_does() {
        let (words, names) = split("a {} b {x}{1}{} c");
        assert_eq!(words, ["a ", " b ", "", "", " c"]);
        assert_eq!(names, ["0", "x", "1", "1"]);
    }

    // Reference: std::fmt, "Positional parameters" and "Named parameters": both languages
    // have to show the same values. `FIT_BENDS` is a verb and moves into the German sentence.
    // GNU gettext manual, "The Format of PO Files": no two entries of a file have the same
    // untranslated string.
    #[test]
    fn german_shows_every_value_and_no_text_stands_twice() {
        let all = entries(crate::GERMAN);
        assert!(all.len() > 800, "{}", all.len());
        let mut seen = std::collections::HashSet::new();
        for (english, german) in &all {
            let names = |t| {
                let mut n = split(t).1;
                n.retain(|n| n != "FIT_BENDS");
                n.sort();
                n.dedup();
                n
            };
            assert_eq!(names(english), names(german), "{english:?}: {german:?}");
            assert!(seen.insert(english), "twice: {english:?}");
        }
    }
}
