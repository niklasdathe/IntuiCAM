//! The bar chosen for a part read from STL (issue #519).

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_geom::mesh::cylinder;
use intuicam_tooling::MachineProfile;

// Reference: EN 10060:2003 Table 1 lists a 25 mm bar, which a Ø24 cylinder with 0.5 mm
// per side needs exactly. The file holds IEEE 754 binary32 numbers, so the cylinder read
// back is a little larger than the one written.
#[test]
fn a_cylinder_from_stl_gets_the_bar_of_its_nominal_size() {
    let exact = cylinder(-40.0, 0.0, 12.0, 96);
    let mesh = intuicam_io::stl::read_stl(&intuicam_io::stl::write_stl("d24", &exact)).unwrap();
    let chuck = &MachineProfile::builtin()[0].chuck;
    let a = analyze(&mesh, chuck, &AnalysisOptions::default()).unwrap();
    let d = 2.0 * a.profile.max_radius;
    assert!(d > 24.0 + 1e-9 && d < 24.0 + 1e-5, "Ø{d}");
    assert_eq!(a.stock.diameter, 25.0, "{}", a.stock.reason);
}
