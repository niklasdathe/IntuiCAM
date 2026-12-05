//! The limit deviations of `fits.rs` against those printed in DIN EN ISO 286-2:2019-09,
//! Tables 2 to 29, for every class it covers up to 500 mm and grade IT11.
//!
//! The standard is licensed, so its text is not in the repository: convert your copy
//! with `pdftotext -layout DIN_EN_ISO_286-2.pdf iso286-2.txt` and set `ISO_286_2_TEXT`
//! to that file to run this test; without it the test reports that it was skipped.
//!
//! The tables are read by column position. A cell counts only if its upper and lower
//! deviations differ by exactly the grade's standard tolerance (ISO 286-1 Table 1,
//! itself checked against the standard), so a misread cell is dropped, never matched.

use intuicam_tooling::fits::limit_deviations;
use intuicam_tooling::tolerance::it_tolerance;

#[derive(Debug, Clone, Copy)]
struct Tok {
    x: f64,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Num(f64),
    PlusMinus(f64),
    Dash,
    Word,
}

/// Tokens of a line with their centre column (in characters).
fn tokens(line: &str) -> Vec<Tok> {
    let chars: Vec<char> = line
        .chars()
        .map(|c| {
            if matches!(c, '˜' | '™' | '\u{f8e7}') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        let s: String = chars[start..i].iter().collect();
        let x = (start + i - 1) as f64 / 2.0;
        let kind = parse(&s);
        // "−1 050": a thousands group belongs to the number before it
        if let (Kind::Num(v), Some(prev)) = (kind, out.last_mut()) {
            let three = s.len() == 3 && s.chars().all(|c| c.is_ascii_digit());
            let gap = start as f64 - prev.x;
            if three && gap <= 3.5 {
                if let Kind::Num(p) = prev.kind {
                    if p.abs() < 1000.0 && p.fract() == 0.0 {
                        prev.kind = Kind::Num(p.signum() * (p.abs() * 1000.0 + v));
                        prev.x = (prev.x + x) / 2.0;
                        continue;
                    }
                }
            }
        }
        out.push(Tok { x, kind });
    }
    out
}

fn parse(s: &str) -> Kind {
    if s == "–" || s == "—" || s == "-" {
        return Kind::Dash;
    }
    let (pm, rest) = match s.strip_prefix('±') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (sign, rest) = if let Some(r) = rest.strip_prefix('−').or_else(|| rest.strip_prefix('-'))
    {
        (-1.0, r)
    } else if let Some(r) = rest.strip_prefix('+') {
        (1.0, r)
    } else {
        (1.0, rest)
    };
    // footnote letters after a number ("3a", "9a", "10b")
    let digits = rest.trim_end_matches(|c: char| c.is_ascii_lowercase());
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit() || c == ',') {
        return Kind::Word;
    }
    match digits.replace(',', ".").parse::<f64>() {
        Ok(v) if pm => Kind::PlusMinus(v),
        Ok(v) => Kind::Num(sign * v),
        Err(_) => Kind::Word,
    }
}

struct Table {
    letters: Vec<String>,
    /// (letter index, grade, column centre)
    columns: Vec<(usize, u8, f64)>,
    label_limit: f64,
}

/// "Tabelle 9 — Grenzabmaße für Bohrungen (Grundabmaße M und N)" → ["M", "N"]
fn title_letters(line: &str) -> Option<Vec<String>> {
    if !line.contains("Grenzabmaße für") {
        return None;
    }
    let inner = line.split('(').nth(1)?.split(')').next()?;
    let list = inner.split_once(' ')?.1;
    Some(
        list.replace(" und ", ", ")
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
    )
}

/// The grade header: a line of at least three grades 1–18 and no other numbers.
fn header(line: &str, letters: &[String]) -> Option<Table> {
    let toks = tokens(line);
    let nums: Vec<(f64, f64)> = toks
        .iter()
        .filter_map(|t| match t.kind {
            Kind::Num(v) => Some((v, t.x)),
            _ => None,
        })
        .collect();
    if nums.len() < 3
        || nums
            .iter()
            .any(|(v, _)| v.fract() != 0.0 || *v < 1.0 || *v > 18.0)
    {
        return None;
    }
    let mut columns = Vec::new();
    let mut group = 0;
    let mut last = 0.0;
    for &(g, x) in &nums {
        if g <= last {
            group += 1;
        }
        last = g;
        columns.push((group, g as u8, x));
    }
    (group + 1 == letters.len()).then(|| Table {
        letters: letters.to_vec(),
        label_limit: nums[0].1 - 4.0,
        columns,
    })
}

#[derive(Default)]
struct Tally {
    per_letter: std::collections::BTreeMap<String, usize>,
    compared: usize,
    misread: usize,
    uncovered: Vec<String>,
    wrong: Vec<String>,
}

