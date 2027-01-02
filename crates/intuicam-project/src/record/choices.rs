//! Choices of the record, and the settings they are: changed operations, clampings, tailstock,
//! bar stop, parting off and the way programs are written.

use std::collections::{BTreeMap, BTreeSet};

use intui_model::{
    Choice, Extensions, Facts, Id, Link, Operation, OperationChoice, Side, Tool, TurningOperation,
};
use intuicam_cam::{
    OperationKind, OperationOverride, PlanOverrides, RoughingStrategy, SetupStrategy,
};
use intuicam_post::{Dialect, PostOptions};
use intuicam_tooling::tool::ToolKind;
use intuicam_tooling::{TailstockUse, ToolLibrary};
use serde_json::{json, Map, Value};

use super::{settle, Settled, Wish};

/// The extension for what ISO 14649 has no word for.
pub const TURNING: &str = "turning";

/// The settings that choices are.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    /// Of the first and the second clamping.
    pub overrides: [PlanOverrides; 2],
    pub setup_strategy: SetupStrategy,
    pub tailstock: TailstockUse,
    pub bar_stop: bool,
    pub partial_parting: bool,
    pub part_off_separately: bool,
    pub dialect: Option<Dialect>,
    pub post: PostOptions,
}

impl Default for Chosen {
    fn default() -> Self {
        Self {
            overrides: Default::default(),
            setup_strategy: SetupStrategy::Auto,
            tailstock: TailstockUse::Off,
            bar_stop: false,
            partial_parting: true,
            part_off_separately: false,
            dialect: None,
            post: PostOptions::default(),
        }
    }
}

const KINDS: [OperationKind; 14] = [
    OperationKind::Facing,
    OperationKind::FinishFacing,
    OperationKind::Drilling,
    OperationKind::CentreDrilling,
    OperationKind::RoughTurning,
    OperationKind::RoughBoring,
    OperationKind::FinishTurning,
    OperationKind::FinishBoring,
    OperationKind::RestBoring,
    OperationKind::BackTurning,
    OperationKind::Grooving,
    OperationKind::FaceGrooving,
    OperationKind::Threading,
    OperationKind::PartingOff,
];

/// The name of an operation in the record, and the side where the name leaves it open.
#[must_use]
pub fn operation(kind: OperationKind) -> (Operation, Option<Side>) {
    use OperationKind as K;
    use TurningOperation as T;
    let of = |t: T, side| (Operation::Turning(t), side);
    let (outer, inner) = (Some(Side::Outer), Some(Side::Inner));
    let extra = |name: &str| (Operation::Other(format!("{TURNING}:{name}")), None);
    match kind {
        K::Facing => of(T::FacingRough, None),
        K::FinishFacing => of(T::FacingFinish, None),
        K::Drilling => of(T::Drilling, None),
        K::CentreDrilling => of(T::CenterDrilling, None),
        K::RoughTurning => of(T::ContouringRough, outer),
        K::RoughBoring => of(T::ContouringRough, inner),
        K::FinishTurning => of(T::ContouringFinish, outer),
        K::FinishBoring => of(T::ContouringFinish, inner),
        K::Grooving => of(T::GroovingFinish, None),
        K::Threading => of(T::ThreadingFinish, None),
        K::PartingOff => of(T::CuttingIn, None),
        K::BackTurning => extra("back_turning"),
        K::RestBoring => extra("rest_boring"),
        K::FaceGrooving => extra("face_grooving"),
    }
}

/// What a person changed in one operation of one clamping.
#[derive(Debug, Clone, PartialEq)]
struct Change {
    edit: OperationOverride,
    finish_allowance: Option<f64>,
    roughing: Option<RoughingStrategy>,
}

fn change(c: &OperationChoice, tool_ids: &BTreeMap<String, String>) -> Option<Change> {
    let same = |k: &&OperationKind| operation(**k) == (c.operation.clone(), c.side);
    let kind = *KINDS.iter().find(same)?;
    let tool_id = match c.tool {
        None => None,
        Some(id) => Some(tool_ids.get(&id.to_string())?.clone()),
    };
    let word = c.extensions.get(TURNING).and_then(|t| t.get("roughing"));
    let roughing = match word.and_then(Value::as_str) {
        None => None,
        Some("longitudinal") => Some(RoughingStrategy::Longitudinal),
        Some("transverse") => Some(RoughingStrategy::Transverse),
        Some(_) => return None,
    };
    let outside = kind == OperationKind::RoughTurning;
    if !outside && (c.allowance_mm.is_some() || roughing.is_some()) {
        return None;
    }
    Some(Change {
        edit: OperationOverride {
            kind,
            enabled: !c.leave_out,
            tool_id,
            cutting_speed: c.cutting_speed_m_per_min,
            feed_per_rev: c.feed_mm_per_rev,
            depth_of_cut: c.depth_of_cut_mm,
        },
        finish_allowance: c.allowance_mm,
        roughing,
    })
}

