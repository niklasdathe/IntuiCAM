//! ISO 14649-12:2005(E) / ISO 14649-121:2005(E) (STEP-NC turning) workingstep exchange
//! model and ISO 10303-21 Part 21 writer.
//!
//! What the file says about the part comes from the part: the sizes from its profile as
//! modelled, the tolerances from the job (ISO 286 classes, drawing limits, else the general
//! tolerance), the material from the job. A step whose surfaces are not known is written as
//! a `toolpath_feature`, which carries no size, and a value this crate does not have is left
//! out (`$`) and named in the file's header. Edges the job breaks or chamfers beyond the
//! model are not in the file.
//!
//! References:
//! - ISO 14649-10:2004(E) §4.2.1.1 (`toleranced_length_measure`, `plus_minus_value`,
//!   `limits_and_fits`), §4.4.1 (`workpiece`, `material`).
//! - ISO 14649-12:2005(E) §4.2 (turning features; bores are the `round_hole` of part 10,
//!   §4.2.1), Annex A, D, E.
//! - ISO 14649-121:2005(E) Annex A (`turning_machine_tool_schema`).
//! - ISO 10303-21 Part 21 exchange structure framing.
//! - Attribute order of `round_hole`, `conical_hole_bottom`, `toolpath_feature`,
//!   `general_profile` and `cutting_edge_properties`: STEP Tools' STEP-NC ARM reference,
//!   **unverified** against the text of ISO 14649.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use intuicam_analysis::features::Side;
use intuicam_analysis::{recognize_features, Feature, FeatureKind, TurnProfile};
use intuicam_geom::lathe::{point_segment_distance, Zr};
use intuicam_tooling::{DrillMaterial, Material, Quality, Tool, ToolKind, ToolLibrary};
use serde::{Deserialize, Serialize};

use crate::dimension::{
    diameter_zone, general_zone, overlaps_thread_zone, ToleranceSource, ToleranceZone,
};
use crate::fit::FitRequest;
use crate::multi_setup::{reverse_turn_profile, MultiSetupPlan};
use crate::path::Spindle;
use crate::plan::{Operation, OperationKind, Plan};

/// What the job says about the part, for the features of the file.
#[derive(Debug, Clone, Copy)]
pub struct StepNcPart<'a> {
    /// The part as modelled, in the first setup's coordinates.
    pub profile: &'a TurnProfile,
    /// Its material.
    pub material: &'a Material,
    /// General tolerance.
    pub quality: Quality,
    /// Tolerances on single cylinders, in the first setup's coordinates.
    pub fits: &'a [FitRequest],
    /// The library the plan's tools are from.
    pub tools: &'a ToolLibrary,
}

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

/// A size with its tolerance (ISO 14649-10 `toleranced_length_measure`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepNcSize {
    /// Theoretical size (mm).
    pub size_mm: f64,
    /// Its tolerance.
    pub tolerance: StepNcTolerance,
}

/// ISO 14649-10 §4.2.1.1.1 `tolerance_select`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StepNcTolerance {
    /// `plus_minus_value`: `upper_mm` is added to the size, `lower_mm` taken from it; the
    /// standard allows only values above 0 for either.
    PlusMinus {
        /// Added for the largest allowed size (mm).
        upper_mm: f64,
        /// Taken off for the smallest allowed size (mm).
        lower_mm: f64,
    },
    /// `limits_and_fits` (ISO 286).
    Fit {
        /// Fundamental deviation (mm, ISO 286-1): the limit nearer to the nominal size.
        deviation_mm: f64,
        /// Standard tolerance grade (`6` for IT6).
        grade: u8,
        /// `true` for a hole, `false` for a shaft.
        hole: bool,
    },
}

impl StepNcSize {
    /// The zone as ISO 14649-10 can say it. Drawing limits that lie on one side of the
    /// nominal size have no `plus_minus_value` (both of its values are above 0): they are
    /// written about the middle of the zone, which gives the same limits.
    fn from_zone(z: &ToleranceZone) -> Self {
        let (lo, hi) = (z.lower_dev_mm, z.upper_dev_mm);
        let plus_minus = |size_mm: f64, upper_mm: f64, lower_mm: f64| Self {
            size_mm,
            tolerance: StepNcTolerance::PlusMinus { upper_mm, lower_mm },
        };
        match &z.source {
            // js and JS have no fundamental deviation: they lie evenly about the size
            ToleranceSource::Iso286(c) if (lo + hi).abs() > 1e-9 => Self {
                size_mm: z.nominal_mm,
                tolerance: StepNcTolerance::Fit {
                    deviation_mm: if lo.abs() < hi.abs() { lo } else { hi },
                    grade: c.grade,
                    hole: c.is_hole(),
                },
            },
            _ if lo < 0.0 && hi > 0.0 => plus_minus(z.nominal_mm, hi, -lo),
            _ => {
                let half = (hi - lo) / 2.0;
                plus_minus(z.nominal_mm + (lo + hi) / 2.0, half, half)
            }
        }
    }
}

/// How a bore ends (ISO 14649-10 `hole_bottom_condition`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum StepNcHoleBottom {
    /// It runs out of the part or into a wider or narrower stretch.
    Through,
    /// A flat bottom or shoulder.
    Flat,
    /// A cone, as a drill leaves it.
    Conical {
        /// Full angle at the tip (degrees).
        tip_angle_deg: f64,
    },
}

/// A surface of the part, or a stretch of its contour, with its true sizes. Coordinates
/// `(z, r)` are the setup's, work zero on the front face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StepNcShape {
    /// An outside cylinder: `outer_diameter`.
    OuterDiameter {
        /// Diameter.
        diameter: StepNcSize,
        /// Length along the axis.
        length: StepNcSize,
        /// Its front end (mm).
        z_front: f64,
    },
    /// A bore: `round_hole`.
    RoundHole {
        /// Diameter.
        diameter: StepNcSize,
        /// Its front end (mm).
        z_front: f64,
        /// Its back end, a drill point not included (mm).
        z_back: f64,
        /// How it ends.
        bottom: StepNcHoleBottom,
    },
    /// An end face: `revolved_flat`.
    Face {
        /// Where it is (mm).
        z: f64,
        /// Inner radius (mm), 0 when it reaches the axis.
        r_inner: f64,
        /// Outer radius (mm).
        r_outer: f64,
        /// `true` when it looks away from the chuck.
        front: bool,
    },
    /// A groove with its walls: `groove`.
    Groove {
        /// Its section.
        profile: Vec<Zr>,
        /// Direction `[x, z]` the chips leave it.
        open: [f64; 2],
    },
    /// A stretch of the part's contour: `general_revolution`.
    Contour {
        /// The stretch, front to back.
        profile: Vec<Zr>,
        /// `true` inside the bore.
        internal: bool,
    },
    /// Only where the tool goes, since the surface is not one the model has:
    /// `toolpath_feature`. No size.
    Toolpath {
        /// The deepest point of the path along the axis (mm).
        z: f64,
    },
}

