//! Every text of the sources below has its German, and no German is left without its text.

use std::collections::BTreeSet;
use std::path::Path;

use intuicam_words::{po, GERMAN};

/// The files whose texts an app shows. Not among them: what only the command line, IntuiCAM's
/// own window or a program's comments say.
const SOURCES: &[&str] = &[
    "intuicam-analysis/src/edges.rs",
    "intuicam-analysis/src/exact.rs",
    "intuicam-analysis/src/features.rs",
    "intuicam-analysis/src/lib.rs",
    "intuicam-analysis/src/setup.rs",
    "intuicam-analysis/src/stock.rs",
    "intuicam-cam/src/back.rs",
    "intuicam-cam/src/centre.rs",
    "intuicam-cam/src/dimension.rs",
    "intuicam-cam/src/fit.rs",
    "intuicam-cam/src/multi_setup.rs",
    "intuicam-cam/src/neighbours.rs",
    "intuicam-cam/src/overrides.rs",
    "intuicam-cam/src/plan.rs",
    "intuicam-cam/src/slender.rs",
    "intuicam-cam/src/stations.rs",
    "intuicam-cam/src/thread.rs",
    "intuicam-geom/src/exact.rs",
    "intuicam-io/src/lib.rs",
    "intuicam-io/src/step.rs",
    "intuicam-nc/src/check.rs",
    "intuicam-nc/src/closed_loop.rs",
    "intuicam-nc/src/limits.rs",
    "intuicam-nc/src/playback.rs",
    "intuicam-nc/src/read.rs",
    "intuicam-nc/src/spindle.rs",
    "intuicam-project/src/gdt.rs",
    "intuicam-project/src/hollow.rs",
    "intuicam-project/src/lib.rs",
    "intuicam-project/src/rework.rs",
    "intuicam-project/src/scan.rs",
    "intuicam-project/src/scan_part.rs",
    "intuicam-project/src/scan_stops.rs",
    "intuicam-project/src/tool_setting.rs",
    "intuicam-project/src/touch_setter.rs",
    "intuicam-report/src/layout.rs",
    "intuicam-report/src/lib.rs",
    "intuicam-tooling/src/assembly.rs",
    "intuicam-tooling/src/material.rs",
    "intuicam-tooling/src/slenderness.rs",
    "intuicam-tooling/src/tailstock.rs",
    "intuicam-tooling/src/thread.rs",
    "intuicam-view/src/lathe.rs",
];

/// Calls whose text nobody reads on a screen.
const NOT_SHOWN: [&str; 8] = [
    "expect(",
    "panic!(",
    "unreachable!(",
    "assert!(",
    "contains(",
    "starts_with(",
    "ends_with(",
    "expect_err(",
];

/// The string literals of Rust source with the code in front of each (The Rust Reference,
/// "Tokens"), up to its unit tests.
fn literals(code: &str) -> Vec<(String, String)> {
    let code = code
        .split_once("#[cfg(test)]\nmod ")
        .map_or(code, |(shipped, _)| shipped);
    let c: Vec<char> = code.chars().collect();
    let (mut all, mut i, mut before) = (Vec::new(), 0, String::new());
    while i < c.len() {
        match c[i] {
            '/' if c.get(i + 1) == Some(&'/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            // a character, not a lifetime
            '\'' if c.get(i + 1) == Some(&'\\') || c.get(i + 2) == Some(&'\'') => {
                i += if c[i + 1] == '\\' { 3 } else { 2 };
                while c[i] != '\'' {
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                let mut text = String::new();
                i += 1;
                while c[i] != '"' {
                    if c[i] != '\\' {
                        text.push(c[i]);
                        i += 1;
                        continue;
                    }
                    i += 2;
                    match c[i - 1] {
                        '\n' => {
                            while c[i].is_whitespace() {
                                i += 1;
                            }
                        }
                        'n' => text.push('\n'),
                        'u' => {
                            let hex: String =
                                c[i + 1..].iter().take_while(|c| **c != '}').collect();
                            i += hex.len() + 2;
                            text.extend(
                                u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32),
                            );
                        }
                        other => text.push(other),
                    }
                }
                i += 1;
                all.push((std::mem::take(&mut before), text));
            }
            other => {
                before.push(other);
                i += 1;
            }
        }
    }
    all
}

/// A `format!` text with its placeholders bare, as it stands in the PO file.
fn bare(text: &str) -> String {
    let mut out = String::new();
    for (i, part) in text.split('{').enumerate() {
        match part.split_once('}') {
            Some((name, rest)) if i > 0 => {
                let name = name.split(':').next().unwrap_or_default();
                out.push_str(&format!("{{{name}}}{rest}"));
            }
            _ => out.push_str(part),
        }
    }
    out
}

/// Words with a space: names and keys have none.
fn is_text(text: &str) -> bool {
    let words = po::split(text).0.concat();
    let letters = |w: &[u8]| w.iter().all(u8::is_ascii_lowercase);
    text.contains(' ') && !text.contains('\n') && words.as_bytes().windows(2).any(letters)
}

// Reference: The Rust Reference, "Tokens" (comments, character and string literals) for reading
// the sources; std::fmt for the placeholders. That each text needs German is our own rule.
#[test]
fn every_text_has_its_german() {
    let german: BTreeSet<String> = po::entries(GERMAN).into_iter().map(|e| e.0).collect();
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let (mut missing, mut used) = (Vec::new(), BTreeSet::new());
    for file in SOURCES {
        let code = std::fs::read_to_string(crates.join(file)).expect(file);
        for (before, text) in literals(&code) {
            let text = bare(&text);
            if NOT_SHOWN.iter().any(|c| before.trim_end().ends_with(c)) {
                continue;
            }
            if is_text(&text) && !german.contains(&text) {
                missing.push(format!("{file}: {text:?}"));
            }
            used.insert(text);
        }
    }
    assert!(
        missing.is_empty(),
        "add the German to crates/intuicam-words/po/de.po:\n{}",
        missing.join("\n")
    );
    let own = GERMAN.split("# texts put together from others").next();
    let left: Vec<_> = po::entries(own.unwrap_or_default())
        .into_iter()
        .map(|(english, _)| english)
        .filter(|t| t.contains(' ') && !used.contains(t))
        .collect();
    assert!(left.is_empty(), "no longer in the sources: {left:#?}");
}
