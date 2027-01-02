//! What the model refuses, what goes out of date, and the history of a piece.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;

use common::{example, part, surface, EXAMPLES};
use intui_model::*;

fn id<T>(n: u8) -> Id<T> {
    Id::random([n; 16])
}

#[test]
fn ids_are_uuids() {
    // Reference: RFC 9562, the vector of appendix A.3 for version 4; the same names through
    // Python's uuid.uuid5 for version 5
    let bytes = *b"\x91\x91\x08\xf7\x52\xd1\x33\x20\x5b\xac\xf8\x47\xdb\x41\x48\xa8";
    assert_eq!(
        id_text(Id::random(bytes)),
        "919108f7-52d1-4320-9bac-f847db4148a8"
    );
    let file = Digest::of(b"abc").0;
    let a = Id::<Surface>::of_import(&file, "face 3");
    assert_eq!(id_text(a), "5191e6bd-964e-5b28-9b3e-902667ddde12");
    let b = Id::<Design>::of_import(&file, "face 3");
    assert_eq!(b.to_string(), "9aa2d3e6-bcbf-5306-91a1-51eacd2c122a");
    assert_eq!(Id::parse(&a.to_string()), Some(a));
    assert_eq!(Id::<Surface>::parse(&a.to_string().to_uppercase()), None);
}

fn id_text(i: Id<Surface>) -> String {
    i.to_string()
}

#[test]
fn everything_that_leads_nowhere_is_found() {
    // No outside reference: each link and field of the examples is pointed at nothing once.
    // That it is found is what issue #735 asks for.
    for name in EXAMPLES {
        let good = part(name);
        for link in good.facts.links.keys() {
            let mut p = good.clone();
            p.facts.links.remove(link);
            p.facts.link(match *link {
                Link::ComesFromInspection { design, .. } => Link::ComesFromInspection {
                    design,
                    inspection: id(9),
                },
                Link::ComesFromJob { design, .. } => Link::ComesFromJob { design, job: id(9) },
                Link::Constrains { requirement, .. } => Link::Constrains {
                    requirement,
                    surface: id(9),
                },
                Link::MeasuresSurface { surface, .. } => Link::MeasuresSurface {
                    measurement: id(9),
                    surface,
                },
                Link::MeasuresRequirement { measurement, .. } => Link::MeasuresRequirement {
                    measurement,
                    requirement: id(9),
                },
                Link::RefersTo {
                    requirement, order, ..
                } => Link::RefersTo {
                    requirement,
                    datum: id(9),
                    order,
                },
                Link::ReplacesDesign { new, .. } => Link::ReplacesDesign { new, old: id(9) },
                Link::ReplacesSurface { new, .. } => Link::ReplacesSurface { new, old: id(9) },
                Link::Steers { choice, .. } => Link::Steers {
                    choice,
                    surface: id(9),
                },
            });
            assert!(p.write().is_err(), "{name}: {link:?}");
        }
        for run in good.facts.runs.keys() {
            let breaks: [fn(&mut Run); 4] = [
                |r| r.piece = id(9),
                |r| r.job = id(9),
                |r| r.program = "x.ngc".into(),
                |r| r.last_step = Some(id(9)),
            ];
            for b in breaks {
                let mut p = good.clone();
                b(p.facts.runs.get_mut(run).unwrap());
                assert!(p.view().is_err(), "{name}");
            }
        }
        for s in good.facts.surfaces.keys() {
            let used = good
                .facts
                .links
                .keys()
                .any(|l| format!("{l:?}").contains(&s.to_string()));
            let cut = good
                .view()
                .unwrap()
                .jobs()
                .any(|(j, _)| j.surfaces.contains_key(s));
            let mut p = good.clone();
            p.facts.surfaces.remove(s);
            assert_eq!(
                p.view().is_err(),
                used || cut || name.starts_with('3'),
                "{name}"
            );
        }
        // the same when it is read
        let mut e = example(name);
        if let Some(l) = e.record["links"].as_array_mut().and_then(|l| l.first_mut()) {
            l["to"] = id::<Surface>(9).to_string().into();
            assert!(e.read().is_err(), "{name}");
        }
    }
}