/// One feature of a setup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepNcFeature {
    /// Name, unique in its setup.
    pub id: String,
    /// Surface and sizes.
    pub shape: StepNcShape,
    /// The workingsteps (indices in [`StepNcSetup::workingsteps`]) that cut it.
    pub steps: Vec<usize>,
}

/// One ISO 14649-12 / -121 machining workingstep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepNcWorkingstep {
    /// Unique workingstep identifier (e.g. `"WS_G54_01_FACING_ROUGH"`).
    pub id: String,
    /// ISO 14649-12 / -10 operation entity (`facing_rough`, `contouring_rough`, `cutting_in`, ...).
    pub operation_entity: String,
    /// Index of its feature in [`StepNcSetup::features`].
    pub feature: usize,
    /// The tool's identifier in the library.
    pub tool_id: String,
    /// Controller tool station number (`T`).
    pub tool_number: u32,
    /// Tool identifier / designation.
    pub tool_name: String,
    /// Planned cycle time for this workingstep (s).
    pub estimated_time_s: f64,
    /// Associated cutting technology.
    pub technology: StepNcTechnology,
    /// Corner / nose radius (mm) or 0.0 for drills.
    pub nose_radius_mm: f64,
    /// `true` when operating inside a bore.
    pub internal: bool,
    /// Material the step leaves on the part (mm), measured between path and part.
    pub allowance_mm: f64,
    /// Thread pitch for single-point threading operations (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_pitch_mm: Option<f64>,
    /// Feed direction `(x, y, z)` of a roughing strategy
    /// ([`crate::RoughingStrategy::feed_direction`]): the `feed_direction` of its
    /// `unidirectional_turning`.
    #[serde(skip_serializing_if = "Option::is_none")]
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
    /// Its front end (mm, setup coordinates).
    pub z_front_mm: f64,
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
    /// z (mm) in front of the bar where the tools are changed: the security plane.
    pub security_z_mm: f64,
    /// The features its steps cut.
    pub features: Vec<StepNcFeature>,
    /// Ordered workingsteps inside this setup.
    pub workingsteps: Vec<StepNcWorkingstep>,
}

/// Complete ISO 14649 STEP-NC project exchange container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepNcProject {
    /// Project name.
    pub project_name: String,
    /// When the file is made (ISO 8601). Empty until the program that writes it sets it:
    /// this crate has no clock.
    pub created: String,
    /// The part's material.
    pub material: Material,
    /// The tools the steps use.
    pub tools: Vec<Tool>,
    /// Setups in execution order (1 for single-setup, 2 for flipped multi-setup).
    pub setups: Vec<StepNcSetup>,
}

/// Header line for the mandatory tool lengths this crate has no value for.
const NO_TOOL_LENGTHS: &str =
    "Left out as not known: functional_length and f_dimension of the turning tools, \
     overall_assembly_length of the drills";

impl StepNcProject {
    fn new(project_name: &str, part: &StepNcPart<'_>, setups: Vec<StepNcSetup>) -> Self {
        let used = |t: &&Tool| {
            let mut steps = setups.iter().flat_map(|s| &s.workingsteps);
            steps.any(|w| w.tool_id == t.id)
        };
        let tools = part.tools.tools.iter().filter(used).cloned().collect();
        Self {
            project_name: project_name.to_string(),
            created: String::new(),
            material: part.material.clone(),
            tools,
            setups,
        }
    }

    /// Builds an ISO 14649 workingstep model from a single [`Plan`] of `part`.
    #[must_use]
    pub fn from_plan(project_name: &str, plan: &Plan, part: &StepNcPart<'_>) -> Self {
        let setup = setup_from_plan("SETUP_G54", "G54", plan, part);
        Self::new(project_name, part, vec![setup])
    }

    /// Builds an ISO 14649 workingstep model from a [`MultiSetupPlan`] (preserving `G54` & `G55`).
    #[must_use]
    pub fn from_multi_setup(
        project_name: &str,
        multi: &MultiSetupPlan,
        part: &StepNcPart<'_>,
    ) -> Self {
        let offset = multi.op1.work_offset.g_code();
        let mut setups = vec![setup_from_plan("SETUP_1", offset, &multi.op1.plan, part)];
        if let Some(op2) = &multi.op2 {
            // the part turned end for end, and its tolerances with it
            let profile = reverse_turn_profile(part.profile);
            let length = part.profile.length;
            let fits: Vec<FitRequest> = part.fits.iter().map(|f| f.flipped(length)).collect();
            let turned = StepNcPart {
                profile: &profile,
                fits: &fits,
                ..*part
            };
            let offset = op2.work_offset.g_code();
            setups.push(setup_from_plan("SETUP_2", offset, &op2.plan, &turned));
        }
        Self::new(project_name, part, setups)
    }

