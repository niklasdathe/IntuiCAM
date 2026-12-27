//! The drawings of the tips.

use geo::MultiPolygon;
use intuicam_analysis::{AnalysisOptions, PartAnalysis};
use intuicam_cam::config::polygon;
use intuicam_cam::simulate::remove;
use intuicam_cam::{MoveKind, OperationKind, Plan, PlanOverrides, RoughingStrategy, Toolpath};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::slenderness::{youngs_modulus, Beam, Support};
use intuicam_tooling::tolerance::GeneralTolerance;

use crate::example::{self, Inputs};
use crate::{Illustration, Item, Panel, Role, TipId};

/// What the drawings are computed from: the example part, analysed once, and the
/// material, machine and tools to plan it with.
#[derive(Debug, Clone)]
pub struct Context {
    /// Material, machine, tools, quality.
    pub inputs: Inputs,
    /// The example part, analysed.
    pub part: PartAnalysis,
    /// The example flange, analysed.
    pub flange: PartAnalysis,
}

impl Context {
    /// The example part analysed for `inputs.machine`.
    #[must_use]
    pub fn new(inputs: Inputs) -> Self {
        let part = example::analysis(&inputs.machine);
        let flange = example::flange(&inputs.machine);
        Self {
            inputs,
            part,
            flange,
        }
    }

    fn plan(&self, overrides: PlanOverrides) -> Option<Plan> {
        example::plan(&self.part, &self.inputs, overrides).ok()
    }

    fn plan_flange(&self, overrides: PlanOverrides) -> Option<Plan> {
        example::plan(&self.flange, &self.inputs, overrides).ok()
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::new(Inputs::default())
    }
}

/// The values the finishing allowance tip compares (mm).
pub const ALLOWANCES: [f64; 2] = [0.2, 0.8];
/// The roughness values the surface roughness tip compares (µm).
pub const ROUGHNESSES: [f64; 2] = [0.4, 1.6];

/// The drawing of tip `id`. A panel whose plan fails is left out (and the note says so).
#[must_use]
pub fn illustrate(id: TipId, ctx: &Context) -> Illustration {
    match id {
        TipId::FinishingAllowance => allowance(ctx),
        TipId::RoughingStrategy => strategy(ctx),
        TipId::SurfaceRoughness => roughness(ctx),
        TipId::GeneralTolerance => general_tolerance(),
        TipId::TurnEndForEnd => end_for_end(ctx),
        TipId::BarDiameter => bar_diameter(ctx),
        TipId::FinishedBar => finished_bar(ctx),
        TipId::Material => material(ctx),
        TipId::SetupStrategy => setup_strategy(ctx),
        TipId::Tailstock => tailstock(ctx),
    }
}

fn first(plan: &Plan, kind: OperationKind) -> Option<usize> {
    plan.operations.iter().position(|o| o.kind == kind)
}

/// The feed moves of `path` that touch the bar (`r ≤ above`), as polylines of
/// consecutive feed moves; approach and retract moves in the air are left out.
fn feed_runs(path: &Toolpath, above: f64) -> Vec<Vec<Zr>> {
    let mut runs = Vec::new();
    let mut run: Vec<Zr> = Vec::new();
    let mut at = path.start;
    for m in &path.moves {
        if m.kind == MoveKind::Rapid || (at.r > above && m.to.r > above) {
            if run.len() > 1 {
                runs.push(std::mem::take(&mut run));
            }
            run.clear();
        } else {
            if run.is_empty() {
                run.push(at);
            }
            run.push(m.to);
        }
        at = m.to;
    }
    if run.len() > 1 {
        runs.push(run);
    }
    runs
}

fn rings(mp: &MultiPolygon<f64>) -> Vec<Vec<Zr>> {
    mp.0.iter()
        .map(|p| p.exterior().0.iter().map(|c| Zr::new(c.x, c.y)).collect())
        .collect()
}

/// The material after operations `..=k` of `plan`.
fn material_after(plan: &Plan, k: usize) -> MultiPolygon<f64> {
    let cuts: Vec<_> = plan.operations[..=k]
        .iter()
        .map(|o| (o.outline.clone(), o.path.clone()))
        .collect();
    remove(&plan.workpiece.stock(), &cuts)
}

