//! # intuicam-nc
//!
//! Reads a posted lathe program back and checks it against the plan it was written
//! from, so that what is released is the program, not only the plan.
//!
//! * [`read`] is a strict reader of two-axis lathe G-code (ISO 6983-1, LinuxCNC and
//!   Fanuc dialects), written independently of the post-processor and compared, motion
//!   for motion, with LinuxCNC's own interpreter in the tests.
//! * [`hand`] reads programs written by hand for LinuxCNC, as the machine they start on
//!   runs them: relative and inch moves, parameters, subroutines and loops.
//! * [`check`] simulates the motions it reads against the plan's bar and part and
//!   reports what blocks release: gouges, rapids through material, cutting with the
//!   spindle stopped, a speed above the machine's, constant surface speed without a
//!   clamp, a thread lead that differs from the plan.
//!
//! * [`surface_map`] works out which line gives which surface its final shape.
//! * [`trace`] reads LinuxCNC's servo-rate run trace and maps it onto the machine twin.
//! * [`closed_loop`] checks every collision along that run: the slides against the
//!   machine in 3D, the tool and holder against the bar and chuck, the soft limits.
//!
//! No I/O; the crate builds for `wasm32-unknown-unknown`.

pub mod check;
pub mod closed_loop;
pub mod hand;
pub mod limits;
pub mod playback;
pub mod probe;
pub mod read;
pub mod spindle;
pub mod surface_map;
pub mod timing;
pub mod trace;

pub use check::{check, CheckReport, ToolTableEntry};
pub use closed_loop::{
    check_run, machine_collisions, shifts_along, stock_collisions, trace_findings,
    turret_collisions, During, MachineBody, MachineScene, Moves, RunCheck, RunCheckOptions,
    RunFinding, RunFindingKind, Stand,
};
pub use hand::{read_by_hand, ByHand, Loose, Modes, Start};
pub use limits::{
    arc_bounds, check_limits, check_program_3d_clearance, tool_envelopes, LimitsReport,
    MachineSetup, ToolEnvelope, ToolOffset,
};
pub use playback::{
    operation_starts, Item, ItemKind, Located, LocatedKind, MaterialRun, PlaybackPose, Profile,
    StopMark, Timeline, ToolShape,
};
pub use probe::{
    evaluate_repeatability, simulate_probe, ProbeError, ProbeKind, ProbePerformance, ProbeState,
    ProbeStepResult, ProbeSurface, ProbeWorld, ToolSetterProbe, WorkpieceOdProbe, WorkpieceZProbe,
};
pub use read::{read, Dialect, FeedMode, Motion, MotionKind, NcProgram, ReadError, Stop, StopKind};
pub use spindle::{spindle_load, SpindleLoad};
pub use surface_map::{Finished, LineCuts, SurfaceMap};
pub use timing::{
    css_linear_time, estimate_cycle_time, estimate_cycle_time_at, trapezoidal_time,
    CycleTimeReport, SegmentPath, SegmentTiming, WaitKind,
};
pub use trace::{
    simulate_trace, trace_cuts, MachineKinematics, MachineTrace, TraceCuts, TraceError, TraceSample,
};