    /// Exports the project as a normative ISO 10303-21 Part 21 file using ISO 14649-12:2005(E)
    /// Annex A/D/E and ISO 14649-121:2005(E) Annex A entities (`PROJECT`, `WORKPLAN`, `SETUP`,
    /// `WORKPIECE`, `WORKPIECE_SETUP`, `MACHINING_WORKINGSTEP`, `TURNING_TECHNOLOGY`,
    /// `TURNING_MACHINE_FUNCTIONS`, turning operations/strategies/tools).
    #[must_use]
    #[allow(clippy::too_many_lines)] // one file, written top to bottom
    pub fn to_part21(&self) -> String {
        let mut w = Writer::default();

        let mat = &self.material;
        let group = w.add(format!(
            "DESCRIPTIVE_PARAMETER('ISO 513 GROUP','{:?}')",
            mat.group
        ));
        let wp_mat = w.add(format!(
            "MATERIAL('INTUICAM MATERIAL LIBRARY','{}',(#{group}))",
            escape_p21(&mat.name)
        ));
        let mf = w.add("TURNING_MACHINE_FUNCTIONS(.T.,$,$,(),.F.,$,$,(),$,$,$)".into());
        let mill_mf = w.add("MILLING_MACHINE_FUNCTIONS(.T.,$,$,.F.,$,(),.F.,$,$,())".into());
        let z_dir = w.add("DIRECTION('Z_AXIS',(0.,0.,1.))".into());
        let x_dir = w.add("DIRECTION('X_AXIS',(1.,0.,0.))".into());
        let y_dir = w.add("DIRECTION('Y_AXIS',(0.,1.,0.))".into());
        let origin = w.add("CARTESIAN_POINT('ORIGIN',(0.,0.,0.))".into());
        // profiles are drawn in their own x-y plane: its x is the part's z, its y the
        // part's x (as ISO 14649-12 §4.2.3.3 turns the vee_profile)
        let profile_place = w.add(format!(
            "AXIS2_PLACEMENT_3D('PROFILE_PLANE',#{origin},#{y_dir},#{z_dir})"
        ));
        let frame = Frame {
            origin,
            profile_place,
            mf,
            mill_mf,
        };

        let mut part_ids = Vec::new();
        let mut setup_wp_ids = Vec::new();
        let mut setup_ids = Vec::new();
        // one entity per tool and kind of operation: a grooving tool is also a parting one
        let mut tool_cache: BTreeMap<(String, u32), usize> = BTreeMap::new();

        for setup in &self.setups {
            let id = escape_p21(&setup.id);
            let offset = escape_p21(&setup.work_offset);
            let rp = &setup.rawpiece;
            let back = w.point("STOCK_BACK", 0.0, rp.z_front_mm - rp.total_length_mm);
            let axis = w.add(format!(
                "AXIS1_PLACEMENT('{id}_STOCK_AXIS',#{back},#{z_dir})"
            ));
            let cylinder = w.add(format!(
                "RIGHT_CIRCULAR_CYLINDER('{id}_STOCK',#{axis},{},{})",
                num(rp.total_length_mm),
                num(rp.outer_diameter_mm * 0.5)
            ));
            let raw = w.add(format!(
                "WORKPIECE('{id}_RAW',#{wp_mat},$,$,$,#{cylinder},())"
            ));
            let part = w.add(format!("WORKPIECE('{id}_PART',#{wp_mat},$,#{raw},$,$,())"));
            part_ids.push(part);

            let sec_point = w.point("SECURITY_PLANE", 0.0, setup.security_z_mm);
            let sec_place = w.add(format!(
                "AXIS2_PLACEMENT_3D('{id}_SECURITY_PLANE',#{sec_point},#{z_dir},#{x_dir})"
            ));
            let sec_plane = w.add(format!("PLANE('{id}_SECURITY_PLANE',#{sec_place})"));
            let place = w.add(format!(
                "AXIS2_PLACEMENT_3D('{offset}_FRAME',#{origin},#{z_dir},#{x_dir})"
            ));
            let wp_setup = w.add(format!("WORKPIECE_SETUP(#{part},#{place},$,$,())"));
            let setup_id = w.add(format!(
                "SETUP('{id}_{offset}',#{place},#{sec_plane},(#{wp_setup}))"
            ));
            setup_ids.push(setup_id);

            let op_ids: Vec<usize> = setup
                .workingsteps
                .iter()
                .map(|ws| {
                    let tool = *tool_cache
                        .entry((ws.tool_id.clone(), ws.tool_number))
                        .or_insert_with(|| {
                            let tool = self.tools.iter().find(|t| t.id == ws.tool_id);
                            emit_tool(&mut w, ws, tool)
                        });
                    emit_operation(&mut w, ws, tool, &frame)
                })
                .collect();
            let feat_ids: Vec<usize> = setup
                .features
                .iter()
                .map(|f| {
                    let ops = f.steps.iter().map(|&s| op_ids[s]);
                    emit_feature(&mut w, f, part, &refs(ops), &frame)
                })
                .collect();
            let ws_ids: Vec<usize> = setup
                .workingsteps
                .iter()
                .zip(&op_ids)
                .map(|(ws, op)| {
                    w.add(format!(
                        "MACHINING_WORKINGSTEP('{}',#{sec_plane},#{},#{op},$)",
                        escape_p21(&ws.id),
                        feat_ids[ws.feature]
                    ))
                })
                .collect();
            setup_wp_ids.push(w.add(format!(
                "WORKPLAN('WORKPLAN_{id}',({}),$,#{setup_id},$)",
                refs(ws_ids)
            )));
        }

        let main = if setup_wp_ids.len() == 1 {
            setup_wp_ids[0]
        } else {
            w.add(format!(
                "WORKPLAN('MAIN_WORKPLAN',({}),$,#{},$)",
                refs(setup_wp_ids),
                setup_ids[0]
            ))
        };
        let name = escape_p21(&self.project_name);
        w.add(format!(
            "PROJECT('{name}',#{main},({}),$,$,$)",
            refs(part_ids)
        ));

        format!(
            "ISO-10303-21;\nHEADER;\n\
             FILE_DESCRIPTION(('ISO14649','IntuiCAM turning process plan','{NO_TOOL_LENGTHS}'),'2;1');\n\
             FILE_NAME('{name}.stpnc','{}',('IntuiCAM'),('IntuiCAM'),'','IntuiCAM','');\n\
             FILE_SCHEMA(('MACHINING_SCHEMA','MILLING_SCHEMA','TURNING_SCHEMA','TURNING_MACHINE_TOOL_SCHEMA'));\n\
             ENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n",
            escape_p21(&self.created),
            w.data
        )
    }
}

/// The entities of a Part 21 `DATA` section, numbered in the order they are added.
#[derive(Default)]
struct Writer {
    data: String,
    last: usize,
}

impl Writer {
    fn add(&mut self, entity: String) -> usize {
        self.last += 1;
        let _ = writeln!(self.data, "#{}={entity};", self.last);
        self.last
    }

    fn point(&mut self, name: &str, x: f64, z: f64) -> usize {
        self.add(format!(
            "CARTESIAN_POINT('{name}',({},0.,{}))",
            num(x),
            num(z)
        ))
    }

    /// The feature frame at `z` on the axis.
    fn place(&mut self, z: f64) -> usize {
        let p = self.point("FEATURE", 0.0, z);
        self.add(format!("AXIS2_PLACEMENT_3D('FEATURE',#{p},$,$)"))
    }

    fn plane(&mut self, z: f64) -> usize {
        let p = self.point("DEPTH", 0.0, z);
        let place = self.add(format!("AXIS2_PLACEMENT_3D('DEPTH',#{p},$,$)"));
        self.add(format!("PLANE('DEPTH',#{place})"))
    }

