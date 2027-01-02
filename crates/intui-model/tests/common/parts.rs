//! Parts from templates, for several tests.
#![allow(dead_code, clippy::unwrap_used)]
use intui_model::*;

/// IDs that repeat, so that a test does.
pub fn ids() -> impl FnMut() -> [u8; 16] {
    let mut n = 0_u8;
    move || {
        n += 1;
        [n; 16]
    }
}

/// A shaft with a thread behind which there is a relief, a ground seat with a circlip groove
/// and an undercut E, a collar, and a seat at the back with an undercut F.
pub fn shaft() -> Template {
    Template::Shaft {
        steps: vec![
            ShaftStep {
                corner: Corner::Relief {
                    width_mm: 4.0,
                    diameter_mm: 17.0,
                },
                ..ShaftStep::new(Seat::thread(20.0, 1.5), 20.0)
            },
            ShaftStep {
                corner: Corner::UndercutE,
                // DIN 471 for a shaft of 25: groove 23.9 × 1.3 H13
                grooves: vec![Groove {
                    from_front_mm: 3.0,
                    width_mm: 1.3,
                    diameter_mm: 23.9,
                }],
                ..ShaftStep::new(Seat::fit(25.0, "h6"), 30.0)
            },
            ShaftStep::new(Seat::plain(40.0), 10.0),
            ShaftStep {
                corner: Corner::UndercutF,
                ..ShaftStep::new(Seat::fit(30.0, "k6"), 25.0)
            },
        ],
        chamfer: Some(Chamfer::of(1.0)),
    }
}

pub fn filleted() -> Template {
    Template::Shaft {
        steps: vec![
            ShaftStep {
                corner: Corner::Fillet { radius_mm: 2.0 },
                ..ShaftStep::new(Seat::plain(20.0), 30.0)
            },
            ShaftStep::new(Seat::plain(30.0), 20.0),
        ],
        chamfer: Some(Chamfer::of(1.0)),
    }
}

pub fn spacer() -> Template {
    Template::Spacer {
        outside_mm: 30.0,
        bore_mm: 20.0,
        length_mm: 12.0,
        chamfer: Some(Chamfer::of(0.5)),
    }
}

/// ISO 2338 - 6 m6 × 30: c = 1.2, about 15°.
pub fn pin() -> Template {
    Template::Pin {
        outside: Seat::fit(6.0, "m6"),
        length_mm: 30.0,
        chamfer: Some(Chamfer {
            width_mm: 1.2,
            angle_deg: 15.0,
        }),
    }
}

pub fn sleeve() -> Template {
    Template::Sleeve {
        outside: Seat::fit(28.0, "r6"),
        bore: Seat::fit(20.0, "H7"),
        length_mm: 25.0,
        collar: Some(Collar {
            diameter_mm: 35.0,
            length_mm: 4.0,
        }),
        chamfer: Some(Chamfer::of(0.5)),
    }
}

/// ISO 7089 - 8: d1 = 8.4, d2 = 16, h = 1.6.
pub fn washer() -> Template {
    Template::Washer {
        bore_mm: 8.4,
        outside_mm: 16.0,
        thickness_mm: 1.6,
        chamfer: None,
    }
}

pub fn all() -> Vec<(&'static str, Template)> {
    vec![
        ("shaft", shaft()),
        ("filleted-shaft", filleted()),
        ("spacer", spacer()),
        ("pin", pin()),
        ("sleeve", sleeve()),
        ("washer", washer()),
    ]
}

pub fn profile(facts: &Facts) -> &Profile {
    match facts.designs.values().next().unwrap() {
        Design::Profile(p) => p,
        _ => panic!("no profile"),
    }
}

pub fn named(facts: &Facts, name: &str) -> Id<Surface> {
    let mut all = facts.surfaces.iter();
    *all.find(|(_, s)| s.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no {name}"))
        .0
}
