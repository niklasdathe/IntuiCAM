//! ISO 286 classes from STEP semantic PMI.
//!
//! Reference: `tests/reference/step/collar_shaft_fits_occt.step`, written by Open
//! CASCADE 8.0's AP242 GD&T writer (a known working implementation) from the collar shaft
//! with Ø20 h6 on its shaft and Ø12 H7 on its bore; see `tests/reference/SOURCE.md`. The
//! reading of `limits_and_fits` (letter and IT grade) is that of NIST's STEP File
//! Analyzer and of Open CASCADE's reader.

use intuicam_io::{read_model, read_step, StepOptions, ToleranceCallout};
use solidcore_step::p21;

fn reference(name: &str) -> String {
    let path = format!(
        "{}/../../tests/reference/step/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn short(c: &ToleranceCallout) -> (String, f64, String, u8) {
    (c.size.clone(), c.nominal, c.letter.clone(), c.grade)
}

#[test]
fn classes_written_by_open_cascade_are_read() {
    let text = reference("collar_shaft_fits_occt.step");
    let m = read_step(&text, &StepOptions::default()).unwrap();
    let got: Vec<_> = m.callouts.iter().map(short).collect();
    // the shaft's Ø20 is two cylindrical faces in the file, each with its dimension
    let d = |n: f64, l: &str, g: u8| ("diameter".to_string(), n, l.to_string(), g);
    assert_eq!(got, vec![d(20.0, "h", 6), d(20.0, "h", 6), d(12.0, "H", 7)]);
    assert!(m.callouts.iter().all(|c| c.limits.is_none()));
    // and through the front ends' entry point
    let model = read_model("part.step", text.as_bytes()).unwrap();
    assert_eq!(model.callouts, m.callouts);
    assert_eq!(model.bodies.len(), 1);
}

// The shape of a callout with explicit limits beside its class, as Open CASCADE 7.8
// writes it (`plus_minus_tolerance` twice on one `dimensional_size`: a `tolerance_value`
// and a `limits_and_fits`), in inches, and with the grade written `IT8` as STEP Tools'
// ST-Developer writes it. Reference: ISO 286-2, Table 6: Ø8 H8 = 0/+0.022 mm.
#[test]
fn units_explicit_limits_and_it_prefixes_are_read() {
    let text = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t','',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));
ENDSEC;
DATA;
#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#2=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);
#3=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);
#4=(CONVERSION_BASED_UNIT('INCH',#3)LENGTH_UNIT()NAMED_UNIT(#2));
#10=SHAPE_ASPECT('','',$,.T.);
#11=DIMENSIONAL_SIZE(#10,'diameter');
#12=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(0.31496063),#4)REPRESENTATION_ITEM('nominal value'));
#13=SHAPE_DIMENSION_REPRESENTATION('',(#12),$);
#14=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#11,#13);
#15=MEASURE_WITH_UNIT(0.,#1);
#16=MEASURE_WITH_UNIT(2.2E-02,#1);
#17=TOLERANCE_VALUE(#15,#16);
#18=PLUS_MINUS_TOLERANCE(#17,#11);
#19=LIMITS_AND_FITS('h','hole','IT8','');
#20=PLUS_MINUS_TOLERANCE(#19,#11);
#21=LIMITS_AND_FITS('h','shaft','x','');
#22=PLUS_MINUS_TOLERANCE(#21,#11);
ENDSEC;
END-ISO-10303-21;
";
    let ex = p21::parse(text).unwrap();
    let got = intuicam_io::tolerance_callouts(&ex);
    assert_eq!(
        got.len(),
        1,
        "a grade that is no number is left out: {got:?}"
    );
    let c = &got[0];
    assert_eq!(
        (c.letter.as_str(), c.grade),
        ("H", 8),
        "'hole' makes it a hole"
    );
    assert!((c.nominal - 8.0).abs() < 1e-6, "{}", c.nominal);
    assert_eq!(c.limits, Some((0.0, 0.022)));
}

/// Radius of the `CYLINDRICAL_SURFACE` of `ADVANCED_FACE` `#id`, read from the file text.
fn face_radius(ex: &p21::Exchange, id: u64) -> Option<f64> {
    let f = ex.get(id)?.record("ADVANCED_FACE")?;
    let s = ex.get(f.get(2)?.as_ref_id()?)?;
    s.record("CYLINDRICAL_SURFACE")?.get(2)?.as_f64()
}

// Reference: CAx-IF Recommended Practices for Representation and Presentation of PMI
// (AP242), semantic PMI linkage: dimensional_size.applies_to -> shape_aspect <-
// geometric_item_specific_usage.identified_item = advanced_face. Expected faces come from
// tests/reference/step/write_fits.py, which attaches each dimension to every cylindrical
// face of that diameter: Ø20 h6 on the two Ø20 faces (#17, #205), Ø12 H7 on the bore
// (#507), by the face ids Open CASCADE wrote.
#[test]
fn callouts_link_to_the_faces_they_are_attached_to() {
    let text = reference("collar_shaft_fits_occt.step");
    let m = read_step(&text, &StepOptions::default()).unwrap();
    let ex = p21::parse(&text).unwrap();
    let faces: Vec<_> = m.callouts.iter().map(|c| c.faces.clone()).collect();
    assert_eq!(faces, vec![vec![17], vec![205], vec![507]]);
    for c in &m.callouts {
        for f in &c.faces {
            assert_eq!(face_radius(&ex, *f), Some(c.nominal / 2.0), "face #{f}");
        }
    }
    // the B-rep faces found: the cylinders of the same radius, one each
    let model = read_model("part.step", text.as_bytes()).unwrap();
    let radius_of = |i: usize| {
        let f = model.faces.iter().find(|f| f.face_index == i).unwrap();
        match f.surface {
            intuicam_geom::exact::ExactSurface::Cylinder { radius, .. } => radius,
            _ => panic!("face {i} is no cylinder"),
        }
    };
    for c in &model.callouts {
        assert_eq!(c.face_indices.len(), 1, "{c:?}");
        assert!((radius_of(c.face_indices[0]) - c.nominal / 2.0).abs() < 1e-9);
    }
    let mut all: Vec<usize> = model
        .callouts
        .iter()
        .flat_map(|c| c.face_indices.clone())
        .collect();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 3, "three distinct faces");
}