    fn size(&mut self, s: &StepNcSize) -> usize {
        let tol = match s.tolerance {
            StepNcTolerance::PlusMinus { upper_mm, lower_mm } => format!(
                "PLUS_MINUS_VALUE({},{},{DECIMALS})",
                num(upper_mm),
                num(lower_mm)
            ),
            StepNcTolerance::Fit {
                deviation_mm,
                grade,
                hole,
            } => format!(
                "LIMITS_AND_FITS({},{grade}.,{})",
                num(deviation_mm),
                if hole { ".HOLE." } else { ".SHAFT." }
            ),
        };
        let tol = self.add(tol);
        self.add(format!(
            "TOLERANCED_LENGTH_MEASURE({},#{tol})",
            num(s.size_mm)
        ))
    }

    /// An open profile through `pts`, in the profile plane.
    fn profile(&mut self, pts: &[Zr], place: usize) -> usize {
        let ids: Vec<usize> = pts
            .iter()
            .map(|p| {
                self.add(format!(
                    "CARTESIAN_POINT('PROFILE',({},{},0.))",
                    num(p.z),
                    num(p.r)
                ))
            })
            .collect();
        let line = self.add(format!("POLYLINE('PROFILE',({}))", refs(ids)));
        self.add(format!("GENERAL_PROFILE(#{place},#{line})"))
    }

    fn direction(&mut self, name: &str, [x, y, z]: [f64; 3]) -> usize {
        self.add(format!("DIRECTION('{name}',({x:.3},{y:.3},{z:.3}))"))
    }
}

/// Entities every setup uses.
struct Frame {
    origin: usize,
    profile_place: usize,
    mf: usize,
    mill_mf: usize,
}

/// Decimals (mm) of the sizes written: 0.1 µm, as fine as ISO 286 deviations are given.
const DECIMALS: usize = 4;

/// A length as Part 21 writes reals, never `-0.0000`.
fn num(v: f64) -> String {
    let s = format!("{v:.DECIMALS$}");
    if s.trim_start_matches(['-', '0', '.']).is_empty() {
        s.trim_start_matches('-').to_string()
    } else {
        s
    }
}

fn num_or_unset(v: Option<f64>) -> String {
    v.map_or_else(|| "$".to_string(), num)
}

fn refs(ids: impl IntoIterator<Item = usize>) -> String {
    let ids: Vec<String> = ids.into_iter().map(|i| format!("#{i}")).collect();
    ids.join(",")
}

/// A tool with what the library knows of it.
fn emit_tool(w: &mut Writer, ws: &StepNcWorkingstep, tool: Option<&Tool>) -> usize {
    let label = format!("T{:02}_{}", ws.tool_number, escape_p21(&ws.tool_name));
    let kind = tool.map(|t| &t.kind);
    let drill =
        |w: &mut Writer, material: &str, dia: f64, flute: Option<f64>, point: Option<f64>| {
            let mat = w.add(format!("MATERIAL('{material}','{material}',())"));
            let edge = w.add(format!("CUTTING_COMPONENT(0.000,#{mat},$,$,$)"));
            w.add(format!(
                "DRILLING_CUTTING_TOOL('{label}',(#{edge}),$,{},{},.RIGHT.,.F.,{})",
                num(dia),
                num_or_unset(flute),
                num_or_unset(point)
            ))
        };
    match kind {
        Some(ToolKind::Drill {
            diameter,
            point_angle_deg,
            flute_length,
            material,
            ..
        }) => {
            let material = match material {
                DrillMaterial::Hss => "HSS",
                DrillMaterial::SolidCarbide => "CARBIDE",
            };
            let (flute, point) = (Some(*flute_length), Some(*point_angle_deg));
            return drill(w, material, *diameter, flute, point);
        }
        // ISO 866 centre drills are high-speed steel
        Some(ToolKind::CentreDrill { hole, .. }) => {
            return drill(w, "HSS", hole.pilot_diameter, None, None);
        }
        _ => {}
    }

    let geo = tool.and_then(|t| t.geometry().ok());
    let turning = matches!(kind, Some(ToolKind::Turning { .. }));
    let known = |v: fn(&intuicam_tooling::CuttingGeometry) -> f64| {
        num_or_unset(geo.as_ref().filter(|_| turning).map(v))
    };
    let mat = w.add("MATERIAL('CARBIDE','CARBIDE',())".into());
    let corner = w.add(format!("ROUNDED_CORNER({})", num(ws.nose_radius_mm)));
    let corner = w.add(format!("CORNER_TRANSITION(1,#{corner})"));
    let edge = w.add(format!(
        "CUTTING_EDGE_PROPERTIES(#{mat},$,$,{},{},$,{},(#{corner}),$,$)",
        known(|g| g.edge_length),
        known(|g| g.entering_angle_deg),
        known(|g| g.included_angle_deg),
    ));
    let bore = |d: &f64, internal: &bool| num_or_unset(internal.then_some(*d));
    w.add(match kind {
        Some(
            ToolKind::Grooving {
                width, max_depth, ..
            }
            | ToolKind::FaceGrooving {
                width, max_depth, ..
            }
            | ToolKind::Parting {
                width, max_depth, ..
            },
        ) => {
            let min = match kind {
                Some(ToolKind::Grooving {
                    internal,
                    min_bore_diameter,
                    ..
                }) => bore(min_bore_diameter, internal),
                _ => "$".to_string(),
            };
            format!(
                "GROOVING_TOOL('{label}',$,$,{min},$,$,#{edge},$,{},{},{},$,$)",
                num(*width),
                num(*max_depth),
                num(ws.nose_radius_mm)
            )
        }
        Some(ToolKind::Threading {
            internal,
            min_bore_diameter,
            ..
        }) => format!(
            "TURNING_THREADING_TOOL('{label}',$,$,{},$,$,#{edge},$,{},.RIGHT.,{},.FULL_PROFILE.,'ISO_METRIC')",
            bore(min_bore_diameter, internal),
            num_or_unset(ws.thread_pitch_mm),
            if *internal { ".INTERNAL." } else { ".EXTERNAL." }
        ),
        Some(ToolKind::Turning {
            internal,
            min_bore_diameter,
            ..
        }) => format!(
            "GENERAL_TURNING_TOOL('{label}',$,$,{},$,$,#{edge},$)",
            bore(min_bore_diameter, internal)
        ),
        _ => format!("GENERAL_TURNING_TOOL('{label}',$,$,$,$,$,#{edge},$)"),
    })
}

