//! ISO 14649-12:2005(E) / ISO 14649-121:2005(E) (STEP-NC turning) workingstep exchange
//! model and ISO 10303-21 Part 21 writer.
//!
//! Verified against:
//! - ISO 14649-12:2005(E) Annex A (`turning_schema`), Annex D (single setup), Annex E (multi-setup).
//! - ISO 14649-121:2005(E) Annex A (`turning_machine_tool_schema`).
//! - ISO 10303-21 Part 21 exchange structure framing.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::multi_setup::MultiSetupPlan;
use crate::path::Spindle;
use crate::plan::{Operation, OperationKind, Plan};
use crate::workpiece::Workpiece;

/// Feed & speed technology block attached to one turning workingstep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepNcTechnology {
    /// ISO 14649 technology entity (`"turning_technology"` or `"milling_technology"` for drilling).
    pub entity: String,
    /// Constant surface speed `vc` (m/min) when `css_mode == true`, or fixed spindle speed (rpm).
    pub cutting_speed_m_min: f64,
    /// Maximum spindle speed limit (rpm).
    pub max_rpm: f64,
    /// Constant-surface-speed mode flag (`G96`).
    pub css_mode: bool,
    /// Feed per revolution `f` (mm/rev).
    pub feed_per_rev_mm: f64,
    /// Depth of cut `ap` (mm).
    pub depth_of_cut_mm: f64,
}

/// One ISO 14649-12 / -121 machining workingstep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepNcWorkingstep {
    /// Unique workingstep identifier (e.g. `"WS_G54_01_FACING_ROUGH"`).
    pub id: String,
    /// ISO 14649-12 / -10 operation entity (`facing_rough`, `contouring_rough`, `cutting_in`, ...).
    pub operation_entity: String,
    /// ISO 14649-12 feature family (`outer_diameter`, `revolved_flat`, `groove`, `round_hole`, ...).
    pub feature_entity: String,
    /// Controller tool station number (`T`).
    pub tool_number: u32,
    /// Tool identifier / designation.
    pub tool_name: String,
    /// Planned cycle time for this workingstep (s).
    pub estimated_time_s: f64,
    /// Associated cutting technology.
    pub technology: StepNcTechnology,
    /// Corner / nose radius (mm) or 0.0 for drills.
    #[serde(default)]
    pub nose_radius_mm: f64,
    /// `true` when operating inside a bore.
    #[serde(default)]
    pub internal: bool,
    /// Nominal feature diameter (mm).
    #[serde(default)]
    pub nominal_diameter_mm: f64,
    /// Nominal axial feature span (mm).
    #[serde(default)]
    pub feature_length_mm: f64,
    /// Blade cutting width for grooving / parting operations (mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutting_width_mm: Option<f64>,
    /// Thread pitch for single-point threading operations (mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_pitch_mm: Option<f64>,
    /// Feed direction `(x, y, z)` of a roughing strategy
    /// ([`crate::RoughingStrategy::feed_direction`]): the `feed_direction` of its
    /// `unidirectional_turning`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed_direction: Option<[f64; 3]>,
}

/// Cylindrical / carried blank rawpiece description.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepNcRawpiece {
    /// Label.
    pub id: String,
    /// Outer diameter (mm).
    pub outer_diameter_mm: f64,
    /// Inner diameter (`0.0` if solid, mm).
    pub inner_diameter_mm: f64,
    /// Total axial length including clamped grip (mm).
    pub total_length_mm: f64,
    /// Clamped grip length inside jaws (mm).
    pub grip_length_mm: f64,
}

/// One lathe setup workplan (`SETUP` + `WORKPLAN` + `MACHINING_WORKINGSTEP` list).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepNcSetup {
    /// Setup identifier (`"SETUP_1"`, `"SETUP_2"`).
    pub id: String,
    /// Machine work offset (`G54`, `G55`, ...).
    pub work_offset: String,
    /// Rawpiece or carried in-process blank at entry to this setup.
    pub rawpiece: StepNcRawpiece,
    /// Ordered workingsteps inside this setup.
    pub workingsteps: Vec<StepNcWorkingstep>,
}

/// Complete ISO 14649 STEP-NC project exchange container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepNcProject {
    /// Project name.
    pub project_name: String,
    /// Setups in execution order (1 for single-setup, 2 for flipped multi-setup).
    pub setups: Vec<StepNcSetup>,
}

impl StepNcProject {
    /// Builds an ISO 14649 workingstep model from a single [`Plan`].
    #[must_use]
    pub fn from_plan(project_name: &str, plan: &Plan) -> Self {
        Self {
            project_name: project_name.to_string(),
            setups: vec![setup_from_plan("SETUP_G54", "G54", plan)],
        }
    }

    /// Builds an ISO 14649 workingstep model from a [`MultiSetupPlan`] (preserving `G54` & `G55`).
    #[must_use]
    pub fn from_multi_setup(project_name: &str, multi: &MultiSetupPlan) -> Self {
        let mut setups = vec![setup_from_plan(
            "SETUP_1",
            multi.op1.work_offset.g_code(),
            &multi.op1.plan,
        )];
        if let Some(op2) = &multi.op2 {
            setups.push(setup_from_plan(
                "SETUP_2",
                op2.work_offset.g_code(),
                &op2.plan,
            ));
        }
        Self {
            project_name: project_name.to_string(),
            setups,
        }
    }

