//! The sheet, its title block and the lines.
//!
//! References, read as the publisher's previews on cdn.standards.iteh.ai:
//! - ISO 5457:1999 Tables 1 and 2, §4.1 to §4.4, with Amd 1:2010 (A4 lying),
//! - ISO 7200:2004 Tables 1 to 3 and clause 4,
//! - ISO 128-2:2022 §5.1, §6.1, §6.2.1 and Table 4,
//! - ISO 5455:1979 §5.1,
//! - ISO 5456-2:1996 Figure 4.

use intuicam_drawing::line::{LineGroup, LineType, Stroke, MIN_SPACING, WIDTHS};
use intuicam_drawing::sheet::{Scale, SheetSize};
use intuicam_drawing::title_block::{Issue, Notes, TitleBlock, WIDTH};
use intuicam_drawing::{text_width, Drawing, Element, Point, Role, Shape};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn of(d: &Drawing, role: Role) -> Vec<&Element> {
    d.elements.iter().filter(|e| e.role == role).collect()
}

fn lines(elements: &[&Element]) -> Vec<(Point, Point)> {
    elements
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Line { a, b } => Some((a, b)),
            _ => None,
        })
        .collect()
}

fn texts(d: &Drawing, role: Role) -> Vec<(String, Point, f64)> {
    of(d, role)
        .iter()
        .filter_map(|e| match &e.shape {
            Shape::Text {
                at, height, text, ..
            } => Some((text.clone(), *at, *height)),
            _ => None,
        })
        .collect()
}

// Reference: ISO 5457:1999 Table 1 (trimmed sheet a1 × b1, drawing space a2 × b2), §4.2
// (margins 20 and 10 mm, frame 0,7 mm); Amd 1:2010 for A4 lying.
#[test]
fn sheets_and_frames_have_the_sizes_of_iso_5457() {
    let table = [
        (SheetSize::A4, (210.0, 297.0), (180.0, 277.0)),
        (SheetSize::A4Landscape, (297.0, 210.0), (267.0, 190.0)),
        (SheetSize::A3, (420.0, 297.0), (390.0, 277.0)),
        (SheetSize::A2, (594.0, 420.0), (564.0, 400.0)),
        (SheetSize::A1, (841.0, 594.0), (811.0, 574.0)),
        (SheetSize::A0, (1189.0, 841.0), (1159.0, 821.0)),
    ];
    assert_eq!(table.len(), SheetSize::ALL.len());
    for (size, trimmed, space) in table {
        assert_eq!(size.trimmed(), trimmed);
        let d = size.blank();
        let frame = of(&d, Role::Frame);
        assert!(frame.iter().all(|e| close(e.stroke.width, 0.7)));
        let ends: Vec<Point> = lines(&frame).iter().flat_map(|l| [l.0, l.1]).collect();
        let min = |f: fn(&Point) -> f64| ends.iter().map(f).fold(f64::MAX, f64::min);
        let max = |f: fn(&Point) -> f64| ends.iter().map(f).fold(f64::MIN, f64::max);
        let (x0, x1) = (min(|p| p.0), max(|p| p.0));
        let (y0, y1) = (min(|p| p.1), max(|p| p.1));
        assert!(
            close(x1 - x0, space.0) && close(y1 - y0, space.1),
            "{size:?}"
        );
        assert!(close(x0, 20.0) && close(y0, 10.0), "{size:?}");
    }
}

