//! A body of one closed face: a ring of round wire (issue #529).

use intuicam_geom::exact::{exact_section, PartAxis, SectionShape};
use intuicam_io::step::{exact_faces, read_step, StepOptions};

/// A torus bounded by a vertex loop alone, in metres, off the origin with a tilted axis.
fn ring(sense: &str) -> String {
    format!(
        "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#2),#20);
#2=MANIFOLD_SOLID_BREP('ring',#3);
#3=CLOSED_SHELL('',(#4));
#4=ADVANCED_FACE('',(#5),#8,.{sense}.);
#5=FACE_BOUND('',#6,.T.);
#6=VERTEX_LOOP('',#7);
#7=VERTEX_POINT('',#13);
#8=TOROIDAL_SURFACE('',#9,0.03,0.002);
#9=AXIS2_PLACEMENT_3D('',#10,#11,#12);
#10=CARTESIAN_POINT('',(0.01,0.02,0.03));
#11=DIRECTION('',(0.,-0.6,0.8));
#12=DIRECTION('',(1.,0.,0.));
#13=CARTESIAN_POINT('',(0.042,0.02,0.03));
#20=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#21))\
GLOBAL_UNIT_ASSIGNED_CONTEXT((#22,#23,#24))REPRESENTATION_CONTEXT('',''));
#21=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-8),#22,'','');
#22=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));
#23=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#24=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
ENDSEC;
END-ISO-10303-21;
"
    )
}

// Reference: Pappus's theorem: a torus holds 2π²·R·r². The mesh is inscribed, with chords
// of at most 2 µm, so it holds up to 2·c/r of the tube less.
#[test]
fn a_whole_torus_is_read() {
    let step = read_step(&ring("T"), &StepOptions::default()).expect("a body");
    assert_eq!(step.bodies.len(), 1);
    let body = &step.bodies[0];
    assert!(body.left_out_faces.is_empty(), "{:?}", body.left_out_faces);
    let exact = 2.0 * std::f64::consts::PI.powi(2) * 30.0 * 2.0 * 2.0;
    let got = body.mesh.volume();
    assert!(
        got <= exact && got >= exact * (1.0 - 2.0 * 0.002 / 2.0 - 1e-3),
        "{got} against {exact}"
    );
}

// Reference: closed form: the section of a torus is the circle of its tube, here of radius
// 2 mm round (z, r) = (0, 30) mm.
#[test]
fn its_section_is_a_full_circle() {
    let step = read_step(&ring("T"), &StepOptions::default()).expect("a body");
    let section = exact_section(
        &exact_faces(&step.bodies),
        PartAxis {
            origin: [10.0, 20.0, 30.0],
            direction: [0.0, -0.6, 0.8],
        },
    );
    assert!(
        section.not_of_revolution.is_empty(),
        "{:?}",
        section.not_of_revolution
    );
    assert_eq!(section.pieces.len(), 2);
    for p in &section.pieces {
        let SectionShape::Arc { centre, radius, .. } = p.shape else {
            panic!("{:?}", p.shape)
        };
        assert!(centre.z.abs() < 1e-6 && (centre.r - 30.0).abs() < 1e-6);
        assert!((radius - 2.0).abs() < 1e-6);
    }
}

// Reference: Pappus's theorem as above; the chords of an arc lie up to `ARC_SAGITTA` inside
// it, over a surface of 4π²·R·r (Pappus's first theorem).
#[test]
fn its_turning_profile_is_exact() {
    use intuicam_analysis::{analyze_with_faces, exact::ARC_SAGITTA, AnalysisOptions};
    let step = read_step(&ring("T"), &StepOptions::default()).expect("a body");
    let machine = &intuicam_tooling::MachineProfile::builtin()[0];
    let a = analyze_with_faces(
        &step.bodies[0].mesh,
        &exact_faces(&step.bodies),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis");
    assert!(a.exact.is_some(), "{:?}", a.warnings);
    let pi2 = std::f64::consts::PI.powi(2);
    let (exact, surface) = (2.0 * pi2 * 30.0 * 4.0, 4.0 * pi2 * 30.0 * 2.0);
    let got = intuicam_geom::lathe::revolved_volume(&a.profile.finished_section());
    assert!(
        got <= exact && got >= exact - ARC_SAGITTA * surface,
        "{got} against {exact}"
    );
}