/// A choice that IntuiCAM can use.
#[derive(Debug, Clone, PartialEq)]
enum Meaning {
    /// In the first, the second or (`None`) every clamping.
    Change(Option<u64>, Box<Change>),
    Clampings(SetupStrategy),
    Tailstock(TailstockUse),
    BarStop(bool),
    PartOff {
        separately: bool,
        leave_web: bool,
    },
    Program(Dialect, Box<PostOptions>),
}

fn meaning(choice: &Choice, tool_ids: &BTreeMap<String, String>) -> Option<Meaning> {
    Some(match choice {
        Choice::Operation(o) => {
            if o.clamping.is_some_and(|c| c > 2) {
                return None;
            }
            Meaning::Change(o.clamping, Box::new(change(o, tool_ids)?))
        }
        Choice::Clampings { count: 1, .. } => Meaning::Clampings(SetupStrategy::SingleSetup),
        Choice::Clampings { count: 2, .. } => Meaning::Clampings(SetupStrategy::TwoSetup),
        Choice::Tailstock {
            when_needed,
            reading_mm,
            ..
        } => Meaning::Tailstock(match (when_needed, reading_mm) {
            (false, _) => TailstockUse::Off,
            (true, None) => TailstockUse::Auto,
            (true, Some(mm)) => TailstockUse::At(*mm),
        }),
        Choice::BarStop { pull_to_stop, .. } => Meaning::BarStop(*pull_to_stop),
        Choice::PartOff {
            separately,
            leave_web,
            ..
        } => Meaning::PartOff {
            separately: *separately,
            leave_web: *leave_web,
        },
        Choice::Program {
            dialect, options, ..
        } => {
            let mut all = post_json(&PostOptions::default());
            for (key, value) in options {
                all.insert(key.clone(), value.clone());
            }
            let post: PostOptions = serde_json::from_value(Value::Object(all)).ok()?;
            // an option this version does not have would be lost
            let known = post_json(&post);
            if options.keys().any(|k| !known.contains_key(k)) {
                return None;
            }
            Meaning::Program(Dialect::from_id(dialect)?, Box::new(post))
        }
        _ => return None,
    })
}

fn post_json(post: &PostOptions) -> Map<String, Value> {
    match serde_json::to_value(post) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// The word of a dialect, as machines name it too ([`Dialect::from_id`]).
fn dialect_word(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Fanuc => "fanuc",
        Dialect::LinuxCnc => "linuxcnc",
    }
}

fn read(
    facts: &Facts,
    tool_ids: &BTreeMap<String, String>,
) -> (Vec<(Id<Choice>, (), Meaning)>, Vec<String>) {
    let (mut used, mut left) = (Vec::new(), Vec::new());
    for (id, c) in &facts.making.choices {
        let steers = |l: &Link| matches!(l, Link::Steers { choice, .. } if choice == id);
        let tied = facts.links.keys().any(steers);
        match meaning(c, tool_ids).filter(|_| !tied) {
            Some(m) => used.push((*id, (), m)),
            None => left.push(format!(
                "{}: IntuiCAM does not use this choice; it stays in the file",
                match c {
                    Choice::Operation(o) => format!("changed {}", o.operation.word()),
                    Choice::Program { dialect, .. } => format!("program in {dialect}"),
                    Choice::Other(u) => u.kind.clone(),
                    _ => "how the part is made".into(),
                }
            )),
        }
    }
    (used, left)
}