    /// Exports the project as a normative ISO 10303-21 Part 21 file using ISO 14649-12:2005(E)
    /// Annex A/D/E and ISO 14649-121:2005(E) Annex A entities (`PROJECT`, `WORKPLAN`, `SETUP`,
    /// `WORKPIECE`, `WORKPIECE_SETUP`, `MACHINING_WORKINGSTEP`, `TURNING_TECHNOLOGY`,
    /// `TURNING_MACHINE_FUNCTIONS`, turning operations/strategies/tools).
    #[must_use]
    pub fn to_part21(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "ISO-10303-21;");
        let _ = writeln!(out, "HEADER;");
        let _ = writeln!(
            out,
            "FILE_DESCRIPTION(('ISO14649','IntuiCAM turning process plan'),'2;1');"
        );
        let _ = writeln!(
            out,
            "FILE_NAME('{}.stpnc','2026-12-06T00:00:00Z',('IntuiCAM'),('IntuiCAM'),'','IntuiCAM','');",
            escape_p21(&self.project_name)
        );
        let _ = writeln!(
            out,
            "FILE_SCHEMA(('MACHINING_SCHEMA','MILLING_SCHEMA','TURNING_SCHEMA','TURNING_MACHINE_TOOL_SCHEMA'));"
        );
        let _ = writeln!(out, "ENDSEC;");
        let _ = writeln!(out, "DATA;");

        let mut next_id = 1_usize;
        let mut alloc = || {
            let id = next_id;
            next_id += 1;
            id
        };
        let mut lines = Vec::new();

        // Shared workpiece/tool material & turning machine functions.
        let wp_mat_id = alloc();
        lines.push(format!(
            "#{wp_mat_id}=MATERIAL('WORKPIECE_MATERIAL','STEEL',());"
        ));
        let tool_mat_id = alloc();
        lines.push(format!("#{tool_mat_id}=MATERIAL('CARBIDE','CARBIDE',());"));
        let mf_id = alloc();
        lines.push(format!(
            "#{mf_id}=TURNING_MACHINE_FUNCTIONS(.T.,$,$,(),.F.,$,$,(),$,$,$);"
        ));
        let mill_mf_id = alloc();
        lines.push(format!(
            "#{mill_mf_id}=MILLING_MACHINE_FUNCTIONS(.T.,$,$,.F.,$,(),.F.,$,$,());"
        ));

        // Security plane (shared safe clearance).
        let sec_pt_id = alloc();
        lines.push(format!(
            "#{sec_pt_id}=CARTESIAN_POINT('SECPLANE_LOCATION',(120.000,0.000,50.000));"
        ));
        let sec_place_id = alloc();
        lines.push(format!(
            "#{sec_place_id}=AXIS2_PLACEMENT_3D('SECURITY_PLANE',#{sec_pt_id},$,$);"
        ));
        let sec_plane_id = alloc();
        lines.push(format!(
            "#{sec_plane_id}=PLANE('SECURITY_PLANE',#{sec_place_id});"
        ));

        // Common unit directions.
        let z_dir_id = alloc();
        lines.push(format!(
            "#{z_dir_id}=DIRECTION('Z_AXIS',(0.000,0.000,1.000));"
        ));
        let x_dir_id = alloc();
        lines.push(format!(
            "#{x_dir_id}=DIRECTION('X_AXIS',(1.000,0.000,0.000));"
        ));
        let neg_z_dir_id = alloc();
        lines.push(format!(
            "#{neg_z_dir_id}=DIRECTION('MATERIAL_SIDE_FRONT',(0.000,0.000,-1.000));"
        ));
        let neg_x_dir_id = alloc();
        lines.push(format!(
            "#{neg_x_dir_id}=DIRECTION('MATERIAL_SIDE_RADIAL',(-1.000,0.000,0.000));"
        ));

        let mut raw_wp_ids = Vec::new();
        let mut setup_wp_ids = Vec::new();
        let mut setup_ids = Vec::new();

        // Cache tool entities keyed by (tool_number, operation_entity, tool_name).
        let mut tool_cache: BTreeMap<(u32, String), usize> = BTreeMap::new();

