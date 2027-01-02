//! Workpiece materials.

use serde::{Deserialize, Serialize};

/// ISO 513 main application group of the workpiece material (DIN ISO 513:2014-05, Table 5),
/// which drives insert grade and cutting-speed choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IsoGroup {
    /// Steel: all kinds of steel and cast steel except stainless steel with an austenitic
    /// structure.
    P,
    /// Stainless steel: austenitic and austenitic-ferritic steel and cast steel.
    M,
    /// Cast iron: grey, nodular (spheroidal graphite) and malleable cast iron.
    K,
    /// Non-ferrous metals: aluminium and other non-ferrous metals, non-metallic materials.
    N,
    /// Special alloys and titanium: heat-resistant alloys based on iron, nickel and cobalt,
    /// titanium and titanium alloys.
    S,
    /// Hard materials: hardened steel, hardened cast iron, chilled cast iron.
    H,
}

impl IsoGroup {
    /// Human-readable name.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::P => "P – steel",
            Self::M => "M – stainless steel",
            Self::K => "K – cast iron",
            Self::N => "N – non-ferrous",
            Self::S => "S – special alloys and titanium",
            Self::H => "H – hard materials",
        }
    }

    /// Identification colour (ISO 513 Table 5): blue, yellow, red, green, brown, grey.
    #[must_use]
    pub fn colour(self) -> &'static str {
        match self {
            Self::P => "blue",
            Self::M => "yellow",
            Self::K => "red",
            Self::N => "green",
            Self::S => "brown",
            Self::H => "grey",
        }
    }
}

/// A workpiece material group of VDI 3323 as cutting-tool makers tabulate it, with its
/// ISO 513 main group and Kienzle constants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialGroup {
    /// Group number, 1 to 41.
    pub number: u8,
    /// ISO 513 main application group.
    pub iso: IsoGroup,
    /// Material and condition.
    pub name: &'static str,
    /// Specific cutting force `kc1.1` for a chip of 1 mm² section and 1 mm thickness
    /// (N/mm²), where given.
    pub kc11: Option<f64>,
    /// Kienzle exponent `mc`, where given.
    pub mc: Option<f64>,
}

const fn g(number: u8, iso: IsoGroup, name: &'static str, kc11: f64, mc: f64) -> MaterialGroup {
    MaterialGroup {
        number,
        iso,
        name,
        kc11: Some(kc11),
        mc: Some(mc),
    }
}