fn part_item(plan: &Plan) -> Item {
    Item::Region {
        rings: vec![plan.workpiece.section.clone()],
        role: Role::Part,
        outline: true,
    }
}

fn lines(runs: Vec<Vec<Zr>>, role: Role, width: f32) -> impl Iterator<Item = Item> {
    runs.into_iter()
        .map(move |pts| Item::Line { pts, role, width })
}

fn mm(v: f64) -> String {
    format!("{v:.1} mm")
}

/// The material roughing leaves on the spigot and the collar for two allowances, from
/// the planner: the bar after roughing (simulated), the roughing feed moves, the
/// finishing pass, and the allowance dimensioned on the spigot.
fn allowance(ctx: &Context) -> Illustration {
    let mut panels = Vec::new();
    for a in ALLOWANCES {
        let Some(plan) = ctx.plan(PlanOverrides {
            finish_allowance: Some(a),
            ..PlanOverrides::default()
        }) else {
            continue;
        };
        let (Some(rough), Some(finish)) = (
            first(&plan, OperationKind::RoughTurning),
            first(&plan, OperationKind::FinishTurning),
        ) else {
            continue;
        };
        let left = material_after(&plan, rough);
        let mut items = vec![
            Item::Region {
                rings: rings(&left),
                role: Role::Leftover,
                outline: false,
            },
            part_item(&plan),
        ];
        items.extend(lines(
            feed_runs(&plan.operations[rough].path, plan.workpiece.stock_radius),
            Role::Feed,
            1.0,
        ));
        items.extend(lines(
            feed_runs(&plan.operations[finish].path, plan.workpiece.stock_radius),
            Role::Finish,
            1.6,
        ));
        items.push(Item::Dim {
            a: Zr::new(-12.0, 9.0),
            b: Zr::new(-12.0, 9.0 + a),
            label: mm(a),
        });
        panels.push(Panel {
            caption: mm(a),
            z: (-34.0, -6.0),
            r: (7.0, 16.5),
            exaggerate: 1.0,
            items,
        });
    }
    Illustration {
        panels,
        legend: vec![
            (Role::Feed, "roughing passes"),
            (Role::Leftover, "left for finishing"),
            (Role::Finish, "finishing pass"),
        ],
        note: "Planned on the example part with your material, machine and tools.".into(),
    }
}

/// The roughing passes of both strategies on the example flange, from the planner.
fn strategy(ctx: &Context) -> Illustration {
    let mut panels = Vec::new();
    for s in RoughingStrategy::ALL {
        let Some(plan) = ctx.plan_flange(PlanOverrides {
            roughing: Some(s),
            ..PlanOverrides::default()
        }) else {
            continue;
        };
        let Some(rough) = first(&plan, OperationKind::RoughTurning) else {
            continue;
        };
        let w = &plan.workpiece;
        let stock = polygon(&[
            Zr::new(-26.0, 0.0),
            Zr::new(w.stock_front, 0.0),
            Zr::new(w.stock_front, w.stock_radius),
            Zr::new(-26.0, w.stock_radius),
        ]);
        let mut items = vec![
            Item::Region {
                rings: rings(&MultiPolygon(vec![stock])),
                role: Role::Stock,
                outline: false,
            },
            part_item(&plan),
        ];
        items.extend(lines(
            feed_runs(&plan.operations[rough].path, plan.workpiece.stock_radius),
            Role::Feed,
            1.0,
        ));
        panels.push(Panel {
            caption: match s {
                RoughingStrategy::Longitudinal => "Longitudinal".into(),
                RoughingStrategy::Transverse => "Transverse".into(),
            },
            z: (-26.0, w.stock_front + 1.5),
            r: (0.0, w.stock_radius + 1.0),
            exaggerate: 1.0,
            items,
        });
    }
    Illustration {
        panels,
        legend: vec![(Role::Feed, "roughing passes")],
        note: "Planned on an example flange.".into(),
    }
}