/// The settings that the choices are, and what could not be used. `post` is the dialect of the
/// machine.
#[must_use]
pub fn chosen(
    facts: &Facts,
    tool_ids: &BTreeMap<String, String>,
    post: &str,
) -> (Chosen, Vec<String>) {
    let (used, notes) = read(facts, tool_ids);
    let mut out = Chosen::default();
    for (_, (), m) in used {
        match m {
            Meaning::Change(clamping, c) => {
                let of = match clamping {
                    Some(n) => usize::from(n == 2)..=usize::from(n == 2),
                    None => 0..=1,
                };
                for o in &mut out.overrides[of] {
                    o.finish_allowance = c.finish_allowance.or(o.finish_allowance);
                    o.roughing = c.roughing.or(o.roughing);
                    let none = OperationOverride {
                        kind: c.edit.kind,
                        ..OperationOverride::default()
                    };
                    if c.edit != none {
                        o.operations.push(c.edit.clone());
                    }
                }
            }
            Meaning::Clampings(s) => out.setup_strategy = s,
            Meaning::Tailstock(t) => out.tailstock = t,
            Meaning::BarStop(b) => out.bar_stop = b,
            Meaning::PartOff {
                separately,
                leave_web,
            } => {
                out.part_off_separately = separately;
                out.partial_parting = leave_web;
            }
            Meaning::Program(dialect, options) => {
                out.dialect = (Dialect::from_id(post) != Some(dialect)).then_some(dialect);
                out.post = *options;
            }
        }
    }
    for o in &mut out.overrides {
        o.operations
            .sort_by_key(|e| KINDS.iter().position(|k| *k == e.kind));
    }
    (out, notes)
}

/// The tool as the record has it.
fn tool(t: &intuicam_tooling::tool::Tool) -> Tool {
    let mut out = Tool {
        name: t.name.clone(),
        number: (t.number > 0).then_some(u64::from(t.number)),
        ..Tool::default()
    };
    if let ToolKind::Turning { insert, holder, .. } = &t.kind {
        for (standard, code) in [("ISO 1832", insert), ("ISO 5608", holder)] {
            if !code.is_empty() {
                out.designations.insert(standard.into(), code.clone());
            }
        }
    }
    if let Ok(g) = t.geometry() {
        // symbols of ISO 13399, as `CuttingGeometry` names them
        for (symbol, value) in [
            ("RE", g.nose_radius),
            ("KAPR", g.entering_angle_deg),
            ("EPSR", g.included_angle_deg),
            ("CW", g.width),
        ] {
            if value > 0.0 {
                out.properties.insert(symbol.into(), json!(value));
            }
        }
    }
    out
}