// Reference: ISO 5457:1999 Table 2 (24, 16, 12, 8, 6 fields on the long side, 16, 12, 8, 6, 4
// on the short one) and §4.4: 50 mm from the centring marks, letters from the top without I
// and O, numbers from the left, 3,5 mm high, lines 0,35 mm, on A4 at the top and right only.
#[test]
fn the_grid_reference_is_that_of_iso_5457() {
    let table = [
        (SheetSize::A4, 4, "ABCDEF", 1),
        (SheetSize::A4Landscape, 6, "ABCD", 1),
        (SheetSize::A3, 8, "ABCDEF", 2),
        (SheetSize::A2, 12, "ABCDEFGH", 2),
        (SheetSize::A1, 16, "ABCDEFGHJKLM", 2),
        (SheetSize::A0, 24, "ABCDEFGHJKLMNPQR", 2),
    ];
    for (size, across, letters, sides) in table {
        let d = size.blank();
        let g = of(&d, Role::GridReference);
        let drawn = texts(&d, Role::GridReference);
        assert!(drawn.iter().all(|t| close(t.2, 3.5)));
        for n in 1..=across {
            let at: Vec<_> = drawn.iter().filter(|t| t.0 == n.to_string()).collect();
            assert_eq!(at.len(), sides, "{size:?} {n}");
        }
        assert!(!drawn.iter().any(|t| t.0 == (across + 1).to_string()));
        let (w, h) = size.trimmed();
        let mut right: Vec<_> = drawn
            .iter()
            .filter(|t| t.1 .0 > w - 10.0 && t.0.chars().all(char::is_alphabetic))
            .collect();
        right.sort_by(|a, b| b.1 .1.total_cmp(&a.1 .1));
        let read: String = right.iter().map(|t| t.0.as_str()).collect();
        assert_eq!(read, letters, "{size:?}");
        // the divisions, 50 mm from the middle
        let ruled = g.iter().filter(|e| !matches!(e.shape, Shape::Text { .. }));
        assert!(ruled.clone().all(|e| close(e.stroke.width, 0.35)));
        let short = lines(&ruled.copied().collect::<Vec<_>>())
            .into_iter()
            .filter(|(a, b)| close((b.0 - a.0).hypot(b.1 - a.1), 5.0));
        let mut divisions = 0;
        for (a, b) in short {
            let from_middle = if close(a.0, b.0) {
                a.0 - 0.5 * w
            } else {
                a.1 - 0.5 * h
            };
            let corner = close(a.1, h - 10.0) && close(a.0, 20.0)
                || close(a.1, 10.0) && close(a.0, w - 10.0);
            if sides == 1 && corner {
                continue; // the ends of the border on A4
            }
            assert!(close(from_middle.rem_euclid(50.0) % 50.0, 0.0), "{a:?}");
            divisions += 1;
        }
        // the middle ones are the centring marks
        assert_eq!(divisions, sides * (across - 2 + letters.len() - 2));
    }
}

// Reference: ISO 5457:1999 §4.3: at the ends of both axes of the trimmed sheet, 0,7 mm wide,
// from its edge to 10 mm past the frame, a recommendation. On A4 the title block (§4.1) is where
// the lowest one would end, so that one stops at the frame.
#[test]
fn centring_marks_reach_into_the_drawing_space() {
    for size in SheetSize::ALL {
        let d = size.blank();
        let (w, h) = size.trimmed();
        let marks = of(&d, Role::CentringMark);
        assert!(marks.iter().all(|e| close(e.stroke.width, 0.7)));
        let l = lines(&marks);
        let a4 = size.designation() == "A4";
        for want in [
            ((0.0, h / 2.0), (30.0, h / 2.0)),
            ((w, h / 2.0), (w - 20.0, h / 2.0)),
            ((w / 2.0, 0.0), (w / 2.0, if a4 { 10.0 } else { 20.0 })),
            ((w / 2.0, h), (w / 2.0, h - 20.0)),
        ] {
            assert!(l.contains(&want), "{size:?} {want:?}: {l:?}");
        }
        assert_eq!(l.len(), 4);
    }
}

// Reference: ISO 128-2:2022 §5.1 (width series √2, wide to narrow 2:1) and §6.1 (0,7 mm).
#[test]
fn line_widths_are_from_the_series() {
    assert_eq!(WIDTHS, [0.13, 0.18, 0.25, 0.35, 0.5, 0.7, 1.0, 1.4, 2.0]);
    for w in WIDTHS.windows(2) {
        assert!((w[1] / w[0] - 2f64.sqrt()).abs() < 0.04, "{w:?}");
    }
    for g in [LineGroup::W05, LineGroup::W07] {
        assert!(WIDTHS.contains(&g.wide) && WIDTHS.contains(&g.narrow));
        assert!(close(g.wide, 2.0 * g.narrow));
    }
    assert!(close(MIN_SPACING, 0.7));
}