/// Length of turned surface the roughness panels show (mm).
pub const CUSP_LENGTH: f64 = 0.8;
/// Radial exaggeration of the roughness panels.
pub const CUSP_EXAGGERATION: f64 = 25.0;

/// The surface the finishing pass leaves for two roughness targets: the feed and nose
/// radius the planner chooses for each, and the row of nose arcs they leave (closed
/// form: arcs of radius rε every f, Rt = f²/(8·rε)).
fn roughness(ctx: &Context) -> Illustration {
    let mut chosen = Vec::new();
    for ra in ROUGHNESSES {
        let mut c = ctx.clone();
        c.inputs.quality.roughness_ra_um = ra;
        let Some(plan) = c.plan(PlanOverrides::default()) else {
            continue;
        };
        let Some(k) = first(&plan, OperationKind::FinishTurning) else {
            continue;
        };
        let op = &plan.operations[k];
        chosen.push((ra, op.cutting.feed_per_rev, op.nose_radius));
    }
    let rt_max = chosen
        .iter()
        .map(|&(_, f, rn)| cusp_height(f, rn))
        .fold(0.0, f64::max);
    let panels = chosen
        .into_iter()
        .map(|(ra, f, rn)| {
            let surface = cusp_surface(f, rn, CUSP_LENGTH);
            let base = -0.6 * rt_max;
            let mut ring = vec![Zr::new(0.0, base)];
            ring.extend(surface.iter().copied());
            ring.push(Zr::new(CUSP_LENGTH, base));
            let rt = cusp_height(f, rn);
            // the dimension at the first peak, between two arcs
            let zp = f / 2.0;
            Panel {
                caption: format!("Ra {ra} µm asked: f {f:.2} mm/rev"),
                z: (0.0, CUSP_LENGTH),
                r: (base, 2.0 * rt_max),
                exaggerate: CUSP_EXAGGERATION,
                items: vec![
                    Item::Region {
                        rings: vec![ring],
                        role: Role::Part,
                        outline: true,
                    },
                    Item::Dim {
                        a: Zr::new(zp, 0.0),
                        b: Zr::new(zp, rt),
                        label: format!("Rt {:.1} µm", rt * 1000.0),
                    },
                ],
            }
        })
        .collect();
    Illustration {
        panels,
        legend: vec![],
        note: format!("Feeds as the planner chooses them; height ×{CUSP_EXAGGERATION:.0}."),
    }
}

/// Peak-to-valley height of the arcs a nose of radius `rn` leaves at feed `f` (mm):
/// `Rt = rn − √(rn² − f²/4)`, ≈ `f²/(8·rn)`.
#[must_use]
pub fn cusp_height(f: f64, rn: f64) -> f64 {
    rn - (rn * rn - f * f / 4.0).sqrt()
}

/// The turned surface over `0..length`: arcs of radius `rn` with their lowest points
/// (valleys, `r = 0`) every `f`, the surface's height above the valleys (mm).
#[must_use]
pub fn cusp_surface(f: f64, rn: f64, length: f64) -> Vec<Zr> {
    let n = (length / f * 24.0).ceil().max(2.0) as usize;
    (0..=n)
        .map(|i| {
            let z = length * i as f64 / n as f64;
            let t = z - (z / f).round() * f;
            Zr::new(z, rn - (rn * rn - t * t).sqrt())
        })
        .collect()
}

/// The classes the general tolerance tip compares.
pub const TOLERANCE_CLASSES: [GeneralTolerance; 2] =
    [GeneralTolerance::Medium, GeneralTolerance::Coarse];
/// How many times larger the tolerance bands are drawn than the part.
pub const BAND_EXAGGERATION: f64 = 8.0;

fn band(z0: f64, z1: f64, r0: f64, r1: f64) -> Vec<Zr> {
    vec![
        Zr::new(z0, r0),
        Zr::new(z1, r0),
        Zr::new(z1, r1),
        Zr::new(z0, r1),
    ]
}

