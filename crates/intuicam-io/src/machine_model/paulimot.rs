//! The Paulimot 4031, the Ø100 three-jaw chuck of the Intui lathe, as our own drawing:
//! `assets/models/three_jaw_chuck.step` is written from it.
//!
//! Sources: diameter, register, bolt circle, 3 x M8 and through bore are **read** on the
//! seller's page (paulimot.de, item 4031, 2026-12-26). Body depth, depth with jaws and
//! register depth are **read** in the tables of other sellers for the same pattern, K11-100
//! (`IntuiLATHE` `mechanics/params/spindle.yaml`), not for this chuck. The jaws' shape, their
//! slots, the depth of the threads and the key sockets are **assumed**; the jaws have the
//! two steps of the lathe's own CAD (`mechanics/design/spindle.py`).
//!
//! Frame as in the parent module: `Z` along the spindle, `z = 0` on the jaws' front face,
//! jaw 1 on `+X`.

use std::f64::consts::TAU;

use intuicam_geom::lathe::Zr;
use solidcore_ops::affine;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{make_box, make_cylinder, Body};
use solidcore_step::write::product::{products, ExportBody, ExportProduct, Header};

use super::{cut, kernel, rotated_about_z, ModelError};
use crate::write::revolve_section;

/// Diameter of the body, mm (seller's page).
pub const DIAMETER: f64 = 100.0;
/// Through bore, mm (seller's page).
pub const BORE: f64 = 22.0;
/// Register on the back, mm (seller's page).
pub const REGISTER: f64 = 72.0;
/// Bolt circle of the three M8 threads on the back, mm (seller's page).
pub const BOLT_CIRCLE: f64 = 84.0;
/// Depth of the body, mm (K11-100 tables).
pub const BODY_DEPTH: f64 = 55.0;
/// Depth of the body with the jaws, mm (K11-100 tables).
pub const TOTAL_DEPTH: f64 = 74.5;
/// Depth of the register, mm (K11-100 tables).
pub const REGISTER_DEPTH: f64 = 3.5;
/// Width of a jaw, mm (assumed).
pub const JAW_WIDTH: f64 = 14.0;
/// How deep a jaw runs in its slot, mm (assumed).
const SLOT_DEPTH: f64 = 14.0;
/// Radius that the drawn jaws hold, mm (as in the lathe's CAD).
const GRIP_RADIUS: f64 = 20.5;

/// The body: revolved, with three jaw slots, three threads (as Ø8 holes) in the back
/// between the jaws, and a key socket over every thread.
fn body() -> Result<Body, ModelError> {
    const NAME: &str = "chuck_body";
    let (front, back) = (BODY_DEPTH - TOTAL_DEPTH, -TOTAL_DEPTH);
    let r = DIAMETER / 2.0;
    let mut body = kernel(
        NAME,
        revolve_section(&[
            Zr::new(back, REGISTER / 2.0),
            Zr::new(back + REGISTER_DEPTH, REGISTER / 2.0),
            Zr::new(back + REGISTER_DEPTH, BORE / 2.0),
            Zr::new(front, BORE / 2.0),
            Zr::new(front, r - 1.0),
            Zr::new(front - 1.0, r),
            Zr::new(back + 1.0, r),
            Zr::new(back, r - 1.0),
        ]),
    )?;
    for k in 0..3 {
        let slot = kernel(
            NAME,
            make_box(
                [0.0, -JAW_WIDTH / 2.0, front - SLOT_DEPTH],
                [r + 5.0, JAW_WIDTH, SLOT_DEPTH + 1.0],
            ),
        )?;
        rotated_about_z(NAME, &slot, TAU * f64::from(k) / 3.0)?;
        body = cut(NAME, body, slot)?;
    }
    let along_x = kernel(NAME, affine::rotation([0.0; 3], [0.0, 1.0, 0.0], TAU / 4.0))?;
    for k in 0..3 {
        let between = TAU * (f64::from(k) + 0.5) / 3.0;
        let thread = kernel(
            NAME,
            make_cylinder([BOLT_CIRCLE / 2.0, 0.0, back - 1.0], 4.0, 13.0),
        )?;
        // made along Z, turned to stand along X
        let z = back + 30.0;
        let recess = kernel(NAME, make_cylinder([-z, 0.0, r - 1.5], 6.5, 10.0))?;
        kernel(NAME, recess.transform(&along_x))?;
        let square = kernel(NAME, make_box([r - 13.0, -4.0, z - 4.0], [20.0, 8.0, 8.0]))?;
        for tool in [thread, recess, square] {
            rotated_about_z(NAME, &tool, between)?;
            body = cut(NAME, body, tool)?;
        }
    }
    Ok(body)
}