/// The 41 material groups "according to DIN / ISO 513 and VDI 3323" with `kc1.1` and
/// `mc`, as ISCAR's catalogue tabulates them ("Materials and grades: material groups",
/// page 1112). Groups 29 and 30 (plastics, hard rubber) have no values there; for groups
/// 38 to 41 the page gives no `mc`, and ISCAR's feed recommendation sheets (leaflets
/// 5088 and 5092, "Cutting recommendations for the complete line") give 0.25, 0.25, 0.27
/// and 0.27 with the same `kc1.1`. Those leaflets differ from the page in four groups
/// (2: 1525; 4: 1675; 36: 1160 and 0.24; 37: 1245 and 0.24): the catalogue page is
/// followed.
pub const MATERIAL_GROUPS: [MaterialGroup; 41] = {
    use IsoGroup::{H, K, M, N, P, S};
    [
        g(1, P, "non-alloy steel, < 0.25 % C, annealed", 1350.0, 0.21),
        g(2, P, "non-alloy steel, ≥ 0.25 % C, annealed", 1500.0, 0.22),
        g(
            3,
            P,
            "non-alloy steel, < 0.55 % C, quenched and tempered",
            1675.0,
            0.24,
        ),
        g(4, P, "non-alloy steel, ≥ 0.55 % C, annealed", 1700.0, 0.24),
        g(
            5,
            P,
            "non-alloy steel, ≥ 0.55 % C, quenched and tempered",
            1900.0,
            0.24,
        ),
        g(6, P, "low alloy steel, annealed", 1775.0, 0.24),
        g(
            7,
            P,
            "low alloy steel, quenched and tempered, 930 N/mm²",
            1675.0,
            0.24,
        ),
        g(
            8,
            P,
            "low alloy steel, quenched and tempered, 1000 N/mm²",
            1725.0,
            0.24,
        ),
        g(
            9,
            P,
            "low alloy steel, quenched and tempered, 1200 N/mm²",
            1800.0,
            0.24,
        ),
        g(10, P, "high alloyed and tool steel, annealed", 2450.0, 0.23),
        g(
            11,
            P,
            "high alloyed and tool steel, quenched and tempered",
            2500.0,
            0.23,
        ),
        g(
            12,
            P,
            "stainless steel, ferritic / martensitic",
            1875.0,
            0.21,
        ),
        g(13, P, "stainless steel, martensitic", 1875.0, 0.21),
        g(14, M, "stainless steel, austenitic, duplex", 2150.0, 0.20),
        g(15, K, "grey cast iron, ferritic / pearlitic", 1150.0, 0.20),
        g(16, K, "grey cast iron, pearlitic", 1350.0, 0.28),
        g(17, K, "nodular cast iron, ferritic", 1225.0, 0.25),
        g(18, K, "nodular cast iron, pearlitic", 1350.0, 0.28),
        g(19, K, "malleable cast iron, ferritic", 1225.0, 0.25),
        g(20, K, "malleable cast iron, pearlitic", 1420.0, 0.30),
        g(
            21,
            N,
            "aluminium wrought alloy, not hardenable",
            700.0,
            0.25,
        ),
        g(22, N, "aluminium wrought alloy, hardenable", 800.0, 0.25),
        g(
            23,
            N,
            "aluminium cast alloy, ≤ 12 % Si, not hardenable",
            700.0,
            0.25,
        ),
        g(
            24,
            N,
            "aluminium cast alloy, ≤ 12 % Si, hardenable",
            700.0,
            0.25,
        ),
        g(
            25,
            N,
            "aluminium cast alloy, > 12 % Si, high temperature",
            750.0,
            0.25,
        ),
        g(26, N, "copper alloy, > 1 % Pb, free cutting", 700.0, 0.27),
        g(27, N, "brass", 700.0, 0.27),
        g(28, N, "electrolytic copper", 700.0, 0.27),
        MaterialGroup {
            number: 29,
            iso: N,
            name: "duroplastics, fibre plastics",
            kc11: None,
            mc: None,
        },
        MaterialGroup {
            number: 30,
            iso: N,
            name: "hard rubber",
            kc11: None,
            mc: None,
        },
        g(
            31,
            S,
            "heat-resistant alloy, Fe based, annealed",
            2600.0,
            0.24,
        ),
        g(
            32,
            S,
            "heat-resistant alloy, Fe based, hardened",
            3100.0,
            0.24,
        ),
        g(
            33,
            S,
            "heat-resistant alloy, Ni or Co based, annealed",
            3300.0,
            0.24,
        ),
        g(
            34,
            S,
            "heat-resistant alloy, Ni or Co based, hardened",
            3300.0,
            0.24,
        ),
        g(
            35,
            S,
            "heat-resistant alloy, Ni or Co based, cast",
            3300.0,
            0.24,
        ),
        g(36, S, "titanium, pure, Rm 400 N/mm²", 1700.0, 0.23),
        g(
            37,
            S,
            "titanium alloy, alpha + beta, hardened, Rm 1050 N/mm²",
            2110.0,
            0.22,
        ),
        g(38, H, "hardened steel, 55 HRC", 4600.0, 0.25),
        g(39, H, "hardened steel, 60 HRC", 4700.0, 0.25),
        g(40, H, "chilled cast iron, cast", 4600.0, 0.27),
        g(41, H, "cast iron, hardened, 55 HRC", 4500.0, 0.27),
    ]
};

/// The material group with this number.
#[must_use]
pub fn material_group(number: u8) -> Option<&'static MaterialGroup> {
    MATERIAL_GROUPS.iter().find(|g| g.number == number)
}

/// A workpiece material.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Material {
    /// Stable identifier (`"c45"`).
    pub id: String,
    /// Display name.
    pub name: String,
    /// ISO 513 group.
    pub group: IsoGroup,
    /// VDI 3323 material group number (see [`MATERIAL_GROUPS`]), when it has one.
    pub vdi3323: Option<u8>,
    /// Specific cutting force `kc1.1` for a 1 mm x 1 mm chip, N/mm².
    pub kc11: f64,
    /// Kienzle exponent `mc`.
    pub mc: f64,
    /// Density in g/cm³ (for stock mass).
    pub density: f64,
    /// Multiplier applied to the group's reference cutting speed (machinability).
    pub speed_factor: f64,
    /// Stress (N/mm²) at which the material is damaged: the minimum yield strength
    /// `ReH` / `Rp0.2` of the delivery condition, or the minimum tensile strength `Rm`
    /// of a brittle material that has no yield point (grey cast iron). `None` where it
    /// is not known: the wall guard then does not check the material.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yield_strength: Option<f64>,
    /// Poisson's ratio `ν`, where known (enters the shell length of the wall guard).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poisson_ratio: Option<f64>,
}