/// The bands ISO 2768-1 Table 1 allows the example part's collar diameter (Ø30) and
/// length (50 mm) in two classes, drawn on the part ×8 (the values from
/// [`GeneralTolerance::linear`]).
fn general_tolerance() -> Illustration {
    let section = example::section();
    let (d, l) = (30.0, 50.0);
    let panels = TOLERANCE_CLASSES
        .into_iter()
        .filter_map(|class| {
            let (td, tl) = (class.linear(d)?, class.linear(l)?);
            let e = BAND_EXAGGERATION;
            // a diameter ± t moves the radius by ± t/2; a length ± t moves the front face
            let rd = td / 2.0 * e;
            let lz = tl * e;
            let items = vec![
                Item::Region {
                    rings: vec![
                        band(-32.0, -20.0, 15.0 - rd, 15.0 + rd),
                        band(-lz, lz, 0.0, 9.0),
                    ],
                    role: Role::Leftover,
                    outline: false,
                },
                Item::Region {
                    rings: vec![section.clone()],
                    role: Role::Part,
                    outline: true,
                },
                Item::Dim {
                    a: Zr::new(-22.0, 0.0),
                    b: Zr::new(-22.0, 15.0),
                    label: format!("Ø{d:.0} ±{td}"),
                },
                Item::Dim {
                    a: Zr::new(-l, 20.0),
                    b: Zr::new(0.0, 20.0),
                    label: format!("{l:.0} ±{tl}"),
                },
            ];
            Some(Panel {
                caption: format!("{} ({:?})", class.letter(), class).to_lowercase(),
                z: (-l - 2.0, 6.0),
                r: (0.0, 25.0),
                exaggerate: 1.0,
                items,
            })
        })
        .collect();
    Illustration {
        panels,
        legend: vec![(Role::Leftover, "allowed band, drawn ×8")],
        note: "ISO 2768-1 Table 1 on the example part.".into(),
    }
}

/// The part in the chuck as it was drawn and turned end for end, from the analysis of
/// the example part with and without `flip`: front face at Z0, the chuck behind.
fn end_for_end(ctx: &Context) -> Illustration {
    let panels = [false, true]
        .into_iter()
        .map(|flip| {
            let a = example::analysis_with(
                &ctx.inputs.machine,
                &AnalysisOptions {
                    flip,
                    ..AnalysisOptions::default()
                },
            );
            setup_panel(
                &a,
                if flip {
                    "Turned end for end".into()
                } else {
                    "As drawn".into()
                },
            )
        })
        .collect();
    Illustration {
        panels,
        legend: vec![(Role::Stock, "bar"), (Role::Chuck, "chuck jaws")],
        note: "The example part analysed both ways; the front face at Z0.".into(),
    }
}

/// A part in its bar and the chuck jaws, from its analysis.
fn setup_panel(a: &PartAnalysis, caption: String) -> Panel {
    let st = &a.stock;
    let r = st.radius();
    let jaw = 8.0;
    let back = st.chuck_face_z - 12.0;
    let items = vec![
        Item::Region {
            rings: vec![band(back, st.front_allowance.max(0.0), 0.0, r)],
            role: Role::Stock,
            outline: false,
        },
        Item::Region {
            rings: vec![a.profile.outer.clone()],
            role: Role::Part,
            outline: true,
        },
        Item::Region {
            rings: vec![band(back, st.chuck_face_z, r, r + jaw)],
            role: Role::Chuck,
            outline: false,
        },
    ];
    Panel {
        caption,
        z: (back, 6.0),
        r: (0.0, r + jaw + 1.0),
        exaggerate: 1.0,
        items,
    }
}

/// A bar size the bar diameter tip shows beside the planner's choice (mm).
pub const GIVEN_BAR: f64 = 40.0;

/// The bar around the example part: the size the analysis picks (EN 10060) and a larger
/// one given, both from the analysis.
fn bar_diameter(ctx: &Context) -> Illustration {
    let panels = [None, Some(GIVEN_BAR)]
        .into_iter()
        .map(|d| {
            let mut o = AnalysisOptions::default();
            o.stock.diameter = d;
            let a = example::analysis_with(&ctx.inputs.machine, &o);
            let got = a.stock.diameter;
            let mut p = setup_panel(
                &a,
                match d {
                    None => format!("Next standard size: Ø{got:.0}"),
                    Some(_) => format!("Given: Ø{got:.0}"),
                },
            );
            p.items.push(Item::Dim {
                a: Zr::new(3.0, 0.0),
                b: Zr::new(3.0, a.stock.radius()),
                label: format!("Ø{got:.0}"),
            });
            p.z.1 = 12.0;
            p.r.1 = GIVEN_BAR / 2.0 + 9.0;
            p
        })
        .collect();
    Illustration {
        panels,
        legend: vec![(Role::Stock, "bar"), (Role::Part, "part")],
        note: "The example part analysed with and without a bar size.".into(),
    }
}