// Reference: ISO 128-2:2022 Table 4: gap 3 d, dot no longer than d, dash 12 d, long dash about
// 24 d; §6.2.1: lines meet at a dash. That a dash may be a fifth off on a line of some length
// is ours; the table says "should".
#[test]
fn dashes_have_the_lengths_of_iso_128_2() {
    let d = 0.25;
    for (kind, dash, between) in [
        (LineType::Dashed, 12.0, vec![3.0]),
        (LineType::LongDashedDotted, 24.0, vec![3.0, 1.0, 3.0]),
    ] {
        let s = Stroke { kind, width: d };
        for tenth in 1..3000 {
            let length = 0.1 * f64::from(tenth);
            let list = s.dashes(length);
            if list.is_empty() {
                assert!(length < 2.0 * dash * d + 3.0 * d * 3.0, "{length}");
                continue;
            }
            assert!(list[1..]
                .iter()
                .zip(&between)
                .all(|(a, b)| close(*a, b * d)));
            // a whole number of periods and one more dash
            let period: f64 = list.iter().sum();
            let n = (length - list[0]) / period;
            assert!((n - n.round()).abs() < 1e-6 && n > 0.5, "{length}: {n}");
            if length > 5.0 * period {
                assert!(
                    (list[0] / (dash * d) - 1.0).abs() < 0.2,
                    "{length}: {list:?}"
                );
            }
        }
    }
    assert!(LineGroup::W05.outline().dashes(100.0).is_empty());
}

// Reference: ISO 5455:1979 §5.1: the recommended scales.
#[test]
fn scales_are_those_of_iso_5455() {
    let all: Vec<String> = Scale::RECOMMENDED.iter().map(ToString::to_string).collect();
    assert_eq!(
        all.join(" "),
        "50:1 20:1 10:1 5:1 2:1 1:1 1:2 1:5 1:10 1:20 1:50 1:100 1:200 1:500 1:1000 1:2000 \
         1:5000 1:10000"
    );
    // 60 × 30 mm in 130 × 188 mm: 2:1 takes 120, 5:1 would take 300
    let s = Scale::largest(60.0, 30.0, (130.0, 188.0)).unwrap();
    assert_eq!(s.to_string(), "2:1");
    assert_eq!(Scale::largest(1e7, 1.0, (100.0, 100.0)), None);
}

fn filled() -> (TitleBlock, Notes) {
    let t = TitleBlock {
        owner: "Example workshop".into(),
        number: "0123456789ABCDEF".into(),
        revision: "AB".into(),
        issued: "2026-12-26".into(),
        sheet: "1".into(),
        sheets: "1".into(),
        language: "en".into(),
        title: "Collar shaft for a sensor".into(),
        supplementary: ["Drawn from the model".into(), String::new()],
        department: "Workshop".into(),
        technical_reference: "Technical reference".into(),
        approved_by: "Approval person 1234".into(),
        creator: "Creator of the sheet".into(),
        document_type: "Part drawing".into(),
        status: "Released".into(),
    };
    let n = Notes {
        material: "11SMn30+C (1.0715)".into(),
        general_tolerances: "ISO 2768-mK".into(),
        edges: "ISO 13715".into(),
    };
    (t, n)
}

// Reference: ISO 7200:2004 Tables 1 to 3: names, obligation, recommended number of characters.
#[test]
fn the_title_block_knows_the_fields_of_iso_7200() {
    let (t, _) = filled();
    assert_eq!(t.issues(), []);
    let empty = TitleBlock::default();
    let mandatory = [
        "Legal owner",
        "Identification number",
        "Date of issue",
        "Sheet number",
        "Title",
        "Approval person",
        "Creator",
        "Document type",
    ];
    assert_eq!(empty.issues(), mandatory.map(Issue::Missing));
    let most: Vec<_> = t.fields().iter().filter_map(|f| f.3).collect();
    assert_eq!(
        most,
        [16, 2, 10, 4, 4, 4, 25, 25, 25, 10, 20, 20, 20, 30, 20]
    );

    let long = TitleBlock {
        number: "0123456789ABCDEFG".into(),
        title: "Welle ☃".into(),
        ..t
    };
    assert_eq!(
        long.issues(),
        [
            Issue::TooLong("Identification number", 16),
            Issue::NotLettered("Title", "☃".into())
        ]
    );
}

