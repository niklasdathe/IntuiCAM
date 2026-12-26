//! The sentences IntuiCAM writes, in the language of the screen (#589).
//!
//! IntuiCAM's findings, errors and names are English: they go into program headers, job
//! files and logs, which have to stay the same whoever reads them. An app that shows them in
//! another language passes the finished sentence through [`Language::say`]. The German stands
//! in a gettext PO file, `po/de.po`, one entry for each text in the source, its placeholders
//! bare. A sentence is recognised by the words between its values; the values are looked up in
//! turn, because many of them are words or whole sentences themselves.
//!
//! What has no entry (a tool's name, a file's name, G-code) stays as it is. The test `sources`
//! fails for a text in the source without German.

#![forbid(unsafe_code)]

pub mod po;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

/// The German texts.
pub const GERMAN: &str = include_str!("../po/de.po");

/// A language IntuiCAM's sentences can be shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Language {
    /// English, as IntuiCAM writes them.
    #[default]
    English,
    /// German.
    German,
}

/// Sentences kept once translated: a screen asks for the same ones with every frame.
const KEPT: usize = 4096;

impl Language {
    /// Its code (ISO 639-1).
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::German => "de",
        }
    }

    /// A text IntuiCAM wrote, in this language.
    #[must_use]
    pub fn say(self, text: &str) -> Cow<'_, str> {
        thread_local! {
            static SAID: RefCell<HashMap<String, String>> = RefCell::default();
        }
        if self == Language::English || !text.contains(char::is_alphabetic) {
            return Cow::Borrowed(text);
        }
        SAID.with_borrow_mut(|said| {
            if let Some(german) = said.get(text) {
                return Cow::Owned(german.clone());
            }
            let german = Reader::default().best(text, 0).german;
            if said.len() >= KEPT {
                said.clear();
            }
            said.insert(text.to_string(), german.clone());
            Cow::Owned(german)
        })
    }
}

/// A piece of a German text.
enum Piece {
    Words(String),
    /// The value with this number in the English text.
    Value(usize),
}

/// One text of the PO file.
struct Entry {
    /// The English words before, between and after the values.
    words: Vec<String>,
    /// For each value the first one of the same name.
    same: Vec<usize>,
    german: Vec<Piece>,
    /// Letters of the English words: how much of a sentence the entry explains.
    letters: usize,
    /// Whether the entry only joins its values, as "{} and {}" does.
    joins: bool,
}

impl Entry {
    fn new(english: &str, german: &str) -> Self {
        let (words, names) = po::split(english);
        let same = names
            .iter()
            .map(|n| names.iter().position(|m| m == n).unwrap_or_default())
            .collect();
        let (texts, values) = po::split(german);
        let mut german = Vec::new();
        for (i, text) in texts.into_iter().enumerate() {
            german.push(Piece::Words(text));
            if let Some(at) = values
                .get(i)
                .and_then(|v| names.iter().position(|n| n == v))
            {
                german.push(Piece::Value(at));
            }
        }
        let in_words = words.iter().flat_map(|w| w.chars());
        Self {
            joins: names.len() > 1 && in_words.filter(|c| c.is_alphabetic()).count() <= 3,
            letters: words.iter().map(|w| w.chars().count()).sum(),
            words,
            same,
            german,
        }
    }
}

fn entries() -> &'static [Entry] {
    static ALL: OnceLock<Vec<Entry>> = OnceLock::new();
    ALL.get_or_init(|| {
        po::entries(GERMAN)
            .iter()
            .map(|(english, german)| Entry::new(english, german))
            .collect()
    })
}

/// The first words of the entries that go on with a sentence: they start with a space or a mark.
fn endings() -> &'static BTreeSet<&'static str> {
    static ALL: OnceLock<BTreeSet<&str>> = OnceLock::new();
    ALL.get_or_init(|| {
        let first = entries().iter().map(|e| e.words[0].as_str());
        first
            .filter(|w| w.len() > 2 && w.starts_with([' ', ';', ',', '.']))
            .collect()
    })
}

/// A text in German, and how many of its letters were recognised.
#[derive(Clone)]
struct Reading {
    letters: usize,
    /// How many entries that took.
    entries: usize,
    german: String,
}

impl Reading {
    /// Whether it says more than `other`, or as much with fewer entries: "bore groove" is one
    /// thing and not a bore and a groove.
    fn beats(&self, other: &Self) -> bool {
        self.letters > other.letters
            || (self.letters == other.letters && self.entries < other.entries)
    }
}

/// Whether there is a word in small letters in it, which a designation such as "T4" or "SCLCR"
/// does not have.
fn has_plain_words(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .any(|w| w.chars().count() > 2 && w.chars().all(char::is_lowercase))
}

/// Looks up a sentence and the values in it, every part once.
#[derive(Default)]
struct Reader<'t> {
    known: HashMap<&'t str, Reading>,
}

/// Values inside values: a finding with a surface in it that names a side.
const DEPTH: usize = 8;

impl<'t> Reader<'t> {
    /// The reading that recognises most of `text`.
    fn best(&mut self, text: &'t str, depth: usize) -> Reading {
        let mut best = Reading {
            letters: 0,
            entries: 0,
            german: text.to_string(),
        };
        if depth > DEPTH || !text.contains(char::is_alphabetic) {
            return best;
        }
        if let Some(known) = self.known.get(text) {
            return known.clone();
        }
        for e in entries() {
            let first = e.words[0].as_str();
            let Some(rest) = text.strip_prefix(first) else {
                continue;
            };
            if e.words.len() == 1 {
                let read = self.put_together(e, &[], depth);
                if rest.is_empty() && read.beats(&best) {
                    best = read;
                }
                continue;
            }
            if !rest.ends_with(e.words.last().map_or("", String::as_str)) {
                continue;
            }
            self.values(e, rest, &mut Vec::new(), depth, &mut best);
        }
        // a clause added at the end, such as "; {} new edge(s) broken by {} mm"
        for first in endings() {
            for (at, _) in text.match_indices(first).filter(|(at, _)| *at > 0) {
                let (front, end) = (&text[..at], &text[at..]);
                let (a, b) = (self.best(front, depth + 1), self.best(end, depth + 1));
                let both = Reading {
                    letters: a.letters + b.letters,
                    entries: a.entries + b.entries,
                    german: a.german + &b.german,
                };
                if b.letters > 0 && both.beats(&best) {
                    best = both;
                }
            }
        }
        self.known.insert(text, best.clone());
        best
    }