/// The bar around the example part when its outside is turned and when the bar already
/// has the part's largest diameter, both from the analysis (`finished_outside`).
fn finished_bar(ctx: &Context) -> Illustration {
    let panels = [false, true]
        .into_iter()
        .map(|finished| {
            let mut o = AnalysisOptions::default();
            o.stock.finished_outside = finished;
            let a = example::analysis_with(&ctx.inputs.machine, &o);
            let d = a.stock.diameter;
            let mut p = setup_panel(
                &a,
                if finished {
                    format!("Ø{d:.0} bright bar: kept as bought")
                } else {
                    format!("Ø{d:.0} bar: the outside is turned")
                },
            );
            p.items.push(Item::Dim {
                a: Zr::new(3.0, 0.0),
                b: Zr::new(3.0, a.stock.radius()),
                label: format!("Ø{d:.0}"),
            });
            p.z.1 = 12.0;
            p
        })
        .collect();
    Illustration {
        panels,
        legend: vec![(Role::Stock, "bar"), (Role::Part, "part")],
        note: "The example part analysed with and without a finished bar.".into(),
    }
}

/// The materials the material tip compares, by built-in id and short name: aluminium and
/// stainless steel, on the bar of [`GIVEN_BAR`] so that the roughing depths show.
pub const MATERIALS: [(&str, &str); 2] =
    [("en-aw-6082", "Aluminium"), ("x5crni18-10", "Stainless")];

/// The roughing passes on the example part planned in each of [`MATERIALS`], with the
/// cutting data and the cycle time the planner gives.
fn material(ctx: &Context) -> Illustration {
    let mut o = AnalysisOptions::default();
    o.stock.diameter = Some(GIVEN_BAR);
    let part = example::analysis_with(&ctx.inputs.machine, &o);
    let mut panels = Vec::new();
    for (id, name) in MATERIALS {
        let Some(m) = intuicam_tooling::builtin_material(id) else {
            continue;
        };
        let inputs = Inputs {
            material: m,
            ..ctx.inputs.clone()
        };
        let Ok(plan) = example::plan(&part, &inputs, PlanOverrides::default()) else {
            continue;
        };
        let Some(rough) = first(&plan, OperationKind::RoughTurning) else {
            continue;
        };
        let op = &plan.operations[rough];
        let w = &plan.workpiece;
        let back = -52.0;
        let stock = polygon(&[
            Zr::new(back, 0.0),
            Zr::new(w.stock_front, 0.0),
            Zr::new(w.stock_front, w.stock_radius),
            Zr::new(back, w.stock_radius),
        ]);
        let mut items = vec![
            Item::Region {
                rings: rings(&MultiPolygon(vec![stock])),
                role: Role::Stock,
                outline: false,
            },
            part_item(&plan),
        ];
        items.extend(lines(feed_runs(&op.path, w.stock_radius), Role::Feed, 1.0));
        let c = &op.cutting;
        let time: f64 = plan.operations.iter().map(|o| o.time_s).sum();
        panels.push(Panel {
            caption: format!(
                "{name}: {:.0} m/min, ap {}, {:.0} s",
                c.cutting_speed,
                mm(c.depth_of_cut),
                time
            ),
            z: (back, w.stock_front + 1.5),
            r: (0.0, w.stock_radius + 1.0),
            exaggerate: 1.0,
            items,
        });
    }
    Illustration {
        panels,
        legend: vec![(Role::Feed, "roughing passes")],
        note: format!(
            "The example part from a Ø{GIVEN_BAR:.0} bar, planned in each material; \
             the time is the whole program's."
        ),
    }
}

