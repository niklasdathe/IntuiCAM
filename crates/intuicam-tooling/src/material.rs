//! Workpiece materials.

use serde::{Deserialize, Serialize};

/// ISO 513 material group, which drives insert grade and cutting-speed choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IsoGroup {
    /// Steel.
    P,
    /// Stainless steel.
    M,
    /// Cast iron.
    K,
    /// Non-ferrous metals (aluminium, copper alloys) and plastics.
    N,
    /// Heat-resistant super alloys and titanium.
    S,
    /// Hardened steel.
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
            Self::S => "S – super alloys / titanium",
            Self::H => "H – hardened steel",
        }
    }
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
    /// Specific cutting force `kc1.1` for a 1 mm x 1 mm chip, N/mm².
    pub kc11: f64,
    /// Kienzle exponent `mc`.
    pub mc: f64,
    /// Density in g/cm³ (for stock mass).
    pub density: f64,
    /// Multiplier applied to the group's reference cutting speed (machinability).
    pub speed_factor: f64,
}

impl Material {
    /// Specific cutting force (N/mm²) at average chip thickness `h` (mm), Kienzle.
    #[must_use]
    pub fn specific_cutting_force(&self, h: f64) -> f64 {
        self.kc11 * h.max(0.01).powf(-self.mc)
    }
}

/// Built-in materials covering every ISO group.
///
/// **Unverified data.** The Kienzle constants `kc1.1` and `mc` are typical textbook
/// magnitudes and have not yet been checked value by value against a published table
/// (Sandvik CMC / ISCAR material groups / König–Klocke). See `docs/references.md`;
/// until then they only steer the power check, never a safety limit.
#[must_use]
pub fn builtin_materials() -> Vec<Material> {
    let m = |id: &str, name: &str, group, kc11, mc, density, speed_factor| Material {
        id: id.into(),
        name: name.into(),
        group,
        kc11,
        mc,
        density,
        speed_factor,
    };
    vec![
        m(
            "s235",
            "Structural steel S235JR (1.0038)",
            IsoGroup::P,
            1780.0,
            0.17,
            7.85,
            1.1,
        ),
        m(
            "c45",
            "Carbon steel C45 (1.0503)",
            IsoGroup::P,
            1680.0,
            0.26,
            7.85,
            1.0,
        ),
        m(
            "42crmo4",
            "Alloy steel 42CrMo4 (1.7225), QT",
            IsoGroup::P,
            1820.0,
            0.26,
            7.85,
            0.8,
        ),
        m(
            "11smnpb30",
            "Free-cutting steel 11SMnPb30 (1.0718)",
            IsoGroup::P,
            1400.0,
            0.18,
            7.85,
            1.3,
        ),
        m(
            "x5crni18-10",
            "Stainless steel X5CrNi18-10 (1.4301)",
            IsoGroup::M,
            2350.0,
            0.21,
            7.9,
            1.0,
        ),
        m(
            "en-gjl-250",
            "Grey cast iron EN-GJL-250",
            IsoGroup::K,
            1150.0,
            0.20,
            7.2,
            1.0,
        ),
        m(
            "en-aw-6082",
            "Aluminium EN AW-6082 (AlSi1MgMn)",
            IsoGroup::N,
            800.0,
            0.23,
            2.7,
            1.0,
        ),
        m(
            "cuzn39pb3",
            "Brass CuZn39Pb3 (CW614N)",
            IsoGroup::N,
            780.0,
            0.18,
            8.47,
            0.7,
        ),
        m("pom", "Plastic POM-C", IsoGroup::N, 300.0, 0.20, 1.41, 0.9),
        m(
            "ti6al4v",
            "Titanium Ti6Al4V (3.7165)",
            IsoGroup::S,
            1370.0,
            0.21,
            4.43,
            1.0,
        ),
        m(
            "hardened-55hrc",
            "Hardened steel 55 HRC",
            IsoGroup::H,
            2900.0,
            0.24,
            7.85,
            1.0,
        ),
    ]
}

/// Looks up a built-in material by id.
#[must_use]
pub fn builtin_material(id: &str) -> Option<Material> {
    builtin_materials().into_iter().find(|m| m.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn ids_are_unique() {
        let all = builtin_materials();
        let mut ids: Vec<_> = all.iter().map(|m| m.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
    }
}