    /// Tries every way to divide `rest` into the values and words of `e` that are left.
    fn values(
        &mut self,
        e: &Entry,
        rest: &'t str,
        found: &mut Vec<&'t str>,
        depth: usize,
        best: &mut Reading,
    ) {
        let n = found.len();
        let words = e.words[n + 1].as_str();
        let mut take = |me: &mut Self, value: &'t str, after: &'t str| {
            if e.same[n] < n && found[e.same[n]] != value {
                return;
            }
            found.push(value);
            if n + 2 == e.words.len() {
                // "right, facing and chamfering" is a tool's name: no "und" between English words
                let foreign =
                    |v: &&'t str| has_plain_words(v) && me.best(v, depth + 1).letters == 0;
                if !(e.joins && found.iter().any(foreign)) {
                    let r = me.put_together(e, found, depth);
                    if r.beats(best) {
                        *best = r;
                    }
                }
            } else {
                me.values(e, after, found, depth, best);
            }
            found.pop();
        };
        if n + 2 == e.words.len() {
            if let Some(value) = rest.strip_suffix(words) {
                take(self, value, "");
            }
        } else if words.is_empty() {
            // two values side by side: the first may end anywhere
            let ends = rest.char_indices().map(|(at, _)| at).chain([rest.len()]);
            for at in ends {
                take(self, &rest[..at], &rest[at..]);
            }
        } else {
            for (at, _) in rest.match_indices(words) {
                take(self, &rest[..at], &rest[at + words.len()..]);
            }
        }
    }

    fn put_together(&mut self, e: &Entry, values: &[&'t str], depth: usize) -> Reading {
        let read: Vec<Reading> = values.iter().map(|v| self.best(v, depth + 1)).collect();
        let german = e
            .german
            .iter()
            .map(|p| match p {
                Piece::Words(w) => w.as_str(),
                Piece::Value(i) => read[*i].german.as_str(),
            })
            .collect();
        Reading {
            letters: e.letters + read.iter().map(|r| r.letters).sum::<usize>(),
            entries: 1 + read.iter().map(|r| r.entries).sum::<usize>(),
            german,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: none outside; the wording is ours. The English sentences are findings
    // IntuiCAM writes (plan.rs, centre.rs, limits.rs).
    #[test]
    fn a_sentence_is_said_in_german_with_its_values() {
        let de = |s| Language::German.say(s).into_owned();
        assert_eq!(
            de("no internal grooving blade fits the 3.00 mm groove at z -21.00"),
            "keine innere Stechklinge passt in den 3.00 mm breiten Einstich bei z -21.00"
        );
        assert_eq!(
            de("tailstock centre: a bore opens in the front face, where the centre hole would go; the part is planned in the chuck only"),
            "Reitstockspitze: an der Stirnfläche öffnet sich eine Bohrung, wo das Zentrierloch hin müsste; das Teil ist nur im Futter geplant"
        );
        assert_eq!(
            de("tailstock comes within 0.420 mm of T3 (min 1.000 mm)"),
            "Reitstock: nur 0.420 mm Abstand (mindestens 1.000 mm), und zwar gegen T3"
        );
        assert_eq!(
            de("Carbon steel C45 (1.0503), normalized"),
            "Stahl C45 (1.0503), normalgeglüht"
        );
        assert_eq!(
            de("bar stop: the program begins with pulling the bar out to the stop (T9 in station 5), 69.0 mm out of the jaws; station 5 then changes to T2 by hand"),
            "Stangenanschlag: Das Programm beginnt damit, die Stange bis zum Anschlag zu ziehen (T9 in Station 5), 69.0 mm aus den Backen; Station 5 wird danach von Hand auf T2 gewechselt"
        );
        assert_eq!(de("SCLCR1212-06"), "SCLCR1212-06");
        // a tool's name is not said in half German
        let tool = "T4 SSSCR1215H09 right, facing and chamfering";
        assert_eq!(de(tool), tool);
        let s = "no part loaded";
        assert_eq!(Language::English.say(s), s);
    }

    // Regression test without an outside reference: no entry is taken for another one, so a
    // sentence with plain numbers for values gives that entry's German with the same numbers.
    #[test]
    fn every_entry_is_recognised_as_itself() {
        let mut wrong = String::new();
        for (english, german) in po::entries(GERMAN) {
            let (words, names) = po::split(&english);
            let (texts, values) = po::split(&german);
            let number = |name: &String| {
                let at = names.iter().position(|n| n == name).unwrap_or_default();
                format!("{}.5", 10 + at)
            };
            let fill = |words: &[String], names: &[String]| {
                let mut out = words[0].clone();
                for (name, after) in names.iter().zip(&words[1..]) {
                    out += &(number(name) + after);
                }
                out
            };
            let (asked, expected) = (fill(&words, &names), fill(&texts, &values));
            let said = Language::German.say(&asked);
            if said != expected {
                wrong += &format!("{asked}\n  {said}\n  {expected}\n");
            }
        }
        assert!(wrong.is_empty(), "\n{wrong}");
    }
}