/// One jaw on `+X`, gripping face at `r = 0`, with its foot in the slot.
fn jaw() -> Result<Body, ModelError> {
    const NAME: &str = "chuck_jaw";
    let foot = BODY_DEPTH - TOTAL_DEPTH - SLOT_DEPTH;
    // (z, r): the steps of the lathe's CAD
    let outline = [
        (foot, 0.0),
        (0.0, 0.0),
        (0.0, 13.5),
        (-9.0, 13.5),
        (-9.0, 27.5),
        (foot, 27.5),
    ];
    let at = |i: usize| {
        let (z, r) = outline[i % outline.len()];
        [r, -JAW_WIDTH / 2.0, z]
    };
    let curves: Vec<Curve> = (0..outline.len())
        .map(|i| Curve::Line {
            start: at(i),
            end: at(i + 1),
        })
        .collect();
    kernel(
        NAME,
        extrude(
            &curves,
            [0.0, 1.0, 0.0],
            JAW_WIDTH,
            0.0,
            DraftCorner::Curvature,
            true,
        ),
    )
}

/// The chuck as STEP (ISO 10303-21, AP242): the body, and one jaw placed three times.
///
/// # Errors
///
/// [`ModelError`] when the kernel refuses a solid or it cannot be written.
pub fn paulimot_4031_step() -> Result<String, ModelError> {
    let (body, _) = kernel("chuck_body", body()?.to_record())?;
    let (jaw, _) = kernel("chuck_jaw", jaw()?.to_record())?;
    // row vectors, p' = p·A + t
    let turned = |k: u32| {
        let (s, c) = (TAU * f64::from(k) / 3.0).sin_cos();
        [
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [GRIP_RADIUS * c, GRIP_RADIUS * s, 0.0, 1.0],
        ]
    };
    let mut children = vec![(1, turned_not(), "chuck_body".to_string())];
    children.extend((0..3).map(|k| (2, turned(k), format!("chuck_jaw_{}", k + 1))));
    let product = |name: &str, bodies, children| ExportProduct {
        name: name.into(),
        part_number: String::new(),
        revision: String::new(),
        bodies,
        children,
    };
    let solid = |name: &str, record| ExportBody {
        name: name.into(),
        record,
        color: None,
        faces: vec![],
        layer: String::new(),
        material: None,
    };
    products(
        &[
            product("three_jaw_chuck", vec![], children),
            product("chuck_body", vec![solid("chuck_body", &body)], vec![]),
            product("chuck_jaw", vec![solid("chuck_jaw", &jaw)], vec![]),
        ],
        0,
        &Header {
            file_name: "three_jaw_chuck.step".into(),
            description: "Three-jaw chuck 100 mm with the sizes of the Paulimot 4031, own \
                          drawing; jaw shape, slots, sockets and thread depth assumed; z = 0 \
                          at the jaws' front face, mm"
                .into(),
            preprocessor_version: "solidcore-step".into(),
            originating_system: "IntuiCAM".into(),
            ..Header::default()
        },
    )
    .map_err(|e| ModelError::Step(format!("{e:?}")))
}

/// The placement that moves nothing.
fn turned_not() -> [[f64; 4]; 4] {
    let mut m = [[0.0; 4]; 4];
    for (i, row) in m.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    m
}