fn emit_operation(w: &mut Writer, ws: &StepNcWorkingstep, tool: usize, frame: &Frame) -> usize {
    let op_upper = ws.operation_entity.to_ascii_uppercase();
    let op_name = escape_p21(&ws.id);
    let ap = ws.technology.depth_of_cut_mm;
    let rpm_rps = (ws.technology.max_rpm / 60.0).max(0.1);
    if matches!(op_upper.as_str(), "DRILLING" | "CENTER_DRILLING") {
        let feed_m_s = ws.technology.feed_per_rev_mm * ws.technology.max_rpm / 60_000.0;
        let tech = w.add(format!(
            "MILLING_TECHNOLOGY({feed_m_s:.6},.TCP.,$,{rpm_rps:.4},$,.F.,.F.,.F.,$)"
        ));
        let strategy = w.add("DRILLING_TYPE_STRATEGY($,$,$,$,$,$)".into());
        return w.add(format!(
            "{op_upper}($,$,'OP_{op_name}',$,$,#{tool},#{tech},#{},$,$,$,$,$,#{strategy})",
            frame.mill_mf
        ));
    }

    let speed = w.add(if ws.technology.css_mode {
        let vc_m_s = ws.technology.cutting_speed_m_min / 60.0;
        format!("CONST_CUTTING_SPEED({vc_m_s:.4},{rpm_rps:.4})")
    } else {
        format!("CONST_SPINDLE_SPEED({rpm_rps:.4})")
    });
    let threading = op_upper.starts_with("THREADING");
    let tech = w.add(format!(
        "TURNING_TECHNOLOGY($,.TCP.,#{speed},{:.4},{},.F.,.F.,$)",
        ws.technology.feed_per_rev_mm,
        if threading { ".T." } else { ".F." }
    ));

    let strategy = match op_upper.as_str() {
        "CONTOURING_FINISH" => format!("CONTOUR_TURNING($,.F.,({ap:.3}),$,$,$,$,$,$,$,$,$)"),
        "GROOVING_ROUGH" | "GROOVING_FINISH" | "CUTTING_IN" => {
            format!("GROOVING_STRATEGY($,.T.,({ap:.3}),$,$,$)")
        }
        "THREADING_ROUGH" | "THREADING_FINISH" => {
            format!("THREAD_STRATEGY($,.T.,({ap:.3}),$,.CONSTANT_REMOVAL_AMOUNT.,.LEFT.,$,$)")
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
                |d| format!("#{}", w.direction("FEED_DIRECTION", d)),
            );
            format!("UNIDIRECTIONAL_TURNING($,.T.,({ap:.3}),$,{feed},$,$,$,$,$,$)")
        }
    };
    let strategy = w.add(strategy);

    let tail = match op_upper.as_str() {
        // Per ISO 14649-12:2005(E) §4.4.5.3.4 / Annex A CUTTING_IN WR1: NOT(EXISTS(SELF.allowance)).
        "CUTTING_IN" => "$,$".to_string(),
        op if op.starts_with("GROOVING") => format!("$,{}", num(ws.allowance_mm)),
        _ => num(ws.allowance_mm),
    };
    w.add(format!(
        "{op_upper}($,$,'OP_{op_name}',$,$,#{tool},#{tech},#{},$,$,#{strategy},{tail})",
        frame.mf
    ))
}

fn emit_feature(w: &mut Writer, f: &StepNcFeature, part: usize, ops: &str, fr: &Frame) -> usize {
    // id, workpiece and operations, which every feature begins with
    let head = format!("'{}',#{part},({ops})", escape_p21(&f.id));
    match &f.shape {
        StepNcShape::OuterDiameter {
            diameter,
            length,
            z_front,
        } => {
            // §4.2.3.2: from the feature's frame towards negative z
            let place = w.place(*z_front);
            let (d, l) = (w.size(diameter), w.size(length));
            w.add(format!("OUTER_DIAMETER({head},#{place},#{d},#{l},$)"))
        }
        StepNcShape::RoundHole {
            diameter,
            z_front,
            z_back,
            bottom,
        } => {
            let place = w.place(*z_front);
            // in the feature's frame, like every depth
            let depth = w.plane(z_back - z_front);
            let d = w.size(diameter);
            let bottom = w.add(match bottom {
                StepNcHoleBottom::Through => "THROUGH_BOTTOM_CONDITION()".to_string(),
                StepNcHoleBottom::Flat => "FLAT_HOLE_BOTTOM()".to_string(),
                StepNcHoleBottom::Conical { tip_angle_deg } => {
                    format!("CONICAL_HOLE_BOTTOM({tip_angle_deg:.3},$)")
                }
            });
            w.add(format!(
                "ROUND_HOLE({head},#{place},#{depth},#{d},$,#{bottom})"
            ))
        }
        StepNcShape::Face {
            z,
            r_inner,
            r_outer,
            front,
        } => {
            let place = w.place(*z);
            let side = w.direction("MATERIAL_SIDE", [0.0, 0.0, if *front { 1.0 } else { -1.0 }]);
            let width = w.add(format!(
                "NUMERIC_PARAMETER('PROFILE_LENGTH',{},'mm')",
                num(r_outer - r_inner)
            ));
            let line = w.add(format!("LINEAR_PROFILE($,#{width})"));
            w.add(format!(
                "REVOLVED_FLAT({head},#{place},#{side},{},#{line})",
                num(*r_inner)
            ))
        }
        StepNcShape::Groove { profile, open } => {
            let place = w.place(0.0);
            let side = w.direction("MATERIAL_SIDE", [open[0], 0.0, open[1]]);
            let sweep = w.profile(profile, fr.profile_place);
            w.add(format!("GROOVE({head},#{place},#{side},0.0000,#{sweep})"))
        }
        StepNcShape::Contour { profile, internal } => {
            let place = w.place(0.0);
            let side = w.direction(
                "MATERIAL_SIDE",
                [if *internal { -1.0 } else { 1.0 }, 0.0, 0.0],
            );
            let edge = w.profile(profile, fr.profile_place);
            w.add(format!(
                "GENERAL_REVOLUTION({head},#{place},#{side},0.0000,#{edge})"
            ))
        }
        StepNcShape::Toolpath { z } => {
            let place = w.add(format!("AXIS2_PLACEMENT_3D('FEATURE',#{},$,$)", fr.origin));
            let depth = w.plane(*z);
            w.add(format!("TOOLPATH_FEATURE({head},#{place},#{depth})"))
        }
    }
}