impl Material {
    /// Specific cutting force (N/mm²) at average chip thickness `h` (mm), Kienzle.
    #[must_use]
    pub fn specific_cutting_force(&self, h: f64) -> f64 {
        self.kc11 * h.max(0.01).powf(-self.mc)
    }

    /// `(standard, designation)` of a built-in material that goes by its standard's name: the
    /// number of EN 10027-2 for steel, EN 573-1 for aluminium, EN 1412 for brass and EN 1560
    /// for cast iron.
    #[must_use]
    pub fn standard_designation(&self) -> Option<(&'static str, &'static str)> {
        if builtin_material(&self.id)?.name != self.name {
            return None;
        }
        let (_, all) = DESIGNATIONS.iter().find(|(id, _)| *id == self.id)?;
        all.iter().find_map(|d| {
            let standard = match *d {
                d if d.starts_with("1.") => "EN 10027-2",
                d if d.starts_with("EN AW-") => "EN 573-1",
                d if d.starts_with("CW") => "EN 1412",
                d if d.starts_with("EN-GJL-") => "EN 1560",
                _ => return None,
            };
            Some((standard, *d))
        })
    }
}

/// Built-in materials covering every ISO group.
///
/// Each metal is placed in its VDI 3323 group and takes that group's `kc1.1` and `mc` from
/// [`MATERIAL_GROUPS`] (ISCAR, catalogue page 1112). POM has no group with values; its
/// constants are a typical magnitude, **unverified**. Densities and speed factors are
/// typical values, **unverified**.
///
/// Strengths (`yield_strength`, N/mm², minimum values) and Poisson's ratios:
/// - S235JR 235 (`ReH`, by its designation: EN 10027-1 names steel by its minimum yield
///   strength), EN-GJL-250 250 (`Rm`, by its designation, EN 1561: the minimum tensile
///   strength; grey iron has no yield point): **verified** by the designation rule.
/// - C45+N 340 (EN 10083-2, d ≤ 16 mm), 42CrMo4+QT 750 (EN 10083-3, 16 < d ≤ 40 mm),
///   11SMnPb30+C 375 (EN 10277-3, 16 < d ≤ 40 mm), X5CrNi18-10 annealed 190 (EN 10088-3),
///   EN AW-6082 T6 250 (EN 755-2, D ≤ 20 mm), CuZn39Pb3 R430 250 (EN 12164),
///   Ti6Al4V 828 (ASTM B348 Grade 5), 55 HRC steel 1500 and POM-C 65 (typical data
///   sheets): **unverified**, the standards are paywalled; values as widely tabulated.
/// - `ν` 0.3 for steel and aluminium (EN 1993-1-1 §3.2.6, EN 1999-1-1 §3.2.5), 0.26 grey
///   iron, 0.34 brass and titanium, 0.35 POM: typical values, **unverified**.
#[must_use]
pub fn builtin_materials() -> Vec<Material> {
    let m = |id: &str, name: &str, vdi: u8, density, speed_factor, (re, nu): (f64, f64)| {
        let g = material_group(vdi).expect("a VDI 3323 group");
        Material {
            id: id.into(),
            name: name.into(),
            group: g.iso,
            vdi3323: Some(vdi),
            kc11: g.kc11.expect("kc1.1 of the group"),
            mc: g.mc.expect("mc of the group"),
            density,
            speed_factor,
            yield_strength: Some(re),
            poisson_ratio: Some(nu),
        }
    };
    vec![
        m(
            "s235",
            "Structural steel S235JR (1.0038)",
            1,
            7.85,
            1.1,
            (235.0, 0.3),
        ),
        m(
            "c45",
            "Carbon steel C45 (1.0503), normalized",
            2,
            7.85,
            1.0,
            (340.0, 0.3),
        ),
        m(
            "42crmo4",
            "Alloy steel 42CrMo4 (1.7225), QT",
            8,
            7.85,
            0.8,
            (750.0, 0.3),
        ),
        m(
            "11smnpb30",
            "Free-cutting steel 11SMnPb30 (1.0718)",
            1,
            7.85,
            1.3,
            (375.0, 0.3),
        ),
        m(
            "x5crni18-10",
            "Stainless steel X5CrNi18-10 (1.4301)",
            14,
            7.9,
            1.0,
            (190.0, 0.3),
        ),
        m(
            "en-gjl-250",
            "Grey cast iron EN-GJL-250",
            16,
            7.2,
            1.0,
            (250.0, 0.26),
        ),
        m(
            "en-aw-6082",
            "Aluminium EN AW-6082 (AlSi1MgMn)",
            22,
            2.7,
            1.0,
            (250.0, 0.3),
        ),
        m(
            "cuzn39pb3",
            "Brass CuZn39Pb3 (CW614N)",
            26,
            8.47,
            0.7,
            (250.0, 0.34),
        ),
        Material {
            id: "pom".into(),
            name: "Plastic POM-C".into(),
            group: IsoGroup::N,
            vdi3323: None,
            kc11: 300.0,
            mc: 0.20,
            density: 1.41,
            speed_factor: 0.9,
            yield_strength: Some(65.0),
            poisson_ratio: Some(0.35),
        },
        m(
            "ti6al4v",
            "Titanium Ti6Al4V (3.7165)",
            37,
            4.43,
            1.0,
            (828.0, 0.34),
        ),
        m(
            "hardened-55hrc",
            "Hardened steel 55 HRC",
            38,
            7.85,
            1.0,
            (1500.0, 0.3),
        ),
    ]
}

