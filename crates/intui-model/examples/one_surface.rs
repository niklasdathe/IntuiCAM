//! Draws what the model says of one surface of the first example part, then widens one
//! tolerance and draws which steps that puts out of date.
//!
//! ```text
//! cargo run -p intui-model --example one_surface > one-surface.svg
//! ```
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::path::Path;

use intui_model::{
    Event, Id, Input, Part, Point, Reading, Shape, StepAt, Surface, Tolerance, View, Want,
};

const INK: &str = "#1f2933";
const SOFT: &str = "#6b7785";
const MARK: &str = "#c2410c";
const GOOD: &str = "#15803d";

fn main() {
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/examples/1-collar-shaft");
    let record = std::fs::read(dir.join("record.json")).unwrap();
    let job = std::fs::read(dir.join("jobs/1/collar-shaft.intuijob")).unwrap();
    let part = Part::read(&record, &[&job], &[]).unwrap();
    let id = |name: &str| -> Id<Surface> {
        *part
            .facts
            .surfaces
            .iter()
            .find(|(_, s)| s.name.as_deref() == Some(name))
            .unwrap()
            .0
    };

    let mut svg = String::new();
    let view = part.view().unwrap();
    draw(&mut svg, &view, id("front seat"), 40.0, 300.0);
    text(
        &mut svg,
        40.0,
        44.0,
        22,
        INK,
        "One surface, and everything the record says about it",
    );
    for (i, (what, says)) in story(&part, &view, id("front seat")).iter().enumerate() {
        let y = 100.0 + 46.0 * i as f64;
        text(&mut svg, 640.0, y, 15, SOFT, what);
        text(&mut svg, 780.0, y, 15, INK, says);
    }

    let mut changed = part.clone();
    for r in changed.facts.requirements.values_mut() {
        if let Want::Size { tolerance, .. } = &mut r.want {
            if *tolerance == Tolerance::class("H7") {
                *tolerance = Tolerance::class("H8");
            }
        }
    }
    let after = changed.view().unwrap();
    text(
        &mut svg,
        40.0,
        470.0,
        22,
        INK,
        "Then the bore gets H8 in place of H7: what has to be made again",
    );
    draw(&mut svg, &after, id("bore"), 40.0, 730.0);
    for (i, at) in after.steps().enumerate() {
        let y = 510.0 + 30.0 * i as f64;
        let old = after.out_of_date(&at).unwrap();
        let (color, says) = if old.is_empty() {
            (GOOD, "still holds".to_owned())
        } else {
            (
                MARK,
                format!(
                    "out of date: {}",
                    old.iter()
                        .map(|i| name(&changed, *i))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
        };
        text(&mut svg, 640.0, y, 15, INK, &step(&at));
        text(&mut svg, 900.0, y, 15, color, &says);
    }
    text(&mut svg, 40.0, 800.0, 13, SOFT, "Drawn by the crate intui-model from docs/format/examples/1-collar-shaft. Expected is calculated, the scan is simulated; no part was cut.");
    println!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1320\" height=\"820\" font-family=\"DejaVu Sans, sans-serif\"><rect width=\"100%\" height=\"100%\" fill=\"white\"/>{svg}</svg>"
    );
}

fn story(part: &Part, view: &View<'_>, surface: Id<Surface>) -> Vec<(&'static str, String)> {
    let (_, shape, origin) = view.surfaces().find(|(i, ..)| *i == surface).unwrap();
    let Shape::Cylinder {
        diameter_mm,
        z_front_mm,
        z_back_mm,
        ..
    } = shape
    else {
        unreachable!()
    };
    let mut out = vec![(
        "Shape",
        format!(
            "Ø{diameter_mm}, z {z_front_mm} to {z_back_mm} ({})",
            origin.word()
        ),
    )];
    for (id, r) in view.wanted(surface).own {
        let who = r.origin.map_or("", |o| o.word());
        out.push(("Wanted", format!("{} ({who})", name(part, Input::of(id)))));
    }
    for m in view.made_by(surface) {
        let (what, lines) = if m.finishes.is_empty() {
            ("Roughed by", m.roughs)
        } else {
            ("Finished by", m.finishes)
        };
        let lines: Vec<String> = lines
            .iter()
            .map(|l| {
                if l.first == l.last {
                    l.first.to_string()
                } else {
                    format!("{} to {}", l.first, l.last)
                }
            })
            .collect();
        out.push((
            what,
            format!("{}, lines {}", step(&m.at), lines.join(" and ")),
        ));
    }
    for e in view.expected(surface) {
        out.push(("Expected", format!("Ø{} (calculated)", e.expected.value_mm)));
    }
    for m in view.measured(surface) {
        if let Reading::Value(v) = &m.measurement.result {
            let u = v.expanded_uncertainty.unwrap_or_default();
            let (by, how) = (&m.inspection.instrument, m.inspection.origin.word());
            out.push(("Measured", format!("Ø{} ± {u} ({by}, {how})", v.value)));
        }
    }
    let piece = part.facts.pieces.keys().next().unwrap();
    let events: Vec<String> = view
        .history(*piece)
        .iter()
        .map(|e| match e {
            Event::Run { run, setup, .. } => {
                format!("run in clamping {} ({})", setup.number, run.outcome.word())
            }
            Event::Inspection { inspection, .. } => format!("scan by {}", inspection.instrument),
        })
        .collect();
    out.push(("Piece 1", events.join(", then ")));
    out
}

fn step(at: &StepAt<'_>) -> String {
    let tool = at.step.tool.map_or(String::new(), |t| format!(", T{t}"));
    format!("{}{tool}", at.step.operation.word().replace('_', " "))
}

fn name(part: &Part, input: Input) -> String {
    let Input::Fact(id) = input else {
        return format!("{input:?}");
    };
    match part
        .facts
        .requirements
        .get(&Id::from_uuid(id))
        .map(|r| &r.want)
    {
        Some(Want::Size {
            characteristic,
            tolerance: Tolerance::Class { class, .. },
            ..
        }) => {
            format!("{} {class}", characteristic.word())
        }
        Some(want) => want.kind().into(),
        None => id.to_string(),
    }
}

/// The half section of the part, `marked` in colour; `y0` is the axis.
fn draw(svg: &mut String, view: &View<'_>, marked: Id<Surface>, x0: f64, y0: f64) {
    let scale = 9.0;
    let at = |p: &Point| (x0 + 10.0 - p.z_mm * scale, y0 - p.diameter_mm / 2.0 * scale);
    let _ = write!(
        svg,
        "<line x1=\"{x0}\" x2=\"{}\" y1=\"{y0}\" y2=\"{y0}\" stroke=\"{SOFT}\" stroke-dasharray=\"14 4 3 4\"/>",
        x0 + 560.0
    );
    for (id, shape, _) in view.surfaces() {
        let (a, b) = match shape {
            Shape::Face {
                z_mm,
                inner_diameter_mm,
                outer_diameter_mm,
                ..
            } => (
                Point::new(*z_mm, inner_diameter_mm.unwrap()),
                Point::new(*z_mm, outer_diameter_mm.unwrap()),
            ),
            Shape::Cylinder {
                diameter_mm,
                z_front_mm,
                z_back_mm,
                ..
            } => (
                Point::new(*z_front_mm, *diameter_mm),
                Point::new(*z_back_mm, *diameter_mm),
            ),
            Shape::Cone { front, back, .. }
            | Shape::Round { front, back, .. }
            | Shape::Contour { front, back, .. } => (front.clone(), back.clone()),
            Shape::Other(_) => continue,
        };
        let ((x1, y1), (x2, y2)) = (at(&a), at(&b));
        let (color, width) = if id == marked { (MARK, 6) } else { (INK, 2) };
        let _ = write!(
            svg,
            "<line x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" stroke=\"{color}\" stroke-width=\"{width}\" stroke-linecap=\"round\"/>"
        );
    }
    text(svg, x0, y0 + 26.0, 13, SOFT, "front");
    text(svg, x0 + 500.0, y0 + 26.0, 13, SOFT, "chuck");
}

fn text(svg: &mut String, x: f64, y: f64, size: u32, color: &str, says: &str) {
    let _ = write!(
        svg,
        "<text x=\"{x}\" y=\"{y}\" font-size=\"{size}\" fill=\"{color}\">{says}</text>"
    );
}