fn check_row(t: &Table, lo: f64, hi: f64, es: &[Tok], ei: &[Tok], tally: &mut Tally) {
    let column = |x: f64| {
        t.columns
            .iter()
            .enumerate()
            .min_by(|a, b| (a.1 .2 - x).abs().total_cmp(&(b.1 .2 - x).abs()))
            .filter(|(_, c)| (c.2 - x).abs() <= 5.0)
            .map(|(i, _)| i)
    };
    let mut up = vec![None; t.columns.len()];
    let mut down = vec![None; t.columns.len()];
    for tok in es {
        if let Some(i) = column(tok.x) {
            match tok.kind {
                Kind::Num(v) => up[i] = Some(v),
                Kind::PlusMinus(v) => {
                    up[i] = Some(v);
                    down[i] = Some(-v);
                }
                _ => {}
            }
        }
    }
    for tok in ei {
        if let (Some(i), Kind::Num(v)) = (column(tok.x), tok.kind) {
            down[i] = Some(v);
        }
    }
    for (i, &(li, grade, _)) in t.columns.iter().enumerate() {
        let (Some(u), Some(d)) = (up[i], down[i]) else {
            continue;
        };
        if grade > 11 {
            continue; // the JS/js tables give IT12 and above in mm
        }
        let it = it_tolerance(grade, hi).unwrap() * 1000.0;
        if ((u - d) - it).abs() > 1e-6 {
            tally.misread += 1;
            continue;
        }
        let letter = &t.letters[li];
        for n in [hi, if lo > 0.0 { (lo + hi) / 2.0 } else { hi / 2.0 }] {
            let Some((l, h)) = limit_deviations(letter, grade, n) else {
                tally.uncovered.push(format!("{letter}{grade} at {n}"));
                continue;
            };
            tally.compared += 1;
            *tally.per_letter.entry(letter.clone()).or_default() += 1;
            let (l, h) = (l * 1000.0, h * 1000.0);
            if (l - d).abs() > 1e-6 || (h - u).abs() > 1e-6 {
                tally.wrong.push(format!(
                    "{letter}{grade} at {n} mm: ours {l:+}/{h:+} µm, ISO 286-2 {d:+}/{u:+}"
                ));
            }
        }
    }
}

const COVERED: [&str; 34] = [
    "A", "B", "C", "D", "E", "F", "G", "H", "JS", "K", "M", "N", "P", "R", "S", "T", "U", "a", "b",
    "c", "d", "e", "f", "g", "h", "js", "k", "m", "n", "p", "r", "s", "t", "u",
];

#[test]
fn limit_deviations_match_iso_286_2() {
    let Ok(path) = std::env::var("ISO_286_2_TEXT") else {
        eprintln!(
            "skipped: set ISO_286_2_TEXT to the text of DIN EN ISO 286-2 (pdftotext -layout)"
        );
        return;
    };
    let text = std::fs::read_to_string(path).expect("ISO 286-2 text");
    let mut tally = Tally::default();
    let mut letters: Option<Vec<String>> = None;
    let mut table: Option<Table> = None;
    let mut pending: Vec<Tok> = Vec::new();
    // a row's size and upper deviations, and lower deviations printed on its label line
    let mut awaiting: Option<(f64, f64, Vec<Tok>, Vec<Tok>)> = None;
    for line in text.lines() {
        if line.contains("Tabelle") && line.contains('—') {
            letters = title_letters(line);
            table = None;
            awaiting = None;
            pending.clear();
            continue;
        }
        let Some(ls) = &letters else { continue };
        if !ls.iter().all(|l| COVERED.contains(&l.as_str())) {
            // check only tables whose letters are all covered (no J, j, CD, …)
            if !ls.iter().any(|l| COVERED.contains(&l.as_str())) {
                continue;
            }
        }
        let Some(t) = &table else {
            table = header(line, ls);
            continue;
        };
        let toks = tokens(line);
        if toks
            .iter()
            .any(|k| k.kind == Kind::Word && k.x > t.label_limit)
        {
            continue; // text: footnotes, page headers
        }
        let (label, values): (Vec<Tok>, Vec<Tok>) =
            toks.into_iter().partition(|k| k.x < t.label_limit);
        let nums: Vec<f64> = label
            .iter()
            .filter_map(|k| match k.kind {
                Kind::Num(v) => Some(v),
                Kind::Dash => Some(0.0),
                _ => None,
            })
            .collect();
        if nums.len() == 2 && label.iter().all(|k| k.kind != Kind::Word) {
            let (lo, hi) = (nums[0], nums[1]);
            if hi > 500.0 {
                letters = None; // the rest of the table is beyond the transcribed sizes
                continue;
            }
            if values.iter().all(|k| matches!(k.kind, Kind::PlusMinus(_))) && !values.is_empty() {
                // js/JS: one line of ± values
                check_row(t, lo, hi, &values, &[], &mut tally);
                pending.clear();
            } else {
                // upper deviations above, lower below; some tables stagger a few lower
                // deviations onto the label line
                awaiting = Some((lo, hi, std::mem::take(&mut pending), values));
            }
        } else if !values.is_empty() && label.is_empty() {
            if let Some((lo, hi, es, mut ei)) = awaiting.take() {
                ei.extend(values);
                check_row(t, lo, hi, &es, &ei, &mut tally);
            } else {
                pending = values;
            }
        }
    }
    let uncovered: Vec<&String> = tally
        .uncovered
        .iter()
        .filter(|s| {
            COVERED.iter().any(|c| {
                s.starts_with(c) && s[c.len()..].starts_with(|ch: char| ch.is_ascii_digit())
            })
        })
        .collect();
    eprintln!(
        "compared {} values, {} cells dropped as misread; {} covered classes ISO 286-2 lists but we do not give: {:?}",
        tally.compared,
        tally.misread,
        uncovered.len(),
        &uncovered[..uncovered.len().min(20)]
    );
    eprintln!("per letter: {:?}", tally.per_letter);
    // every covered letter is compared
    for l in COVERED {
        assert!(
            tally.per_letter.get(l).is_some_and(|n| *n >= 10),
            "{l} hardly compared"
        );
    }
    assert!(
        tally.wrong.is_empty(),
        "{} differ:\n{}",
        tally.wrong.len(),
        tally.wrong.join("\n")
    );
    assert!(
        tally.compared > 2000,
        "only {} values compared",
        tally.compared
    );
}