// Reference: ISO 5457:1999 §4.1 (lower right corner of the drawing space), ISO 7200:2004
// clause 4 (scale, projection symbol and general tolerances outside the title block). Values
// of the recommended length are not cut; no text leaves its field.
#[test]
fn the_title_block_is_in_its_corner_and_nothing_is_cut() {
    let (t, n) = filled();
    for size in SheetSize::ALL {
        let mut d = size.blank();
        d.title_block(&t, &n, Scale::new(2, 1));
        let (_, (right, _)) = size.drawing_space();
        let block = of(&d, Role::TitleBlock);
        let thick = block.iter().filter(|e| close(e.stroke.width, 0.7));
        let border = lines(&thick.copied().collect::<Vec<_>>());
        let top = border.iter().map(|l| l.0 .1).fold(0.0, f64::max);
        let left = border.iter().map(|l| l.0 .0).fold(f64::MAX, f64::min);
        assert!(close(left, right - WIDTH) && close(WIDTH, 180.0));
        assert!(border
            .iter()
            .any(|l| close(l.0 .0, right) && close(l.0 .1, 10.0)));

        let all = texts(&d, Role::TitleBlock);
        for want in [
            &t.owner,
            &t.number,
            &t.revision,
            &t.issued,
            &t.title,
            &t.language,
            &t.supplementary[0],
            &t.department,
            &t.technical_reference,
            &t.approved_by,
            &t.creator,
            &t.document_type,
            &t.status,
            "1/1",
        ] {
            let at = all.iter().find(|x| x.0 == *want);
            let at = at.unwrap_or_else(|| panic!("{want} is not there: {all:?}"));
            assert!(at.1 .1 < top, "{want} is outside");
        }
        for beside in [&n.material, &n.general_tolerances, "2:1"] {
            let at = all.iter().find(|x| x.0 == *beside).expect(beside);
            assert!(at.1 .1 > top, "{beside} is inside");
        }
        // no upright line runs through a text, a centring mark either
        let ruled = lines(&d.elements.iter().collect::<Vec<_>>());
        for (text, at, h) in &all {
            let (x0, x1) = (at.0, at.0 + text_width(*h, text));
            for (a, b) in ruled.iter().filter(|l| close(l.0 .0, l.1 .0)) {
                let (lo, hi) = (a.1.min(b.1), a.1.max(b.1));
                let beside = a.0 < x0 || a.0 > x1 || hi < at.1 || lo > at.1 + h;
                assert!(beside, "{size:?}: a line cuts {text}");
            }
        }
    }
}

// Reference: ISO 5456-2:1996 Figure 4: first angle, the cone on the left with its small end
// away from the two circles; the circles are its two ends.
#[test]
fn the_projection_symbol_is_first_angle() {
    let (t, n) = filled();
    let mut d = SheetSize::A3.blank();
    d.title_block(&t, &n, Scale::new(1, 1));
    let s = of(&d, Role::ProjectionSymbol);
    let circles: Vec<(Point, f64)> = s
        .iter()
        .filter_map(|e| match e.shape {
            Shape::Circle { centre, radius } => Some((centre, radius)),
            _ => None,
        })
        .collect();
    let wide: Vec<&Element> = s
        .iter()
        .copied()
        .filter(|e| close(e.stroke.width, 0.5))
        .collect();
    let mut ends: Vec<(f64, f64)> = lines(&wide)
        .iter()
        .filter(|(a, b)| close(a.0, b.0))
        .map(|(a, b)| (a.0, 0.5 * (a.1 - b.1).abs()))
        .collect();
    ends.sort_by(|a, b| a.0.total_cmp(&b.0));
    let [small, large] = ends[..] else {
        panic!("{ends:?}")
    };
    assert!(small.1 < large.1);
    let mut radii: Vec<f64> = circles.iter().map(|c| c.1).collect();
    radii.sort_by(f64::total_cmp);
    assert!(close(radii[0], small.1) && close(radii[1], large.1));
    assert!(circles.iter().all(|c| c.0 .0 - c.1 > large.0));
}

// Reference: SVG 1.1 §7.2 and §7.7: width and height in mm with a viewBox of the same numbers
// make one unit a millimetre; XML 1.0 §2.4: `<` and `&` are escaped in text. The sample sheets
// were checked by hand with the Nu Html Checker (vnu 2026-12-26: no message).
#[test]
fn the_svg_has_the_size_of_the_sheet() {
    let (mut t, n) = filled();
    t.title = "a < b & \"c\"".into();
    let mut d = SheetSize::A3.blank();
    d.title_block(&t, &n, Scale::new(1, 1));
    let svg = d.to_svg("shaft <1> & co");
    assert!(svg.contains("width=\"420mm\" height=\"297mm\" viewBox=\"0 0 420 297\""));
    assert!(svg.contains("<title>shaft &lt;1&gt; &amp; co</title>"));
    assert!(svg.contains("a &lt; b &amp; \"c\""));
    assert!(!svg.contains("NaN") && !svg.contains("inf"));
}