/// The example part planned in one setup and in two, from the multi-setup planner: the
/// finishing pass of the only setup, and of the second setup turned end for end.
fn setup_strategy(ctx: &Context) -> Illustration {
    use intuicam_cam::multi_setup::{plan_multi_setup, MultiSetupOptions, SetupStrategy};
    let i = &ctx.inputs;
    let a = &ctx.part;
    let req = intuicam_cam::PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &i.material,
        machine: &i.machine,
        tools: &i.tools,
        quality: i.quality,
        threads: &[],
        fits: &[],
    };
    let mut panels = Vec::new();
    for strategy in [SetupStrategy::SingleSetup, SetupStrategy::TwoSetup] {
        let Ok(m) = plan_multi_setup(
            &req,
            &MultiSetupOptions {
                strategy,
                ..MultiSetupOptions::default()
            },
        ) else {
            continue;
        };
        let (setup, caption) = match &m.op2 {
            Some(op2) => (
                op2,
                format!("Two setups, G55 shown: {:.0} s", m.total_cycle_time_s),
            ),
            None => (
                &m.op1,
                format!("One setup: {:.0} s, shoulder left", m.total_cycle_time_s),
            ),
        };
        panels.push(setup_plan_panel(&setup.plan, caption));
    }
    Illustration {
        panels,
        legend: vec![
            (Role::Stock, "material at the start"),
            (Role::Leftover, "left by the setup"),
            (Role::Finish, "finishing pass"),
            (Role::Chuck, "chuck jaws"),
        ],
        note: "The example part planned both ways; the time is the program's, without \
               the time to turn the part round."
            .into(),
    }
}

/// The material a setup starts from, the part, its finishing pass and the jaws.
fn setup_plan_panel(plan: &Plan, caption: String) -> Panel {
    use geo::BooleanOps;
    let w = &plan.workpiece;
    let jaw = 8.0;
    let back = w.chuck_face - 10.0;
    let r = w.stock_radius;
    // the jaws close on the part where it reaches into them, on the bar otherwise
    let grip = w
        .section
        .iter()
        .filter(|p| p.z <= w.chuck_face + 1e-6)
        .map(|p| p.r)
        .fold(0.0_f64, f64::max);
    let grip = if grip > 0.0 { grip.min(r) } else { r };
    // the bar behind the part stays in the chuck and is not drawn as left over
    let front_of_back = w.section.iter().map(|p| p.z).fold(f64::INFINITY, f64::min) - 0.1;
    let left = plan
        .operations
        .len()
        .checked_sub(1)
        .map(|k| material_after(plan, k).difference(&MultiPolygon(vec![polygon(&w.section)])));
    let mut items = vec![
        Item::Region {
            rings: rings(&w.stock()),
            role: Role::Stock,
            outline: false,
        },
        part_item(plan),
    ];
    if let Some(left) = left {
        // what the setup leaves outside the part, beyond the parting cut's slivers
        let big = MultiPolygon(
            left.0
                .into_iter()
                .filter(|p| {
                    geo::Area::unsigned_area(p) > 0.5
                        && p.exterior().0.iter().all(|c| c.x >= front_of_back - 1e-6)
                })
                .collect(),
        );
        items.push(Item::Region {
            rings: rings(&big),
            role: Role::Leftover,
            outline: false,
        });
    }
    if let Some(k) = first(plan, OperationKind::FinishTurning) {
        items.extend(lines(
            feed_runs(&plan.operations[k].path, r),
            Role::Finish,
            1.5,
        ));
    }
    items.push(Item::Region {
        rings: vec![band(back, w.chuck_face, grip, grip + jaw)],
        role: Role::Chuck,
        outline: false,
    });
    Panel {
        caption,
        z: (back, w.stock_front + 1.5),
        r: (0.0, r + jaw + 1.0),
        exaggerate: 1.0,
        items,
    }
}