#[test]
fn what_contradicts_itself_is_refused() {
    // Reference: the rules of docs/format/README.md, each broken on purpose
    let says = |name: &str, change: &dyn Fn(&mut Part), what: &str| {
        let mut p = part(name);
        change(&mut p);
        let Err(Refused(bad)) = p.view() else {
            panic!("not refused: {what}")
        };
        assert!(bad.iter().any(|b| b.0.contains(what)), "{what}: {bad:?}");
    };
    says(
        "3-scanned-shaft",
        &|p| {
            p.facts
                .links
                .retain(|l, _| !matches!(l, Link::ReplacesDesign { .. }))
        },
        "more than one design",
    );
    says(
        "3-scanned-shaft",
        &|p| {
            let line = p.facts.design_line().unwrap();
            p.facts.link(Link::ReplacesDesign {
                new: line[0],
                old: line[1],
            });
        },
        "circle",
    );
    says(
        "3-scanned-shaft",
        &|p| {
            p.facts
                .links
                .retain(|l, _| !matches!(l, Link::ComesFromInspection { .. }))
        },
        "no inspection they come from",
    );
    says(
        "6-inch-changed-drawing",
        &|p| {
            let (new, old) = (surface(p, "seat"), surface(p, "rear part of the seat"));
            p.facts.link(Link::ReplacesSurface { new, old });
        },
        "replaces itself",
    );
    says(
        "1-collar-shaft",
        &|p| {
            let run = p.facts.runs.keys().next().unwrap().uuid();
            p.facts.pieces.insert(Id::from_uuid(run), Piece::default());
        },
        "given twice",
    );
    says(
        "1-collar-shaft",
        &|p| {
            p.facts
                .requirements
                .values_mut()
                .for_each(|r| r.since = None)
        },
        "since which design",
    );
    says(
        "1-collar-shaft",
        &|p| {
            for i in p.facts.inspections.values_mut() {
                i.part_frame = Some(Frame {
                    x_axis: [0.0, 0.1, 1.0],
                    ..Frame::default()
                });
            }
        },
        "not square",
    );
    says(
        "1-collar-shaft",
        &|p| {
            let seat = surface(p, "rear seat");
            let since = p.facts.designs.keys().next().copied();
            let want = Want::Size {
                characteristic: SizeKind::Diameter,
                tolerance: Tolerance::class("h6"),
                nominal_mm: Some(20.0),
                nominal_deg: None,
            };
            p.facts
                .requirements
                .insert(id(1), Requirement::new(want, WantedBy::Typed, since));
            p.facts.link(Link::Constrains {
                requirement: id(1),
                surface: seat,
            });
        },
        "already in the design",
    );
    // and what the schema does not allow is not written
    let mut p = part("1-collar-shaft");
    p.facts.name.clear();
    assert!(p.view().is_ok() && p.write().is_err());
    p.facts.name = "x".into();
    p.facts.making.stock = Some(Stock::Bar {
        diameter_mm: f64::NAN,
        bore_mm: None,
        length_mm: None,
        extensions: Extensions::new(),
    });
    assert!(p.write().is_err());
}

#[test]
fn a_planned_job_becomes_a_fact_when_it_is_run() {
    // Reference: docs/format/README.md, "Facts and results"
    let mut p = part("2-two-sides");
    assert!(p.facts.jobs.is_empty());
    let job = p.results.jobs.values().next().unwrap().clone();
    assert!(KeptJob::foreign(job.clone()).is_err());
    let run = Run {
        piece: id(2),
        job: job.id,
        program: "shaft.ngc".into(),
        origin: RunOn::Simulated,
        outcome: Outcome::Running,
        started: Time::parse("2027-01-02T10:00:00Z"),
        ended: None,
        machine: None,
        last_step: None,
        extensions: Extensions::new(),
    };
    assert!(p.start(id(3), run.clone()).is_err(), "no such piece");
    p.facts.pieces.insert(id(2), Piece::default());
    assert!(p
        .start(
            id(3),
            Run {
                program: "x".into(),
                ..run.clone()
            }
        )
        .is_err());
    p.start(id(3), run.clone()).unwrap();
    assert!(p.results.jobs.is_empty() && *p.facts.jobs[&job.id] == job);
    assert!(p.start(id(3), run).is_err(), "the ID is taken");
    let w = p.write().unwrap();
    assert!(w.kept_jobs.contains_key(&job.id) && w.planned_jobs.is_empty());
}

