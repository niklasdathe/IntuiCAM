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