/// The slender shaft planned in the chuck only and with the tailstock centre, from the
/// planner, with the lathe library that has centre drills (the default one has none).
fn tailstock(ctx: &Context) -> Illustration {
    use intuicam_tooling::{TailstockUse, ToolLibrary};
    let inputs = Inputs {
        tools: ToolLibrary::paulimot_12mm_with_drills(),
        ..ctx.inputs.clone()
    };
    let a = example::pin(&inputs.machine);
    let mut panels = Vec::new();
    for tailstock in [TailstockUse::Off, TailstockUse::Auto] {
        let Ok(plan) = example::plan_with(&a, &inputs, tailstock) else {
            continue;
        };
        let w = &plan.workpiece;
        let out = w.stock_front - w.chuck_face;
        let d = 2.0 * w.stock_radius;
        let centre: Vec<Vec<Zr>> = plan
            .operations
            .iter()
            .find(|o| !o.centre.is_empty())
            .map(|o| o.centre.clone())
            .unwrap_or_default();
        let held = !centre.is_empty();
        let support = if held {
            Support::Tailstock
        } else {
            Support::ChuckOnly
        };
        let (bent, most) = bent_outline(&plan, &inputs, support);
        let mut p = setup_plan_panel(
            &plan,
            if held {
                format!("With the centre: bends {most:.3} mm")
            } else {
                format!("{:.1} × Ø out: bends {most:.3} mm", out / d)
            },
        );
        if held {
            p.items.push(Item::Region {
                rings: centre,
                role: Role::Chuck,
                outline: false,
            });
        }
        // the bend shows instead of the finishing pass
        p.items.retain(|i| {
            !matches!(
                i,
                Item::Line {
                    role: Role::Finish,
                    ..
                }
            )
        });
        p.items.push(Item::Line {
            pts: bent,
            role: Role::Ink,
            width: 1.5,
        });
        p.z.1 += 14.0;
        p.r.1 += 4.0;
        p.exaggerate = 2.0;
        panels.push(p);
    }
    Illustration {
        panels,
        legend: vec![
            (Role::Ink, "diameter it turns"),
            (Role::Chuck, "jaws, centre"),
        ],
        note: format!(
            "A Ø20 × 140 shaft planned both ways; how far it bends under {BENDING_FORCE:.0} N, \
             drawn {BEND_EXAGGERATION:.0} times."
        ),
    }
}

/// The force the tailstock tip bends the shaft with (N), about its finishing force.
pub const BENDING_FORCE: f64 = 100.0;
/// How many times the tailstock tip draws the bending.
pub const BEND_EXAGGERATION: f64 = 100.0;

/// The part's outline where the tool turns it, pushed away from the axis by how far the
/// work bends with [`BENDING_FORCE`] at that point (cantilever or propped cantilever,
/// `intuicam_tooling::slenderness`), drawn [`BEND_EXAGGERATION`] times.
fn bent_outline(plan: &Plan, inputs: &Inputs, support: Support) -> (Vec<Zr>, f64) {
    let w = &plan.workpiece;
    let front = w
        .section
        .iter()
        .map(|p| p.z)
        .fold(f64::NEG_INFINITY, f64::max);
    let back = w.section.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let radius = |z: f64| -> f64 {
        // the largest radius of the section's points within half a millimetre of z
        w.section
            .iter()
            .filter(|p| p.r > 0.0)
            .zip(w.section.iter().skip(1))
            .filter(|(a, b)| (a.z.min(b.z) - 1e-9..=a.z.max(b.z) + 1e-9).contains(&z))
            .map(|(a, b)| a.r.max(b.r))
            .fold(0.0, f64::max)
    };
    let length = front - w.chuck_face;
    let (e, _) = youngs_modulus(&inputs.material);
    let beam = Beam::sample(length, e, 200, |x| {
        let z = w.chuck_face + x;
        if z < back {
            (2.0 * w.stock_radius, 0.0)
        } else {
            (2.0 * radius(z).max(0.1), 0.0)
        }
    });
    let n = 80;
    let mut most = 0.0_f64;
    let pts = (0..=n)
        .map(|i| {
            let z = back + (front - back) * f64::from(i) / f64::from(n);
            let d = beam.deflection_at(BENDING_FORCE, z - w.chuck_face, support);
            most = most.max(d);
            Zr::new(z, radius(z) + d * BEND_EXAGGERATION)
        })
        .collect();
    (pts, most)
}