#[test]
fn the_history_of_a_piece_is_in_its_order() {
    // No outside reference: a regression test. Two clampings, a scan between them and one
    // after, entered the wrong way round.
    let mut p = part("2-two-sides");
    let job = p.results.jobs.values().next().unwrap().clone();
    p.facts.pieces.insert(id(2), Piece::default());
    let time = |h: u8| Time::parse(&format!("2027-01-02T{h:02}:00:00Z"));
    for (run, program, hour) in [(3, "shaft_op2.ngc", 12), (4, "shaft.ngc", 10)] {
        let run_ = Run {
            piece: id(2),
            job: job.id,
            program: program.into(),
            origin: RunOn::Machine,
            outcome: Outcome::Completed,
            started: time(hour),
            ended: None,
            machine: None,
            last_step: None,
            extensions: Extensions::new(),
        };
        p.start(id(run), run_).unwrap();
    }
    let scan = |after: Option<u8>, at| Inspection {
        piece: id(2),
        origin: MeasuredOn::Measured,
        instrument: "IntuiSCAN".into(),
        at,
        file: None,
        part_frame: None,
        after: after.map(id),
        unseen: Vec::new(),
        extensions: Extensions::new(),
    };
    p.facts.inspections.insert(id(5), scan(Some(3), None));
    p.facts.inspections.insert(id(6), scan(Some(4), None));
    p.facts.inspections.insert(id(7), scan(None, time(11)));
    let view = p.view().unwrap();
    let events: Vec<(u8, u64)> = view
        .history(id(2))
        .iter()
        .map(|e| match e {
            Event::Run { id, setup, .. } => (id.uuid().as_bytes()[0], setup.number),
            Event::Inspection { id, .. } => (id.uuid().as_bytes()[0], 0),
        })
        .collect();
    assert_eq!(events, [(4, 1), (6, 0), (7, 0), (3, 2), (5, 0)]);
}

// --- out of date -------------------------------------------------------------------------

/// Steps that are out of date after `change`, and those whose lines cut `surface`.
fn stale(name: &str, change: impl Fn(&mut Part)) -> BTreeSet<Id<Step>> {
    let mut p = part(name);
    change(&mut p);
    let view = p.view().unwrap();
    let old = |at: &StepAt<'_>| view.out_of_date(at).is_some_and(|i| !i.is_empty());
    view.steps().filter(old).map(|at| at.step.id).collect()
}

fn cutting(name: &str, on: &str) -> BTreeSet<Id<Step>> {
    let p = part(name);
    let s = surface(&p, on);
    let view = p.view().unwrap();
    let out = view
        .steps()
        .filter(|at| at.surfaces().contains(&s))
        .map(|at| at.step.id)
        .collect();
    out
}

fn first_design(p: &Part) -> Option<Id<Design>> {
    p.facts.designs.keys().next().copied()
}

