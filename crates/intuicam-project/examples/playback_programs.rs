//! Writes the posted programs the playback timing reference runs on LinuxCNC
//! (`tests/reference/playback/`): `<name>.ngc`, `<name>.tbl` and `<name>.g54` (machine
//! `Z X`, X as a radius) for each sample part on the default machine, the G54 putting
//! the plan's chuck face on the sim's jaw face (as the C3 corpus does).
//!
//! `cargo run -p intuicam-project --example playback_programs -- <dir>`

use intuicam_cam::samples::{
    collar_shaft_mesh, recessed_disc_mesh, thin_pin_mesh, threaded_sleeve_mesh,
};
use intuicam_project::samples::recessed_disc_settings;
use intuicam_project::{Job, Settings};

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("output dir"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, mesh, settings) in [
        ("collar_shaft", collar_shaft_mesh(), Settings::default()),
        (
            "threaded_sleeve",
            threaded_sleeve_mesh(),
            Settings::default(),
        ),
        (
            "recessed_disc",
            recessed_disc_mesh(),
            recessed_disc_settings(),
        ),
        ("thin_pin", thin_pin_mesh(), Settings::default()),
    ] {
        let mut job = Job::new(settings);
        job.set_part(name, mesh);
        let chuck_face = job.plan().unwrap().workpiece.chuck_face;
        let program = job.program().unwrap().clone();
        let g54_z = intuicam_nc::MachineKinematics::MODULATHE_V2_SIM.jaw_face_z_mm - chuck_face;
        std::fs::write(dir.join(format!("{name}.ngc")), &program.text).unwrap();
        std::fs::write(
            dir.join(format!("{name}.tbl")),
            program.linuxcnc_tool_table(),
        )
        .unwrap();
        std::fs::write(dir.join(format!("{name}.g54")), format!("{g54_z} 0\n")).unwrap();
        println!("{name}: G54 Z {g54_z}");
    }
}