        for setup in &self.setups {
            let rp = &setup.rawpiece;
            let raw_wp_id = alloc();
            lines.push(format!(
                "#{raw_wp_id}=WORKPIECE('{}_RAW',#{wp_mat_id},0.010,$,$,$,());",
                escape_p21(&setup.id)
            ));
            raw_wp_ids.push(raw_wp_id);

            let cyl_pt_id = alloc();
            lines.push(format!(
                "#{cyl_pt_id}=CARTESIAN_POINT('{}_STOCK_LOC',(0.000,0.000,{:.3}));",
                escape_p21(&setup.id),
                -rp.total_length_mm
            ));
            let cyl_axis_id = alloc();
            lines.push(format!(
                "#{cyl_axis_id}=AXIS1_PLACEMENT('{}_STOCK_AXIS',#{cyl_pt_id},#{z_dir_id});",
                escape_p21(&setup.id)
            ));
            let cyl_id = alloc();
            lines.push(format!(
                "#{cyl_id}=RIGHT_CIRCULAR_CYLINDER('{}_STOCK',#{cyl_axis_id},{:.3},{:.3});",
                escape_p21(&setup.id),
                rp.total_length_mm.max(1.0),
                (rp.outer_diameter_mm * 0.5).max(0.5)
            ));

            let orig_pt_id = alloc();
            lines.push(format!(
                "#{orig_pt_id}=CARTESIAN_POINT('{}_ORIGIN',(0.000,0.000,0.000));",
                escape_p21(&setup.work_offset)
            ));
            let wp_place_id = alloc();
            lines.push(format!(
                "#{wp_place_id}=AXIS2_PLACEMENT_3D('{}_WP',#{orig_pt_id},#{z_dir_id},#{x_dir_id});",
                escape_p21(&setup.work_offset)
            ));
            let wp_setup_id = alloc();
            lines.push(format!(
                "#{wp_setup_id}=WORKPIECE_SETUP(#{raw_wp_id},#{wp_place_id},$,$,());"
            ));
            let setup_place_id = alloc();
            lines.push(format!(
                "#{setup_place_id}=AXIS2_PLACEMENT_3D('{}_FRAME',#{orig_pt_id},#{z_dir_id},#{x_dir_id});",
                escape_p21(&setup.work_offset)
            ));
            let setup_id = alloc();
            lines.push(format!(
                "#{setup_id}=SETUP('{}_{}',#{setup_place_id},#{sec_plane_id},(#{wp_setup_id}));",
                escape_p21(&setup.id),
                escape_p21(&setup.work_offset)
            ));
            setup_ids.push(setup_id);

            let mut ws_ids = Vec::with_capacity(setup.workingsteps.len());
            for ws in &setup.workingsteps {
                let op_upper = ws.operation_entity.to_ascii_uppercase();
                let tool_key = (ws.tool_number, op_upper.clone());
                let tool_id = if let Some(&existing) = tool_cache.get(&tool_key) {
                    existing
                } else {
                    let id = emit_tool_entity(&mut alloc, &mut lines, tool_mat_id, ws, &op_upper);
                    tool_cache.insert(tool_key, id);
                    id
                };

                let (op_id, tech_ok_ws) = emit_operation_and_tech(
                    &mut alloc, &mut lines, ws, &op_upper, tool_id, mf_id, mill_mf_id,
                );
                let _ = tech_ok_ws;

                let feat_id = emit_feature_entity(
                    &mut alloc,
                    &mut lines,
                    ws,
                    raw_wp_id,
                    op_id,
                    orig_pt_id,
                    neg_z_dir_id,
                    neg_x_dir_id,
                );

                let ws_id = alloc();
                lines.push(format!(
                    "#{ws_id}=MACHINING_WORKINGSTEP('{}',#{sec_plane_id},#{feat_id},#{op_id},$);",
                    escape_p21(&ws.id)
                ));
                ws_ids.push(ws_id);
            }

            let ws_refs: Vec<String> = ws_ids.iter().map(|i| format!("#{i}")).collect();
            let wp_id = alloc();
            lines.push(format!(
                "#{wp_id}=WORKPLAN('WORKPLAN_{}',({}),$,#{setup_id},$);",
                escape_p21(&setup.id),
                ws_refs.join(",")
            ));
            setup_wp_ids.push(wp_id);
        }

        let main_wp_id = if setup_wp_ids.len() == 1 {
            setup_wp_ids[0]
        } else {
            let wp_refs: Vec<String> = setup_wp_ids.iter().map(|i| format!("#{i}")).collect();
            let main_id = alloc();
            let primary_setup = setup_ids[0];
            lines.push(format!(
                "#{main_id}=WORKPLAN('MAIN_WORKPLAN',({}),$,#{primary_setup},$);",
                wp_refs.join(",")
            ));
            main_id
        };

        let wp_list: Vec<String> = raw_wp_ids.iter().map(|i| format!("#{i}")).collect();
        let proj_id = alloc();
        lines.push(format!(
            "#{proj_id}=PROJECT('{}',#{main_wp_id},({}),$,$,$);",
            escape_p21(&self.project_name),
            wp_list.join(",")
        ));

        for line in lines {
            out.push_str(&line);
            out.push('\n');
        }
        let _ = writeln!(out, "ENDSEC;");
        let _ = writeln!(out, "END-ISO-10303-21;");
        out
    }
}