/// Looks up a built-in material by id.
#[must_use]
pub fn builtin_material(id: &str) -> Option<Material> {
    builtin_materials().into_iter().find(|m| m.id == id)
}

/// Designations that name exactly one built-in material: the name and number of its
/// standard (EN 10027-1 and -2 for steel, EN 573-1 and -2 for aluminium, EN 1412 for brass,
/// EN 1560 for cast iron) and the older German numbers of DIN 17007. Grades of other systems
/// (AISI, JIS) are left out: they are near, not equal.
const DESIGNATIONS: &[(&str, &[&str])] = &[
    ("s235", &["S235JR", "S235", "1.0038"]),
    ("c45", &["C45", "1.0503"]),
    ("42crmo4", &["42CrMo4", "1.7225"]),
    ("11smnpb30", &["11SMnPb30", "1.0718"]),
    ("x5crni18-10", &["X5CrNi18-10", "1.4301"]),
    ("en-gjl-250", &["EN-GJL-250", "GJL-250"]),
    ("en-aw-6082", &["EN AW-6082", "6082", "AlSi1MgMn", "3.2315"]),
    ("cuzn39pb3", &["CuZn39Pb3", "CW614N", "2.0401"]),
    ("pom", &["POM-C"]),
    ("ti6al4v", &["Ti6Al4V", "TiAl6V4", "3.7165"]),
];

/// The built-in material whose standard designation stands in `name` (`"C45"`,
/// `"1.0503 (C45+N)"`, `"EN AW-6082 T6"`), whatever the case and the separators. `None` when
/// no designation is there, when two of different materials are, or when a hardness (HRC) is
/// given, as the cutting values are not those of hardened steel. Never a guess: `"Steel"`
/// names no material.
#[must_use]
pub fn material_designated(name: &str) -> Option<Material> {
    let words = words(name);
    if words.iter().any(|w| w.ends_with("HRC")) {
        return None;
    }
    // a designation is a run of whole words, so C45 is not found in C45E
    let has = |designation: &str| {
        let wanted = self::words(designation).concat();
        (0..words.len()).any(|i| {
            let mut run = String::new();
            words[i..].iter().any(|w| {
                run.push_str(w);
                run == wanted
            })
        })
    };
    let mut found = DESIGNATIONS
        .iter()
        .filter(|(_, all)| all.iter().any(|d| has(d)));
    let (id, _) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    builtin_material(id)
}

/// The letters and digits of `name` in capitals, split at everything else but a point
/// between digits (as in `1.0503`).
fn words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.to_uppercase().chars().collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(char::is_ascii_digit)
    };
    let mut words = vec![String::new()];
    for (i, c) in chars.iter().enumerate() {
        let point = *c == '.' && digit(i.checked_sub(1)) && digit(Some(i + 1));
        if c.is_alphanumeric() || point {
            words.last_mut().expect("one word at least").push(*c);
        } else {
            words.push(String::new());
        }
    }
    words.retain(|w| !w.is_empty());
    words
}

/// A material a part file states: what it is called there, and its density.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatedMaterial {
    /// Its names in the file: the identifier and the description, those given.
    pub names: Vec<String>,
    /// Density in g/cm³.
    pub density: Option<f64>,
}