// Same chain on a hand-written file with a composite aspect (members through
// shape_aspect_relationship) and an attachment to something that is no face.
// Reference: CAx-IF PMI recommended practice (composite_shape_aspect, 5.1).
#[test]
fn composite_aspects_reach_their_member_faces_and_non_faces_are_ignored() {
    let text = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t','',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));
ENDSEC;
DATA;
#1=ADVANCED_FACE('',(),$,.T.);
#2=ADVANCED_FACE('',(),$,.T.);
#3=EDGE_CURVE('',$,$,$,.T.);
#10=COMPOSITE_SHAPE_ASPECT('','',$,.T.);
#11=SHAPE_ASPECT('','',$,.T.);
#12=SHAPE_ASPECT('','',$,.T.);
#13=SHAPE_ASPECT_RELATIONSHIP('','',#10,#11);
#14=SHAPE_ASPECT_RELATIONSHIP('','',#10,#12);
#15=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#11,$,#1);
#16=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#12,$,#2);
#17=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#10,$,#3);
#20=DIMENSIONAL_SIZE(#10,'diameter');
#21=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE(8.),#99)REPRESENTATION_ITEM('nominal value'));
#22=SHAPE_DIMENSION_REPRESENTATION('',(#21),$);
#23=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#20,#22);
#24=LIMITS_AND_FITS('H','hole','8','');
#25=PLUS_MINUS_TOLERANCE(#24,#20);
ENDSEC;
END-ISO-10303-21;
";
    let ex = p21::parse(text).unwrap();
    let got = intuicam_io::tolerance_callouts(&ex);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].faces, vec![1, 2], "the edge #3 is no face");
}
