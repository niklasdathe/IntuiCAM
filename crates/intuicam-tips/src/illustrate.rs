//! The drawings of the tips.

use geo::MultiPolygon;
use intuicam_analysis::PartAnalysis;
use intuicam_cam::config::polygon;
use intuicam_cam::simulate::remove;
use intuicam_cam::{MoveKind, OperationKind, Plan, PlanOverrides, RoughingStrategy, Toolpath};
use intuicam_geom::lathe::Zr;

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