fn setup_from_plan(id: &str, work_offset: &str, plan: &Plan, part: &StepNcPart<'_>) -> StepNcSetup {
    let wp = &plan.workpiece;
    // a carried blank is as large as it is, not as the bar it was
    let (radius, front, back) = wp.initial_stock.as_ref().map_or(
        (wp.stock_radius, wp.stock_front, wp.stock_back()),
        |rings| {
            let pts = || rings.iter().flatten();
            (
                pts().map(|p| p.r).fold(0.0, f64::max),
                pts().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max),
                pts().map(|p| p.z).fold(f64::INFINITY, f64::min),
            )
        },
    );
    let rawpiece = StepNcRawpiece {
        id: format!("{id}_STOCK"),
        outer_diameter_mm: 2.0 * radius,
        inner_diameter_mm: 2.0 * wp.stock_inner_radius,
        z_front_mm: front,
        total_length_mm: (front - back).max(0.0),
        grip_length_mm: wp.grip_length,
    };
    let surfaces = Surfaces::new(plan, part);
    let mut features: Vec<StepNcFeature> = Vec::new();
    let mut add = |name: String, shape: StepNcShape, step: usize| {
        if let Some(i) = features.iter().position(|f| f.shape == shape) {
            if !features[i].steps.contains(&step) {
                features[i].steps.push(step);
            }
            return i;
        }
        features.push(StepNcFeature {
            id: format!("{id}_F{:02} {name}", features.len() + 1),
            shape,
            steps: vec![step],
        });
        features.len() - 1
    };
    let workingsteps = plan
        .operations
        .iter()
        .enumerate()
        .map(|(i, op)| {
            let cut = surfaces.cut_by(op);
            let (name, shape) = surfaces.feature_of_step(op, &cut);
            let feature = add(name, shape, i);
            for (name, shape) in cut.iter().filter_map(|&k| surfaces.own_feature(k)) {
                add(name, shape, i);
            }
            workingstep_from_op(i + 1, work_offset, op, feature, &wp.section)
        })
        .collect();
    StepNcSetup {
        id: id.to_string(),
        work_offset: work_offset.to_string(),
        rawpiece,
        security_z_mm: plan.tool_change.z,
        features,
        workingsteps,
    }
}

/// How much further (mm) from a surface than its allowance a pass may run and still have
/// cut it: more than a feed mark is high. Chosen here, no standard.
const FINISH_NEAR: f64 = 0.1;

/// The surfaces of the part in one setup, and which of them a step cuts.
struct Surfaces<'a> {
    plan: &'a Plan,
    part: &'a StepNcPart<'a>,
    features: Vec<Feature>,
}

impl<'a> Surfaces<'a> {
    fn new(plan: &'a Plan, part: &'a StepNcPart<'a>) -> Self {
        let features = recognize_features(part.profile);
        Self {
            plan,
            part,
            features,
        }
    }

    /// The surfaces `op` cuts, by index: those its nose comes as near to as the allowance
    /// it leaves; for a drill, the bore it goes through.
    fn cut_by(&self, op: &Operation) -> Vec<usize> {
        let side = match op.kind {
            OperationKind::Facing
            | OperationKind::FinishFacing
            | OperationKind::CentreDrilling
            | OperationKind::FaceGrooving
            | OperationKind::PartingOff => return Vec::new(),
            _ if op.internal || op.kind == OperationKind::Drilling => Side::Inner,
            _ => Side::Outer,
        };
        let near = op.nose_radius + FINISH_NEAR + allowance(op, &self.plan.workpiece.section);
        let cuts = cutting_segments(op);
        let z_min = cuts.iter().map(|s| s.1.z).fold(f64::INFINITY, f64::min);
        let (lo, hi) = op
            .outline
            .iter()
            .fold((0.0_f64, 0.0_f64), |(a, b), p| (a.min(p.z), b.max(p.z)));
        let candidate = |f: &Feature| {
            let end = matches!(f.kind, FeatureKind::FrontFace | FeatureKind::BackFace);
            if f.side != side || end {
                return false;
            }
            let middle = middle_of(&f.profile);
            match op.kind {
                OperationKind::Drilling => {
                    matches!(f.kind, FeatureKind::Diameter | FeatureKind::HoleBottom)
                        && middle.z > z_min
                }
                OperationKind::Grooving => {
                    f.kind == FeatureKind::Groove
                        && cuts
                            .iter()
                            .any(|(_, b)| b.z + lo < middle.z && b.z + hi > middle.z)
                }
                OperationKind::Threading => {
                    f.kind == FeatureKind::Diameter
                        && self.threaded(f)
                        && cuts.iter().any(|(a, b)| {
                            a.z.min(b.z) < f.z_front - 1e-3 && a.z.max(b.z) > f.z_back + 1e-3
                        })
                }
                _ => {
                    // the middle of a fit's zone is off the nominal size
                    let zone = diameter_zone(f, self.part.fits, self.part.quality)
                        .filter(|z| !is_general(z))
                        .map_or(0.0, |z| {
                            z.lower_dev_mm.abs().max(z.upper_dev_mm.abs()) / 2.0
                        });
                    cuts.iter()
                        .any(|&(a, b)| point_segment_distance(middle, a, b) <= near + zone)
                }
            }
        };
        (0..self.features.len())
            .filter(|&i| candidate(&self.features[i]))
            .collect()
    }

    fn threaded(&self, f: &Feature) -> bool {
        overlaps_thread_zone(f, &self.plan.thread_zones)
    }

    /// The feature of the surface `i` alone: cylinders and grooves, which carry their own
    /// sizes. The others are told by the contour of the steps that cut them.
    fn own_feature(&self, i: usize) -> Option<(String, StepNcShape)> {
        let f = &self.features[i];
        if f.kind == FeatureKind::Groove {
            let inside = f.side == Side::Inner;
            let shape = StepNcShape::Groove {
                profile: f.profile.clone(),
                open: [if inside { -1.0 } else { 1.0 }, 0.0],
            };
            return Some((format!("groove at z {:.3}", f.z_front), shape));
        }
        // a thread sets the limits of its cylinder, which this file does not know
        if f.kind != FeatureKind::Diameter || self.threaded(f) {
            return None;
        }
        let zone = diameter_zone(f, self.part.fits, self.part.quality)?;
        let fit = if is_general(&zone) {
            String::new()
        } else {
            self.part
                .fits
                .iter()
                .find(|r| r.applies_to(f))
                .map_or_else(String::new, |r| format!(" ({r})"))
        };
        let diameter = StepNcSize::from_zone(&zone);
        let shape = match f.side {
            Side::Outer => StepNcShape::OuterDiameter {
                diameter,
                length: StepNcSize::from_zone(&general_zone(f.length(), self.part.quality)?),
                z_front: f.z_front,
            },
            Side::Inner => StepNcShape::RoundHole {
                diameter,
                z_front: f.z_front,
                z_back: f.z_back,
                bottom: self.bottom_behind(i),
            },
        };
        let name = match f.side {
            Side::Outer => "diameter",
            Side::Inner => "bore",
        };
        Some((format!("{name} {:.3}{fit}", f.d_front), shape))
    }

