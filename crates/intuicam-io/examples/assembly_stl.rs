//! Writes the parametric `MachineAssembly::from_profile` of a built-in machine at a pose as
//! one STL per component, for checking its layout by eye.
//! `cargo run -p intuicam-io --example assembly_stl -- <machine id> <out dir> [x z]`
use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3};
use intuicam_io::stl::write_stl;
use intuicam_tooling::assembly::MachineAssembly;
use intuicam_tooling::MachineProfile;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = MachineProfile::builtin()
        .into_iter()
        .find(|m| m.id == a[1])
        .expect("machine");
    let out = &a[2];
    let (x, z): (f64, f64) = if a.len() > 4 {
        (a[3].parse().unwrap(), a[4].parse().unwrap())
    } else {
        (30.0, 60.0)
    };
    std::fs::create_dir_all(out).unwrap();
    let asm = MachineAssembly::from_profile(&p, 15.0, None);
    let put = |name: &str, m: &TriMesh, tf: DMat4| {
        let mut m = m.clone();
        m.transform(&tf);
        std::fs::write(format!("{out}/{name}.stl"), write_stl(name, &m)).unwrap();
    };
    put("frame", &asm.headstock, DMat4::IDENTITY);
    put("chuck", &asm.chuck_body, DMat4::IDENTITY);
    for (i, j) in asm.chuck_jaws.iter().enumerate() {
        put(&format!("jaws_{}", i + 1), j, DMat4::IDENTITY);
    }
    put(
        "carriage",
        &asm.carriage,
        DMat4::from_translation(DVec3::new(0.0, 0.0, z)),
    );
    put(
        "cross_slide",
        &asm.cross_slide,
        DMat4::from_translation(DVec3::new(x, 0.0, z)),
    );
    put(
        "toolpost",
        &asm.turret_body,
        DMat4::from_translation(DVec3::new(x, 0.0, z) + asm.turret_pivot_local),
    );
}