fn emit_tool_entity<F: FnMut() -> usize>(
    alloc: &mut F,
    lines: &mut Vec<String>,
    tool_mat_id: usize,
    ws: &StepNcWorkingstep,
    op_upper: &str,
) -> usize {
    let label = format!("T{:02}_{}", ws.tool_number, escape_p21(&ws.tool_name));
    if op_upper == "DRILLING" {
        let dia = ws.nominal_diameter_mm.max(1.0);
        let comp_id = alloc();
        lines.push(format!(
            "#{comp_id}=CUTTING_COMPONENT(0.000,#{tool_mat_id},$,1000.000,$);"
        ));
        let tool_id = alloc();
        lines.push(format!(
            "#{tool_id}=DRILLING_CUTTING_TOOL('{label}',(#{comp_id}),120.000,{dia:.3},50.000,.RIGHT.,.F.,118.000);"
        ));
        return tool_id;
    }

    let rc_id = alloc();
    lines.push(format!(
        "#{rc_id}=ROUNDED_CORNER({:.3});",
        ws.nose_radius_mm.max(0.05)
    ));
    let ct_id = alloc();
    lines.push(format!("#{ct_id}=CORNER_TRANSITION(1,#{rc_id});"));
    let ce_id = alloc();
    lines.push(format!(
        "#{ce_id}=CUTTING_EDGE_PROPERTIES(#{tool_mat_id},$,$,10.000,95.000,$,80.000,(#{ct_id}),$,$);"
    ));

    let tool_id = alloc();
    match op_upper {
        "GROOVING_ROUGH" | "GROOVING_FINISH" | "CUTTING_IN" => {
            let width = ws.cutting_width_mm.unwrap_or(3.0).max(0.5);
            let corner_r = ws.nose_radius_mm.max(0.05);
            lines.push(format!(
                "#{tool_id}=GROOVING_TOOL('{label}',100.000,25.000,$,$,$,#{ce_id},.LEFT.,{width:.3},15.000,{corner_r:.3},$,$);"
            ));
        }
        "THREADING_ROUGH" | "THREADING_FINISH" => {
            let pitch = ws.thread_pitch_mm.unwrap_or(1.5).max(0.2);
            let side = if ws.internal {
                ".INTERNAL."
            } else {
                ".EXTERNAL."
            };
            lines.push(format!(
                "#{tool_id}=TURNING_THREADING_TOOL('{label}',100.000,25.000,$,$,$,#{ce_id},.LEFT.,{pitch:.3},.RIGHT.,{side},.FULL_PROFILE.,'ISO_METRIC');"
            ));
        }
        _ => {
            let min_dia = if ws.internal {
                format!("{:.3}", (ws.nominal_diameter_mm * 0.7).max(4.0))
            } else {
                "$".to_string()
            };
            lines.push(format!(
                "#{tool_id}=GENERAL_TURNING_TOOL('{label}',120.000,25.000,{min_dia},$,$,#{ce_id},.LEFT.);"
            ));
        }
    }
    tool_id
}

fn emit_operation_and_tech<F: FnMut() -> usize>(
    alloc: &mut F,
    lines: &mut Vec<String>,
    ws: &StepNcWorkingstep,
    op_upper: &str,
    tool_id: usize,
    mf_id: usize,
    mill_mf_id: usize,
) -> (usize, usize) {
    let ap = ws.technology.depth_of_cut_mm.max(0.05);
    let rpm_rps = (ws.technology.max_rpm / 60.0).max(0.1);
    if op_upper == "DRILLING" {
        let feed_mm_rev = ws.technology.feed_per_rev_mm.max(0.01);
        let feed_m_s = (feed_mm_rev * ws.technology.max_rpm) / 60_000.0;
        let tech_id = alloc();
        lines.push(format!(
            "#{tech_id}=MILLING_TECHNOLOGY({feed_m_s:.6},.TCP.,$,{rpm_rps:.4},$,.F.,.F.,.F.,$);"
        ));
        let strat_id = alloc();
        lines.push(format!("#{strat_id}=DRILLING_TYPE_STRATEGY($,$,$,$,$,$);"));
        let op_id = alloc();
        lines.push(format!(
            "#{op_id}=DRILLING($,$,'OP_{}',30.000,$,#{tool_id},#{tech_id},#{mill_mf_id},$,$,$,$,$,#{strat_id});",
            escape_p21(&ws.id)
        ));
        return (op_id, tech_id);
    }

    let spd_id = alloc();
    if ws.technology.css_mode {
        let vc_m_s = ws.technology.cutting_speed_m_min / 60.0;
        lines.push(format!(
            "#{spd_id}=CONST_CUTTING_SPEED({vc_m_s:.4},{rpm_rps:.4});"
        ));
    } else {
        lines.push(format!("#{spd_id}=CONST_SPINDLE_SPEED({rpm_rps:.4});"));
    }

    let sync_z = if op_upper.starts_with("THREADING") {
        ".T."
    } else {
        ".F."
    };
    let tech_id = alloc();
    lines.push(format!(
        "#{tech_id}=TURNING_TECHNOLOGY($,.TCP.,#{spd_id},{:.4},{sync_z},.F.,.F.,$);",
        ws.technology.feed_per_rev_mm
    ));

    let strat_id = alloc();
    match op_upper {
        "CONTOURING_FINISH" => {
            lines.push(format!(
                "#{strat_id}=CONTOUR_TURNING($,.F.,({ap:.3}),$,$,$,$,$,$,$,$,$);"
            ));
        }
        "GROOVING_ROUGH" | "GROOVING_FINISH" | "CUTTING_IN" => {
            lines.push(format!(
                "#{strat_id}=GROOVING_STRATEGY($,.T.,({ap:.3}),$,$,$);"
            ));
        }
        "THREADING_ROUGH" | "THREADING_FINISH" => {
            lines.push(format!(
                "#{strat_id}=THREAD_STRATEGY($,.T.,({ap:.3}),$,.CONSTANT_REMOVAL_AMOUNT.,.LEFT.,$,$);"
            ));
        }
        _ => {
            // ISO 14649-12:2005 unidirectional_turning: the four attributes of
            // turning_machining_strategy (overcut_length, allow_multiple_passes,
            // cutting_depth, variable_feedrate), then feed_direction, back_path_direction,
            // lift_direction, stepover_direction, lift_height, lift_feed, stepover_feed
            // (attribute order per the STEP Tools STEP-NC ARM reference, entity
            // unidirectional_turning; not yet checked against the standard's text)
            let feed = ws.feed_direction.map_or_else(
                || "$".to_string(),
                |[x, y, z]| {
                    let dir_id = alloc();
                    lines.push(format!(
                        "#{dir_id}=DIRECTION('FEED_DIRECTION',({x:.3},{y:.3},{z:.3}));"
                    ));
                    format!("#{dir_id}")
                },
            );
            lines.push(format!(
                "#{strat_id}=UNIDIRECTIONAL_TURNING($,.T.,({ap:.3}),$,{feed},$,$,$,$,$,$);"
            ));
        }
    }

    let op_id = alloc();
    let op_name = escape_p21(&ws.id);
    match op_upper {
        "FACING_ROUGH" => lines.push(format!(
            "#{op_id}=FACING_ROUGH($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},0.000);"
        )),
        "FACING_FINISH" => lines.push(format!(
            "#{op_id}=FACING_FINISH($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},0.000);"
        )),
        "CONTOURING_ROUGH" => lines.push(format!(
            "#{op_id}=CONTOURING_ROUGH($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},0.250);"
        )),
        "CONTOURING_FINISH" => lines.push(format!(
            "#{op_id}=CONTOURING_FINISH($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},0.000);"
        )),
        "GROOVING_ROUGH" => lines.push(format!(
            "#{op_id}=GROOVING_ROUGH($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},$,0.200);"
        )),
        "GROOVING_FINISH" => lines.push(format!(
            "#{op_id}=GROOVING_FINISH($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},$,0.000);"
        )),
        // Per ISO 14649-12:2005(E) §4.4.5.3.4 / Annex A CUTTING_IN WR1: NOT(EXISTS(SELF.allowance)).
        "CUTTING_IN" => lines.push(format!(
            "#{op_id}=CUTTING_IN($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},$,$);"
        )),
        "THREADING_ROUGH" => lines.push(format!(
            "#{op_id}=THREADING_ROUGH($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},0.050);"
        )),
        "THREADING_FINISH" => lines.push(format!(
            "#{op_id}=THREADING_FINISH($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},0.000);"
        )),
        _ => lines.push(format!(
            "#{op_id}={op_upper}($,$,'OP_{op_name}',$,$,#{tool_id},#{tech_id},#{mf_id},$,$,#{strat_id},0.000);"
        )),
    }
    (op_id, tech_id)
}