/// Writes the choices, and the tools they name, into the facts. `tool_ids` says which tool of
/// the library each of the record's is, and is kept up to date.
pub fn write(
    facts: &mut Facts,
    chosen: &Chosen,
    dialect: Dialect,
    library: &ToolLibrary,
    tool_ids: &mut BTreeMap<String, String>,
    file: &[u8; 32],
) {
    let Chosen {
        overrides,
        setup_strategy,
        tailstock,
        bar_stop,
        partial_parting,
        part_off_separately,
        dialect: own_dialect,
        post,
    } = chosen;
    let mut wishes: Vec<Wish<Choice, ()>> = Vec::new();
    let mut wish = |place: String, value: Choice| {
        wishes.push(Wish {
            place,
            value,
            on: (),
        });
    };
    for (clamping, o) in (1..).zip(overrides) {
        let PlanOverrides {
            operations,
            finish_allowance,
            roughing,
        } = o;
        for kind in KINDS {
            let (name, side) = operation(kind);
            let mut c = OperationChoice::new(name);
            c.side = side;
            let none = c.clone();
            let usable = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
            // the first of a kind is the one that counts
            if let Some(e) = operations.iter().find(|e| e.kind == kind) {
                c.leave_out = !e.enabled;
                c.cutting_speed_m_per_min = usable(e.cutting_speed);
                c.feed_mm_per_rev = usable(e.feed_per_rev);
                c.depth_of_cut_mm = usable(e.depth_of_cut);
                let of_library = e
                    .tool_id
                    .as_ref()
                    .and_then(|id| library.tools.iter().find(|t| t.id == *id));
                if let Some(t) = of_library {
                    let known = tool_ids.iter().find(|(_, own)| **own == t.id);
                    let id = known
                        .and_then(|(id, _)| Id::parse(id))
                        .unwrap_or_else(|| Id::of_import(file, &t.id));
                    tool_ids.insert(id.to_string(), t.id.clone());
                    let now = tool(t);
                    let kept = facts.making.tools.entry(id).or_default();
                    kept.name = now.name;
                    kept.number = now.number;
                    kept.designations = now.designations;
                    kept.properties.extend(now.properties);
                    c.tool = Some(id);
                }
            }
            if kind == OperationKind::RoughTurning {
                c.allowance_mm = finish_allowance.filter(|a| a.is_finite() && *a >= 0.0);
                if let Some(r) = roughing {
                    let word = match r {
                        RoughingStrategy::Longitudinal => "longitudinal",
                        RoughingStrategy::Transverse => "transverse",
                    };
                    c.extensions
                        .insert(TURNING.into(), json!({ "roughing": word }));
                }
            }
            if c != none {
                c.clamping = Some(clamping);
                let side = side.map_or("", Side::word);
                let place = format!("{clamping}/{}/{side}", c.operation.word());
                wish(place, Choice::Operation(c));
            }
        }
    }
    let extensions = Extensions::new;
    if let Some(count) = match setup_strategy {
        SetupStrategy::Auto => None,
        SetupStrategy::SingleSetup => Some(1),
        SetupStrategy::TwoSetup => Some(2),
    } {
        let c = Choice::Clampings {
            count,
            extensions: extensions(),
        };
        wish("clampings".into(), c);
    }
    if tailstock.wanted() {
        let c = Choice::Tailstock {
            when_needed: true,
            reading_mm: match tailstock {
                TailstockUse::At(mm) => Some(*mm),
                _ => None,
            },
            extensions: extensions(),
        };
        wish("tailstock".into(), c);
    }
    if *bar_stop {
        let c = Choice::BarStop {
            pull_to_stop: true,
            extensions: extensions(),
        };
        wish("bar-stop".into(), c);
    }
    let usual = Chosen::default();
    if (*partial_parting, *part_off_separately)
        != (usual.partial_parting, usual.part_off_separately)
    {
        let c = Choice::PartOff {
            separately: *part_off_separately,
            leave_web: *partial_parting,
            extensions: extensions(),
        };
        wish("part-off".into(), c);
    }
    let mut options = post_json(post);
    let usual = post_json(&usual.post);
    options.retain(|k, v| usual.get(k) != Some(v));
    if own_dialect.is_some() || !options.is_empty() {
        let c = Choice::Program {
            dialect: dialect_word(dialect).into(),
            options,
            extensions: extensions(),
        };
        wish("program".into(), c);
    }

    let (used, _) = read(facts, tool_ids);
    let Settled { set, gone } = settle(
        &used,
        wishes,
        |w| meaning(&w.value, tool_ids),
        |a, b| match (a, b) {
            (Meaning::Change(a, x), Meaning::Change(b, y)) => a == b && x.edit.kind == y.edit.kind,
            _ => std::mem::discriminant(a) == std::mem::discriminant(b),
        },
        |place| Id::of_import(file, place),
        |id| facts.making.choices.contains_key(id),
    );
    let choices = &mut facts.making.choices;
    for id in gone {
        choices.remove(&id);
    }
    for (id, wish) in set {
        let mut new = wish.value;
        if let Some(old) = choices.get(&id) {
            keep_extensions(old, &mut new);
        }
        choices.insert(id, new);
    }
    // a tool of ours that no choice names any more
    let named: BTreeSet<Id<Tool>> = choices
        .values()
        .filter_map(|c| match c {
            Choice::Operation(o) => o.tool,
            _ => None,
        })
        .collect();
    tool_ids.retain(|id, _| {
        let Some(id) = Id::parse(id) else {
            return false;
        };
        let keep = named.contains(&id);
        if !keep {
            facts.making.tools.remove(&id);
        }
        keep
    });
}

/// What other extensions said on the choice stays.
fn keep_extensions(old: &Choice, new: &mut Choice) {
    fn of(c: &Choice) -> Option<&Extensions> {
        match c {
            Choice::Operation(o) => Some(&o.extensions),
            Choice::Clampings { extensions, .. }
            | Choice::Tailstock { extensions, .. }
            | Choice::BarStop { extensions, .. }
            | Choice::PartOff { extensions, .. }
            | Choice::Program { extensions, .. } => Some(extensions),
            Choice::Other(_) => None,
        }
    }
    let kept: Extensions = of(old)
        .into_iter()
        .flatten()
        .filter(|(name, _)| *name != TURNING)
        .map(|(n, v)| (n.clone(), v.clone()))
        .collect();
    match new {
        Choice::Operation(o) => o.extensions.extend(kept),
        Choice::Clampings { extensions, .. }
        | Choice::Tailstock { extensions, .. }
        | Choice::BarStop { extensions, .. }
        | Choice::PartOff { extensions, .. }
        | Choice::Program { extensions, .. } => extensions.extend(kept),
        Choice::Other(_) => {}
    }
}
