//! Prints the ModuLathe v2 twin's group transforms (row-vector matrices, from the sim's
//! STL export at pose zero) for LinuxCNC machine positions, as JSON, for renders:
//! `cargo run -p intuicam-io --example twin_pose -- X Z REVS [X Z REVS ...]`.

use intuicam_io::machine_model::full::{group_motion, Group};
use intuicam_nc::MachineKinematics;
use intuicam_tooling::assembly::MachinePose;

fn main() {
    let args: Vec<f64> = std::env::args()
        .skip(1)
        .map(|a| a.parse().expect("number"))
        .collect();
    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let mut out = Vec::new();
    for c in args.chunks(3) {
        let pose = kin.pose_at(c[0], c[1], c[2]);
        let groups: serde_json::Map<String, serde_json::Value> = [
            Group::Static,
            Group::Tailstock,
            Group::Spindle,
            Group::CarriageZ,
            Group::CrossSlideX,
        ]
        .iter()
        .map(|&g| {
            let mut m = group_motion(g, &MachinePose::default(), &pose);
            // twin frame (jaw face z = 0) to the machine frame
            m[3][2] += kin.jaw_face_z_mm;
            (g.name().to_string(), serde_json::json!(m))
        })
        .collect();
        out.push(serde_json::json!({"x": c[0], "z": c[1], "revs": c[2], "groups": groups}));
    }
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}