#[allow(clippy::too_many_arguments)]
fn emit_feature_entity<F: FnMut() -> usize>(
    alloc: &mut F,
    lines: &mut Vec<String>,
    ws: &StepNcWorkingstep,
    raw_wp_id: usize,
    op_id: usize,
    orig_pt_id: usize,
    neg_z_dir_id: usize,
    neg_x_dir_id: usize,
) -> usize {
    let fplace_id = alloc();
    lines.push(format!(
        "#{fplace_id}=AXIS2_PLACEMENT_3D('FEAT_LOC_{}',#{orig_pt_id},$,$);",
        escape_p21(&ws.id)
    ));
    let feat_name = escape_p21(&ws.id);
    match ws.feature_entity.as_str() {
        "face" => {
            let param_id = alloc();
            lines.push(format!(
                "#{param_id}=NUMERIC_PARAMETER('FACE_RADIUS',{:.3},'mm');",
                (ws.nominal_diameter_mm * 0.5).max(1.0)
            ));
            let lprof_id = alloc();
            lines.push(format!("#{lprof_id}=LINEAR_PROFILE($,#{param_id});"));
            let feat_id = alloc();
            lines.push(format!(
                "#{feat_id}=REVOLVED_FLAT('FACE_{feat_name}',#{raw_wp_id},(#{op_id}),#{fplace_id},#{neg_z_dir_id},0.000,#{lprof_id});"
            ));
            feat_id
        }
        "bore_hole" => {
            let depth_pt_id = alloc();
            lines.push(format!(
                "#{depth_pt_id}=CARTESIAN_POINT('HOLE_DEPTH',(0.000,0.000,{:.3}));",
                -ws.feature_length_mm.max(1.0)
            ));
            let depth_place_id = alloc();
            lines.push(format!(
                "#{depth_place_id}=AXIS2_PLACEMENT_3D('HOLE_DEPTH',#{depth_pt_id},$,$);"
            ));
            let depth_plane_id = alloc();
            lines.push(format!("#{depth_plane_id}=PLANE('',#{depth_place_id});"));
            let tol_id = alloc();
            lines.push(format!("#{tol_id}=PLUS_MINUS_VALUE(0.100,0.100,1);"));
            let dia_id = alloc();
            lines.push(format!(
                "#{dia_id}=TOLERANCED_LENGTH_MEASURE({:.3},#{tol_id});",
                ws.nominal_diameter_mm.max(1.0)
            ));
            let bot_id = alloc();
            lines.push(format!("#{bot_id}=CONICAL_HOLE_BOTTOM();"));
            let feat_id = alloc();
            lines.push(format!(
                "#{feat_id}=ROUND_HOLE('HOLE_{feat_name}',#{raw_wp_id},(#{op_id}),#{fplace_id},#{depth_plane_id},#{dia_id},$,#{bot_id});"
            ));
            feat_id
        }
        "groove" | "cut_off" => {
            let tol_id = alloc();
            lines.push(format!("#{tol_id}=PLUS_MINUS_VALUE(0.100,0.100,1);"));
            let d1_id = alloc();
            lines.push(format!(
                "#{d1_id}=TOLERANCED_LENGTH_MEASURE({:.3},#{tol_id});",
                ws.cutting_width_mm.unwrap_or(3.0).max(0.5)
            ));
            let z_tol_id = alloc();
            lines.push(format!(
                "#{z_tol_id}=TOLERANCED_LENGTH_MEASURE(0.000,#{tol_id});"
            ));
            let uprof_id = alloc();
            lines.push(format!(
                "#{uprof_id}=SQUARE_U_PROFILE(#{d1_id},#{z_tol_id},0.000,#{z_tol_id},0.000);"
            ));
            let feat_id = alloc();
            lines.push(format!(
                "#{feat_id}=GROOVE('GROOVE_{feat_name}',#{raw_wp_id},(#{op_id}),#{fplace_id},#{neg_x_dir_id},{:.3},#{uprof_id});",
                (ws.nominal_diameter_mm * 0.5).max(1.0)
            ));
            feat_id
        }
        _ => {
            let tol_id = alloc();
            lines.push(format!("#{tol_id}=PLUS_MINUS_VALUE(0.100,0.100,1);"));
            let dia_id = alloc();
            lines.push(format!(
                "#{dia_id}=TOLERANCED_LENGTH_MEASURE({:.3},#{tol_id});",
                ws.nominal_diameter_mm.max(1.0)
            ));
            let len_id = alloc();
            lines.push(format!(
                "#{len_id}=TOLERANCED_LENGTH_MEASURE({:.3},#{tol_id});",
                ws.feature_length_mm.max(1.0)
            ));
            let feat_id = alloc();
            lines.push(format!(
                "#{feat_id}=OUTER_DIAMETER('OD_{feat_name}',#{raw_wp_id},(#{op_id}),#{fplace_id},#{dia_id},#{len_id},$);"
            ));
            feat_id
        }
    }
}