impl StatedMaterial {
    /// The names as shown to the user (`"C45, Carbon steel"`).
    #[must_use]
    pub fn label(&self) -> String {
        self.names.join(", ")
    }
}

/// What a part file's statements about its material come to.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialFromFile {
    /// The built-in material the file names, to plan with.
    pub material: Option<Material>,
    /// What to tell the user.
    pub note: String,
    /// Whether the user should look at the material: the file does not settle it, or its
    /// density does not fit.
    pub check: bool,
}

/// Densities further apart than this (as a fraction) are taken as different materials. Our own
/// choice: wide enough for a rounded steel or aluminium value, narrow enough to tell metals
/// apart.
const DENSITY_MISFIT: f64 = 0.05;

/// The material a part file states, against the one `chosen` now. `None` when the file says
/// nothing that matters: no material, or only a density that fits the chosen one.
#[must_use]
pub fn material_from_file(
    stated: &[StatedMaterial],
    chosen: &Material,
) -> Option<MaterialFromFile> {
    let (first, more) = stated.split_first()?;
    let ask = |note: String| {
        Some(MaterialFromFile {
            material: None,
            note,
            check: true,
        })
    };
    if !more.is_empty() {
        let all: Vec<String> = stated.iter().map(StatedMaterial::label).collect();
        return ask(format!(
            "the file names several materials ({}): choose the one to be cut",
            all.join("; ")
        ));
    }
    let named: Vec<Material> = first
        .names
        .iter()
        .filter_map(|n| material_designated(n))
        .collect();
    let material = named
        .first()
        .filter(|m| named.iter().all(|o| o.id == m.id))
        .cloned();
    let judged = material.as_ref().unwrap_or(chosen);
    let misfit = first
        .density
        .filter(|d| (d / judged.density - 1.0).abs() > DENSITY_MISFIT)
        .map(|d| {
            format!(
                "its {d:.2} g/cm³ does not fit the chosen material ({:.2} g/cm³)",
                judged.density
            )
        });
    let label = first.label();
    match (material, misfit) {
        (Some(m), None) => Some(MaterialFromFile {
            material: Some(m),
            note: format!("from the file: {label}"),
            check: false,
        }),
        (Some(m), Some(misfit)) => Some(MaterialFromFile {
            material: Some(m),
            note: format!("from the file: {label}, but {misfit}"),
            check: true,
        }),
        (None, misfit) if !label.is_empty() => ask(format!(
            "the file says \"{label}\", not which grade: choose the material{}",
            misfit.map_or(String::new(), |m| format!(" ({m})"))
        )),
        (None, Some(misfit)) => ask(format!("the file gives a density: {misfit}")),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: EN 10027-1/-2 (S235JR = 1.0038, C45 = 1.0503, 42CrMo4 = 1.7225, X5CrNi18-10 =
    // 1.4301), EN 573-3 (EN AW-6082 = AlSi1MgMn), EN 1412 (CW614N = CuZn39Pb3): the names and
    // numbers of one material, as published steel and copper keys pair them.
    #[test]
    fn a_standard_designation_names_its_material() {
        for (name, id) in [
            ("S235JR", "s235"),
            ("1.0038", "s235"),
            ("C45", "c45"),
            ("1.0503 (C45+N)", "c45"),
            ("42 CrMo 4", "42crmo4"),
            ("1.7225", "42crmo4"),
            ("x5crni18-10", "x5crni18-10"),
            ("Edelstahl 1.4301", "x5crni18-10"),
            ("EN AW-6082 T6", "en-aw-6082"),
            ("AlSi1MgMn", "en-aw-6082"),
            ("CW614N", "cuzn39pb3"),
            ("EN-GJL-250", "en-gjl-250"),
            ("Ti-6Al-4V", "ti6al4v"),
            ("POM-C", "pom"),
        ] {
            let found = material_designated(name).map(|m| m.id);
            assert_eq!(found.as_deref(), Some(id), "{name}");
        }
    }

    // Reference: the same standards: C45E (1.1191), 42CrMoS4 (1.7227), X2CrNi18-9 (1.4307)
    // and EN AW-6061 are other materials; a family name or a hardened steel is none of them.
    #[test]
    fn what_names_no_material_here_is_not_guessed() {
        for name in [
            "Steel",
            "Aluminium",
            "C45E",
            "42CrMoS4",
            "1.4307",
            "11.0503",
            "EN AW-6061",
            "POM-H",
            "42CrMo4 55 HRC",
            "42CrMo4 55HRC",
            "C45 / S235JR",
            "",
        ] {
            assert_eq!(material_designated(name), None, "{name}");
        }
    }

    // No outside reference for the wording and the 5 % limit (regression); the densities are
    // those of EN 1993-1-1 §3.2.6 (steel 7850 kg/m³) and EN 1999-1-1 §3.2.5 (aluminium 2700).
    #[test]
    fn the_file_chooses_the_material_or_asks() {
        let c45 = builtin_material("c45").unwrap();
        let stated = |names: &[&str], density| StatedMaterial {
            names: names.iter().map(ToString::to_string).collect(),
            density,
        };
        let of = |s: &[StatedMaterial]| {
            material_from_file(s, &c45).map(|f| (f.material.map(|m| m.id), f.check, f.note))
        };
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[stated(&[], Some(7.85))]), None);
        let (m, check, _) = of(&[stated(&["6082", "Aluminium"], Some(2.7))]).unwrap();
        assert_eq!((m.as_deref(), check), (Some("en-aw-6082"), false));
        // the grade counts, the density is pointed out
        let (m, check, note) = of(&[stated(&["C45"], Some(2.7))]).unwrap();
        assert_eq!((m.as_deref(), check), (Some("c45"), true));
        assert!(note.contains("2.70 g/cm³"), "{note}");
        // unknown, only a wrong density, two materials, two grades for one: ask
        for s in [
            vec![stated(&["Steel"], Some(7.85))],
            vec![stated(&[], Some(2.7))],
            vec![stated(&["C45"], None), stated(&["S235JR"], None)],
            vec![stated(&["C45", "S235JR"], None)],
        ] {
            let (m, check, note) = of(&s).unwrap();
            assert_eq!((m, check), (None, true), "{note}");
        }
    }

    // Reference: Kienzle's law kc = kc1.1 · h^(−mc) (Kienzle 1952; Sandvik formula
    // sheet): kc equals kc1.1 at h = 1 mm and grows for thinner chips.
    #[test]
    fn kienzle_rises_for_thin_chips() {
        let m = builtin_material("c45").unwrap();
        assert!(m.specific_cutting_force(0.05) > m.specific_cutting_force(0.3));
        assert!((m.specific_cutting_force(1.0) - m.kc11).abs() < 1e-9);
        let h: f64 = 0.2;
        assert!((m.specific_cutting_force(h) - m.kc11 * h.powf(-m.mc)).abs() < 1e-9);
    }

    // Reference: ISCAR catalogue, "Materials and grades: material groups", page 1112
    // (according to DIN / ISO 513 and VDI 3323), spot values; ISO 513:2014 Table 5 for the
    // main groups (ferritic and martensitic stainless steel are P, austenitic M).
    #[test]
    fn groups_follow_the_iscar_table() {
        assert_eq!(MATERIAL_GROUPS.len(), 41);
        for (i, g) in MATERIAL_GROUPS.iter().enumerate() {
            assert_eq!(usize::from(g.number), i + 1);
        }
        let v = |n: u8| {
            let g = material_group(n).unwrap();
            (g.iso, g.kc11, g.mc)
        };
        use IsoGroup::{H, K, M, N, P, S};
        assert_eq!(v(1), (P, Some(1350.0), Some(0.21)));
        assert_eq!(v(9), (P, Some(1800.0), Some(0.24)));
        assert_eq!(v(12), (P, Some(1875.0), Some(0.21)));
        assert_eq!(v(14), (M, Some(2150.0), Some(0.20)));
        assert_eq!(v(20), (K, Some(1420.0), Some(0.30)));
        assert_eq!(v(22), (N, Some(800.0), Some(0.25)));
        assert_eq!(v(29), (N, None, None));
        assert_eq!(v(37), (S, Some(2110.0), Some(0.22)));
        assert_eq!(v(41), (H, Some(4500.0), Some(0.27)));
        // every built-in metal carries its group's constants
        for m in builtin_materials() {
            if let Some(g) = m.vdi3323.and_then(material_group) {
                assert_eq!((m.group, Some(m.kc11), Some(m.mc)), (g.iso, g.kc11, g.mc));
            }
        }
        assert_eq!(builtin_material("c45").unwrap().kc11, 1500.0);
        assert_eq!(IsoGroup::S.colour(), "brown");
    }

    #[test]
    fn ids_are_unique() {
        let all = builtin_materials();
        let mut ids: Vec<_> = all.iter().map(|m| m.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
    }
}