#[test]
fn a_change_makes_exactly_its_steps_out_of_date() {
    // Reference: issue #735; which steps touch a surface is read off the job. The fingerprints
    // in the examples were written by scripts/format/intui_format.py, so that nothing is out of
    // date as it lies there also shows that both calculate them alike.
    for name in &EXAMPLES[..5] {
        assert!(stale(name, |_| {}).is_empty(), "{name}");
    }
    let collar = "1-collar-shaft";
    let names = stale(collar, |p| {
        p.facts.name = "x".into();
        p.facts.surfaces.values_mut().for_each(|s| s.name = None);
        p.facts
            .requirements
            .values_mut()
            .for_each(|r| r.as_written = Some("z".into()));
    });
    assert!(names.is_empty());

    let finer = stale(collar, |p| {
        let want = Want::Finish {
            parameter: Texture::Ra,
            max_um: 0.4,
        };
        let since = first_design(p);
        p.facts
            .requirements
            .insert(id(1), Requirement::new(want, WantedBy::Typed, since));
        let bore = surface(p, "bore");
        p.facts.link(Link::Constrains {
            requirement: id(1),
            surface: bore,
        });
    });
    assert!(!finer.is_empty());
    assert_eq!(finer, cutting(collar, "bore"));

    let wider = stale(collar, |p| {
        for r in p.facts.requirements.values_mut() {
            if let Want::Size { tolerance, .. } = &mut r.want {
                if *tolerance == Tolerance::class("H7") {
                    *tolerance = Tolerance::class("H8");
                }
            }
        }
    });
    assert_eq!(wider, cutting(collar, "bore"));

    // another feed for one operation on one surface
    let slower = stale(collar, |p| {
        let operation = Operation::from(TurningOperation::ContouringFinish);
        let choice = OperationChoice {
            feed_mm_per_rev: Some(0.05),
            ..OperationChoice::new(operation)
        };
        p.facts
            .making
            .choices
            .insert(id(1), Choice::Operation(choice));
        let bore = surface(p, "bore");
        p.facts.link(Link::Steers {
            choice: id(1),
            surface: bore,
        });
    });
    assert!(!slower.is_empty() && slower.is_subset(&cutting(collar, "bore")));
    assert!(slower.len() < cutting(collar, "bore").len());
}

#[test]
fn another_material_makes_everything_out_of_date() {
    let p = part("1-collar-shaft");
    let all = p.view().unwrap().steps().count();
    let out = stale("1-collar-shaft", |p| {
        p.facts.material.as_mut().unwrap().name = "Brass".into()
    });
    assert_eq!(out.len(), all);
}

#[test]
fn a_changed_drawing_makes_only_what_it_touches_out_of_date() {
    // Reference: drawing B cuts a groove into the seat and narrows the tolerance of the flange;
    // the two end faces are as before, and facing and parting off touch only them
    let p = part("6-inch-changed-drawing");
    let view = p.view().unwrap();
    for at in view.steps() {
        let turned = at.step.operation.word().starts_with("contouring");
        assert_eq!(
            !view.out_of_date(&at).unwrap().is_empty(),
            turned,
            "{:?}",
            at.step.operation
        );
    }
}

#[test]
fn a_surface_to_check_blocks_the_release() {
    // Reference: docs/format/README.md, "Surfaces"
    let mut p = part("1-collar-shaft");
    assert_eq!(p.view().unwrap().to_check().count(), 0);
    let seat = surface(&p, "rear seat");
    for seen in p.facts.surfaces.get_mut(&seat).unwrap().seen.values_mut() {
        seen.state = Certainty::Check;
    }
    let view = p.view().unwrap();
    assert_eq!(view.to_check().collect::<Vec<_>>(), [seat]);
    assert!(view.shape(seat).is_none());
}

#[test]
fn without_a_drawing_the_latest_counts() {
    // Reference: docs/format/README.md, "Surfaces"
    let mut p = part("4-foreign-program");
    let end = surface(&p, "thin end");
    let scan = *p.facts.inspections.keys().next().unwrap();
    let seen = &mut p.facts.surfaces.get_mut(&end).unwrap().seen;
    let mut scanned = seen.values().next().unwrap().clone();
    if let Some(Shape::Cylinder { diameter_mm, .. }) = &mut scanned.shape {
        *diameter_mm = 15.98;
    }
    seen.insert(Place::Inspection(scan), scanned);
    let now = |p: &Part| match p.view().unwrap().surfaces().find(|(i, ..)| *i == end) {
        Some((_, Shape::Cylinder { diameter_mm, .. }, origin)) => (*diameter_mm, origin),
        other => panic!("{other:?}"),
    };
    assert_eq!(now(&p), (15.98, Origin::Simulated));
    p.facts.inspections.get_mut(&scan).unwrap().at = Time::parse("2027-01-02T10:00:00Z");
    p.facts.runs.values_mut().next().unwrap().ended = Time::parse("2027-01-02T11:00:00Z");
    assert_eq!(now(&p), (16.0, Origin::Recognised));
}