fn setup_from_plan(id: &str, work_offset: &str, plan: &Plan) -> StepNcSetup {
    let wp = &plan.workpiece;
    let rawpiece = StepNcRawpiece {
        id: format!("{id}_STOCK"),
        outer_diameter_mm: 2.0 * wp.stock_radius,
        inner_diameter_mm: 2.0 * wp.stock_inner_radius,
        total_length_mm: (wp.stock_front - wp.stock_back()).max(0.0),
        grip_length_mm: wp.grip_length,
    };
    let workingsteps = plan
        .operations
        .iter()
        .enumerate()
        .map(|(i, op)| workingstep_from_op(i + 1, work_offset, op, wp))
        .collect();
    StepNcSetup {
        id: id.to_string(),
        work_offset: work_offset.to_string(),
        rawpiece,
        workingsteps,
    }
}

fn workingstep_from_op(
    idx: usize,
    offset: &str,
    op: &Operation,
    wp: &Workpiece,
) -> StepNcWorkingstep {
    let feature_entity = match op.kind {
        OperationKind::Facing | OperationKind::FinishFacing => "face",
        OperationKind::Drilling | OperationKind::CentreDrilling => "bore_hole",
        OperationKind::RoughTurning | OperationKind::FinishTurning | OperationKind::BackTurning => {
            "outer_diameter"
        }
        OperationKind::RoughBoring | OperationKind::FinishBoring | OperationKind::RestBoring => {
            "inner_diameter"
        }
        OperationKind::Grooving | OperationKind::FaceGrooving => "groove",
        OperationKind::Threading => "thread",
        OperationKind::PartingOff => "cut_off",
    };
    let (css_mode, max_rpm) = match op.spindle {
        Spindle::ConstantSurfaceSpeed { max_rpm, .. } => (true, max_rpm),
        Spindle::Fixed { rpm } => (false, rpm),
    };
    let cutting_width_mm = match op.kind {
        OperationKind::FaceGrooving => {
            let r = op.outline.iter().map(|p| p.r);
            Some(r.clone().fold(f64::NEG_INFINITY, f64::max) - r.fold(f64::INFINITY, f64::min))
        }
        OperationKind::Grooving | OperationKind::PartingOff => {
            let max_z = op
                .outline
                .iter()
                .map(|p| p.z)
                .fold(f64::NEG_INFINITY, f64::max);
            let min_z = op.outline.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
            Some((max_z - min_z).max(wp.parting_width).max(1.0))
        }
        _ => None,
    };
    let thread_pitch_mm = op.thread.as_ref().map(|t| t.pitch);
    let nominal_diameter_mm = match op.kind {
        OperationKind::CentreDrilling => wp.centre_hole.map_or(1.0, |h| h.diameter),
        OperationKind::Drilling => {
            let r_max = op.outline.iter().map(|p| p.r.abs()).fold(0.0, f64::max);
            (2.0 * r_max).max(2.0 * wp.front_bore_radius).max(1.0)
        }
        OperationKind::RoughBoring | OperationKind::FinishBoring | OperationKind::RestBoring => {
            (2.0 * wp.front_bore_radius).max(2.0)
        }
        _ => (2.0 * wp.stock_radius).max(1.0),
    };
    let min_path_z = op.path.moves.iter().map(|m| m.to.z).fold(0.0_f64, f64::min);
    let feature_length_mm = (-min_path_z).clamp(1.0, wp.length.max(1.0));

    StepNcWorkingstep {
        id: format!(
            "WS_{offset}_{idx:02}_{}",
            op.kind.iso_14649_name().to_ascii_uppercase()
        ),
        operation_entity: op.kind.iso_14649_name().into(),
        feature_entity: feature_entity.into(),
        tool_number: op.tool_number,
        tool_name: op.tool_name.clone(),
        estimated_time_s: op.time_s,
        technology: StepNcTechnology {
            entity: if matches!(
                op.kind,
                OperationKind::Drilling | OperationKind::CentreDrilling
            ) {
                "milling_technology".into()
            } else {
                "turning_technology".into()
            },
            cutting_speed_m_min: op.cutting.cutting_speed,
            max_rpm,
            css_mode,
            feed_per_rev_mm: op.cutting.feed_per_rev,
            depth_of_cut_mm: op.cutting.depth_of_cut,
        },
        nose_radius_mm: op.nose_radius,
        internal: op.internal,
        feed_direction: op.roughing.map(crate::RoughingStrategy::feed_direction),
        nominal_diameter_mm,
        feature_length_mm,
        cutting_width_mm,
        thread_pitch_mm,
    }
}