    /// How the bore `i` ends, from the surface behind it.
    fn bottom_behind(&self, i: usize) -> StepNcHoleBottom {
        let (bore, next) = (&self.features[i], self.features.get(i + 1));
        match next {
            Some(n) if n.kind == FeatureKind::HoleBottom => {
                let (dz, dr) = (n.z_front - n.z_back, (n.d_front - n.d_back).abs() / 2.0);
                if dz <= 1e-3 {
                    StepNcHoleBottom::Flat
                } else {
                    StepNcHoleBottom::Conical {
                        tip_angle_deg: 2.0 * (dr / dz).atan().to_degrees(),
                    }
                }
            }
            Some(n)
                if n.kind == FeatureKind::Shoulder
                    && n.d_front.min(n.d_back) < bore.d_back - 1e-3 =>
            {
                StepNcHoleBottom::Flat
            }
            _ => StepNcHoleBottom::Through,
        }
    }

    /// The one feature a workingstep names: the surface it cuts, or the stretch of the
    /// part's contour from the first to the last of them (grooves in between included).
    fn feature_of_step(&self, op: &Operation, cut: &[usize]) -> (String, StepNcShape) {
        let wp = &self.plan.workpiece;
        let profile = self.part.profile;
        let path_z = || {
            let ends = cutting_segments(op);
            let z = ends.iter().map(|s| s.1.z).fold(f64::INFINITY, f64::min);
            let shape = StepNcShape::Toolpath {
                z: if z.is_finite() { z } else { 0.0 },
            };
            (format!("toolpath of {}", op.kind.label()), shape)
        };
        let end_face = |kind: FeatureKind| {
            let f = self.features.iter().find(|f| f.kind == kind)?;
            let (a, b) = (f.d_front / 2.0, f.d_back / 2.0);
            Some((f.z_front, a.min(b), a.max(b)))
        };
        match op.kind {
            OperationKind::Facing | OperationKind::FinishFacing => {
                return end_face(FeatureKind::FrontFace).map_or_else(
                    path_z,
                    |(z, r_inner, r_outer)| {
                        let shape = StepNcShape::Face {
                            z,
                            r_inner,
                            r_outer,
                            front: true,
                        };
                        ("front face".into(), shape)
                    },
                );
            }
            OperationKind::PartingOff => {
                // with material left for a second setup the blade does not make the face
                let face =
                    end_face(FeatureKind::BackFace).filter(|_| wp.back_face_allowance <= 0.0);
                return face.map_or_else(path_z, |(z, r_inner, r_outer)| {
                    let web = self.plan.partial_parting.as_ref();
                    let shape = StepNcShape::Face {
                        z,
                        // the web a short blade leaves is cut off by hand
                        r_inner: web.map_or(r_inner, |w| r_inner.max(w.web_diameter / 2.0)),
                        r_outer,
                        front: false,
                    };
                    ("back face".into(), shape)
                });
            }
            OperationKind::FaceGrooving => {
                let cuts = cutting_segments(op);
                let reached = |rec: &&Vec<Zr>| {
                    let middle = middle_of(rec).r;
                    let r = op.outline.iter().map(|p| p.r);
                    let (lo, hi) = r.fold((0.0_f64, 0.0_f64), |(a, b), v| (a.min(v), b.max(v)));
                    cuts.iter()
                        .any(|(_, b)| b.r + lo < middle && b.r + hi > middle)
                };
                let recesses: Vec<&Vec<Zr>> =
                    profile.face_recesses.iter().filter(reached).collect();
                let [one] = recesses[..] else {
                    return path_z();
                };
                let shape = StepNcShape::Groove {
                    profile: one.clone(),
                    open: [0.0, 1.0],
                };
                return ("recess in the front face".into(), shape);
            }
            _ => {}
        }
        let (Some(&first), Some(&last)) = (cut.first(), cut.last()) else {
            return path_z();
        };
        // a bore tells its bottom itself
        let one = first == last
            || (last == first + 1 && self.features[last].kind == FeatureKind::HoleBottom);
        if let Some(own) = one.then(|| self.own_feature(first)).flatten() {
            return own;
        }
        let mut pts: Vec<Zr> = Vec::new();
        for p in self.features[first..=last].iter().flat_map(|f| &f.profile) {
            if pts.last().is_none_or(|q| q.distance(*p) > 1e-6) {
                pts.push(*p);
            }
        }
        let internal = self.features[first].side == Side::Inner;
        let name = match (op.kind, internal) {
            (OperationKind::Threading, _) => "thread, as its cylinder",
            (_, true) => "bore contour",
            (_, false) => "outside contour",
        };
        let shape = StepNcShape::Contour {
            profile: pts,
            internal,
        };
        (name.into(), shape)
    }
}

fn is_general(z: &ToleranceZone) -> bool {
    matches!(
        z.source,
        ToleranceSource::Iso2768(_) | ToleranceSource::TighterGeneral
    )
}

/// The point half way along a polyline's points: on the middle segment.
fn middle_of(pts: &[Zr]) -> Zr {
    let n = pts.len();
    let (a, b) = (pts[(n - 1) / 2], pts[n / 2]);
    Zr::new((a.z + b.z) / 2.0, (a.r + b.r) / 2.0)
}

/// The cutting moves of `op`, each from where it starts to where it ends.
fn cutting_segments(op: &Operation) -> Vec<(Zr, Zr)> {
    let moves = &op.path.moves;
    (0..moves.len())
        .filter(|&i| moves[i].kind.cuts())
        .map(|i| (moves[i.saturating_sub(1)].to, moves[i].to))
        .collect()
}

/// What `op` leaves on the part as planned (mm): the smallest gap between its nose and the
/// section. 0 for an edge that touches it.
fn allowance(op: &Operation, section: &[Zr]) -> f64 {
    let n = section.len();
    let cuts = cutting_segments(op);
    let mut gap = f64::INFINITY;
    for i in 0..n {
        let (a, b) = (section[i], section[(i + 1) % n]);
        for &(p, q) in &cuts {
            // without a crossing the nearest pair has an end of one segment in it
            gap = gap
                .min(point_segment_distance(p, a, b))
                .min(point_segment_distance(q, a, b))
                .min(point_segment_distance(a, p, q))
                .min(point_segment_distance(b, p, q));
        }
    }
    if gap.is_finite() {
        (gap - op.nose_radius).max(0.0)
    } else {
        0.0
    }
}