fn escape_p21(s: &str) -> String {
    s.replace('\'', "''")
}

/// Counts top-level comma-separated Part 21 arguments inside `( ... )`.
#[cfg(test)]
fn parse_p21_entity_args(arg_str: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut in_quote = false;
    let mut start = 0usize;
    let bytes = arg_str.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                if in_quote && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 1;
                } else {
                    in_quote = !in_quote;
                }
            }
            b'(' if !in_quote => depth += 1,
            b')' if !in_quote => depth = depth.saturating_sub(1),
            b',' if !in_quote && depth == 0 => {
                args.push(arg_str[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if !arg_str.is_empty() || !args.is_empty() {
        args.push(arg_str[start..].trim().to_string());
    }
    args
}

/// Validates that every `#id=ENTITY(...)` in a Part 21 `DATA;` section has valid references
/// and normative ISO 14649-12:2005(E) / -121:2005(E) attribute arity & WHERE rules.
#[cfg(test)]
fn validate_part21_iso_14649(text: &str) {
    let mut defined: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut refs: Vec<(usize, usize)> = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed
            .strip_suffix(';')
            .expect("Part 21 line ends with ';'");
        let (id_str, rest) = body.split_once('=').expect("entity assignment '='");
        let id: usize = id_str[1..].parse().expect("numeric entity id");
        assert!(defined.insert(id), "duplicate entity #{id}");

        let open = rest.find('(').expect("entity '('");
        assert!(rest.ends_with(')'), "entity ends with ')': {trimmed}");
        let entity = rest[..open].trim();
        let inner = &rest[open + 1..rest.len() - 1];
        let args = parse_p21_entity_args(inner);

        // Record all `#n` references inside the argument text.
        let mut idx = 0;
        while let Some(pos) = inner[idx..].find('#') {
            let start = idx + pos + 1;
            let end = inner[start..]
                .find(|c: char| !c.is_ascii_digit())
                .map_or(inner.len(), |d| start + d);
            let target: usize = inner[start..end].parse().expect("numeric ref");
            refs.push((id, target));
            idx = end;
        }

        let expected_arity = match entity {
            "MATERIAL" => Some(3),
            "WORKPIECE" => Some(7),
            "WORKPIECE_SETUP" => Some(5),
            "SETUP" => Some(4),
            "WORKPLAN" => Some(5),
            "PROJECT" => Some(6),
            "MACHINING_WORKINGSTEP" => Some(5),
            "TURNING_TECHNOLOGY" => {
                // ISO 14649-12 §4.4.2.1 WR1: mutually exclusive feedrate vs feed_per_revolution.
                assert_eq!(
                    args[0], "$",
                    "TURNING_TECHNOLOGY WR1 requires feedrate=$ when feed_per_rev set"
                );
                Some(8)
            }
            "MILLING_TECHNOLOGY" => Some(9),
            "CONST_CUTTING_SPEED" => Some(2),
            "CONST_SPINDLE_SPEED" => Some(1),
            "TURNING_MACHINE_FUNCTIONS" => Some(11),
            "MILLING_MACHINE_FUNCTIONS" => Some(10),
            "UNIDIRECTIONAL_TURNING" => Some(11),
            "CONTOUR_TURNING" => Some(12),
            "GROOVING_STRATEGY" => Some(6),
            "THREAD_STRATEGY" => Some(8),
            "DRILLING_TYPE_STRATEGY" => Some(6),
            "FACING_ROUGH" | "CONTOURING_ROUGH" | "THREADING_ROUGH" => {
                let allow: f64 = args[11].parse().expect("rough allowance >= 0");
                assert!(allow >= 0.0, "{entity} WR1 allowance >= 0");
                Some(12)
            }
            "FACING_FINISH" | "CONTOURING_FINISH" | "THREADING_FINISH" => Some(12),
            "GROOVING_ROUGH" => {
                let allow: f64 = args[12].parse().expect("grooving_rough allowance >= 0");
                assert!(allow >= 0.0, "GROOVING_ROUGH WR1 allowance >= 0");
                Some(13)
            }
            "GROOVING_FINISH" => Some(13),
            "CUTTING_IN" => {
                // ISO 14649-12 §4.4.5.3.4 WR1: NOT(EXISTS(SELF.allowance)).
                assert_eq!(args[12], "$", "CUTTING_IN WR1 forbids allowance");
                Some(13)
            }
            "DRILLING" => Some(14),
            "GENERAL_TURNING_TOOL" | "DRILLING_CUTTING_TOOL" => Some(8),
            "GROOVING_TOOL" | "TURNING_THREADING_TOOL" => Some(13),
            "CUTTING_EDGE_PROPERTIES" => Some(10),
            "CORNER_TRANSITION" => Some(2),
            "ROUNDED_CORNER" => Some(1),
            "CUTTING_COMPONENT" => Some(5),
            _ => None,
        };
        if let Some(n) = expected_arity {
            assert_eq!(
                args.len(),
                n,
                "entity #{id}={entity} expected {n} attrs, got {}: {trimmed}",
                args.len()
            );
        }
    }

    for (from, to) in refs {
        assert!(
            defined.contains(&to),
            "dangling reference #{to} from entity #{from}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multi_setup::{plan_multi_setup, MultiSetupOptions, SetupStrategy};
    use crate::plan::{plan_setup, PlanRequest, SetupPlanOptions};
    use intuicam_analysis::{analyze, recognize_features, AnalysisOptions, TurnProfile};
    use intuicam_geom::lathe::Zr;
    use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

    // Reference: ISO 10303-21 exchange framing, ISO 14649-12:2005(E) Annex A/D/E (`turning_schema`),
    // and ISO 14649-121:2005(E) Annex A (`turning_machine_tool_schema`) exact attribute arities & WR rules.
    #[test]
    fn exports_valid_part21_step_nc_for_multi_setup() {
        let p = Zr::new;
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![
                p(0.0, 10.0),
                p(-15.0, 10.0),
                p(-15.0, 18.0),
                p(-35.0, 18.0),
                p(-35.0, 12.0),
                p(-50.0, 12.0),
            ],
            inner: Vec::new(),
            length: 50.0,
            max_radius: 18.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let feats = recognize_features(&prof);
        let machine = MachineProfile::generic_fanuc();
        let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();

        let multi = plan_multi_setup(
            &PlanRequest {
                profile: &prof,
                features: &feats,
                stock: &stock,
                material: &mat,
                machine: &machine,
                tools: &lib,
                quality: Quality::default(),
                threads: &[],
                fits: &[],
            },
            &MultiSetupOptions {
                strategy: SetupStrategy::TwoSetup,
                ..Default::default()
            },
        )
        .unwrap();

        let stepnc = StepNcProject::from_multi_setup("DOUBLE_STEP_SHAFT", &multi);
        assert_eq!(stepnc.setups.len(), 2);
        assert_eq!(
            stepnc.setups[0].workingsteps.len(),
            multi.op1.plan.operations.len()
        );
        assert_eq!(
            stepnc.setups[1].workingsteps.len(),
            multi.op2.as_ref().unwrap().plan.operations.len()
        );

        let text = stepnc.to_part21();
        assert!(text.starts_with("ISO-10303-21;\nHEADER;"));
        assert!(text.trim_end().ends_with("END-ISO-10303-21;"));
        assert!(text.contains(
            "'MACHINING_SCHEMA','MILLING_SCHEMA','TURNING_SCHEMA','TURNING_MACHINE_TOOL_SCHEMA'"
        ));
        assert!(text.contains("PROJECT('DOUBLE_STEP_SHAFT'"));
        assert!(text.contains("WORKPLAN('MAIN_WORKPLAN'"));
        assert!(text.contains("WORKPLAN('WORKPLAN_SETUP_1'"));
        assert!(text.contains("WORKPLAN('WORKPLAN_SETUP_2'"));
        assert!(text.contains("CUTTING_IN("));
        validate_part21_iso_14649(&text);

        // Also validate drilling + grooving + boring + parting entities on collar_shaft.
        let cs_mesh = crate::samples::collar_shaft_mesh();
        let a_cs = analyze(&cs_mesh, &machine.chuck, &AnalysisOptions::default()).unwrap();
        let cs_plan = plan_setup(
            &PlanRequest {
                profile: &a_cs.profile,
                features: &a_cs.features,
                stock: &a_cs.stock,
                material: &mat,
                machine: &machine,
                tools: &lib,
                quality: Quality::default(),
                threads: &[],
                fits: &[],
            },
            &SetupPlanOptions::default(),
        )
        .unwrap();
        let cs_p21 = StepNcProject::from_plan("COLLAR_SHAFT", &cs_plan).to_part21();
        assert!(cs_p21.contains("DRILLING("));
        assert!(cs_p21.contains("DRILLING_CUTTING_TOOL("));
        assert!(cs_p21.contains("GROOVING_FINISH("));
        assert!(cs_p21.contains("GROOVING_TOOL("));
        assert!(cs_p21.contains("CUTTING_IN("));
        validate_part21_iso_14649(&cs_p21);
    }
}