fn workingstep_from_op(
    idx: usize,
    offset: &str,
    op: &Operation,
    feature: usize,
    section: &[Zr],
) -> StepNcWorkingstep {
    let (css_mode, max_rpm) = match op.spindle {
        Spindle::ConstantSurfaceSpeed { max_rpm, .. } => (true, max_rpm),
        Spindle::Fixed { rpm } => (false, rpm),
    };
    let drilling = matches!(
        op.kind,
        OperationKind::Drilling | OperationKind::CentreDrilling
    );
    let roughing = matches!(
        op.kind,
        OperationKind::Facing | OperationKind::RoughTurning | OperationKind::RoughBoring
    );
    StepNcWorkingstep {
        id: format!(
            "WS_{offset}_{idx:02}_{}",
            op.kind.iso_14649_name().to_ascii_uppercase()
        ),
        operation_entity: op.kind.iso_14649_name().into(),
        feature,
        tool_id: op.tool_id.clone(),
        tool_number: op.tool_number,
        tool_name: op.tool_name.clone(),
        estimated_time_s: op.time_s,
        technology: StepNcTechnology {
            entity: if drilling {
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
        allowance_mm: if roughing {
            allowance(op, section)
        } else {
            0.0
        },
        feed_direction: op.roughing.map(crate::RoughingStrategy::feed_direction),
        thread_pitch_mm: op.thread.as_ref().map(|t| t.pitch),
    }
}

/// A string as ISO 10303-21 §6.4.3 writes it: quotes and backslashes doubled, characters
/// outside the basic alphabet as `\X2\` (UTF-16) or `\X4\` runs.
fn escape_p21(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            c if u32::from(c) < 0x1_0000 => {
                let _ = write!(out, "\\X2\\{:04X}\\X0\\", u32::from(c));
            }
            c => {
                let _ = write!(out, "\\X4\\{:08X}\\X0\\", u32::from(c));
            }
        }
    }
    out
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
            // ISO 14649-10:2004(E) §4.2.1.1: both limits are positive_length_measure
            "PLUS_MINUS_VALUE" => {
                let limit = |i: usize| args[i].parse::<f64>().expect("a length");
                assert!(
                    limit(0) > 0.0 && limit(1) > 0.0,
                    "limits above 0: {trimmed}"
                );
                Some(3)
            }
            "LIMITS_AND_FITS" => Some(3),
            "TOLERANCED_LENGTH_MEASURE" | "CONICAL_HOLE_BOTTOM" | "GENERAL_PROFILE" => Some(2),
            "OUTER_DIAMETER" => Some(7),
            "ROUND_HOLE" => Some(8),
            "REVOLVED_FLAT" | "GROOVE" | "GENERAL_REVOLUTION" => Some(7),
            "TOOLPATH_FEATURE" => Some(5),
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
    use intuicam_analysis::{analyze, AnalysisOptions};
    use intuicam_tooling::{builtin_material, MachineProfile};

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

        let part = StepNcPart {
            profile: &prof,
            material: &mat,
            quality: Quality::default(),
            fits: &[],
            tools: &lib,
        };
        let stepnc = StepNcProject::from_multi_setup("DOUBLE_STEP_SHAFT", &multi, &part);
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
        let cs_p21 = StepNcProject::from_plan(
            "COLLAR_SHAFT",
            &cs_plan,
            &StepNcPart {
                profile: &a_cs.profile,
                ..part
            },
        )
        .to_part21();
        assert!(cs_p21.contains("DRILLING("));
        assert!(cs_p21.contains("DRILLING_CUTTING_TOOL("));
        assert!(cs_p21.contains("GROOVING_FINISH("));
        assert!(cs_p21.contains("GROOVING_TOOL("));
        assert!(cs_p21.contains("CUTTING_IN("));
        validate_part21_iso_14649(&cs_p21);
    }

    fn zone(source: ToleranceSource, nominal_mm: f64, lo: f64, hi: f64) -> StepNcSize {
        StepNcSize::from_zone(&ToleranceZone {
            nominal_mm,
            lower_dev_mm: lo,
            upper_dev_mm: hi,
            source,
        })
    }

    // Reference: ISO 14649-10:2004(E) §4.2.1.1.2 (both values of a plus_minus_value are
    // above 0) and §4.2.1.1.3; DIN EN ISO 286-2:2019-09: Ø20 h6 0/−13 µm, Ø12 H7 0/+18 µm,
    // Ø20 k6 +2/+15 µm (Table 22, 6 and 24), js symmetric by definition (ISO 286-1).
    #[test]
    fn tolerances_keep_their_limits() {
        let fit = |text: &str| {
            let r = FitRequest::parse(text).unwrap();
            let (lo, hi) = r.limits().unwrap();
            let class = r.class.clone().unwrap();
            zone(ToleranceSource::Iso286(class), r.diameter(), lo, hi).tolerance
        };
        let want = |deviation_mm: f64, grade: u8, hole: bool| StepNcTolerance::Fit {
            deviation_mm,
            grade,
            hole,
        };
        assert_eq!(fit("20h6"), want(0.0, 6, false));
        assert_eq!(fit("12H7"), want(0.0, 7, true));
        assert_eq!(fit("20k6"), want(0.002, 6, false));
        assert!(matches!(fit("20js6"), StepNcTolerance::PlusMinus { .. }));

        // drawing limits beside the nominal size: the same limits about another size
        for (lo, hi) in [(-0.1, 0.05), (0.01, 0.03), (-0.04, 0.0), (-0.05, -0.01)] {
            let s = zone(ToleranceSource::Explicit, 20.0, lo, hi);
            let StepNcTolerance::PlusMinus { upper_mm, lower_mm } = s.tolerance else {
                panic!("{s:?}");
            };
            assert!(upper_mm > 0.0 && lower_mm > 0.0);
            assert!((s.size_mm + upper_mm - (20.0 + hi)).abs() < 1e-9);
            assert!((s.size_mm - lower_mm - (20.0 + lo)).abs() < 1e-9);
        }
    }

    // Reference: ISO 10303-21:2016 §6.4.3 (apostrophe and reverse solidus doubled,
    // \X2\ with UTF-16 code units in hexadecimal): Ø is U+00D8.
    #[test]
    fn strings_outside_the_basic_alphabet_are_encoded() {
        assert_eq!(escape_p21("Ø20 'a' \\"), "\\X2\\00D8\\X0\\20 ''a'' \\\\");
    }
}
