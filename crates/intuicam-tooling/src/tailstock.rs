//! A tailstock that is slid along its rail by hand, and where it stands.
//!
//! No control moves it, so its place is a number the operator reads off a scale on the rail:
//! the distance (mm) from the spindle nose to the front of its head. The head carries a
//! quill with the live centre, which a knob runs out into the work.

use intuicam_geom::Zr;
use serde::{Deserialize, Serialize};

use crate::centre::{CentreHole, LiveCentre};

/// The tailstock of a machine. Lengths in mm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tailstock {
    /// What the scale reads at the front of the chuck jaws.
    pub jaw_face: f64,
    /// Nearest and farthest place of the head's front, on the scale.
    pub travel: [f64; 2],
    /// Where it stands when it is not used, on the scale.
    pub parked: f64,
    /// Shortest and longest way the quill stands out of the head.
    pub quill_out: [f64; 2],
    /// How far the quill is meant to stand out at work.
    pub quill_work: f64,
    /// The live centre, with the quill as its head ([`LiveCentre::head_diameter`]); its
    /// `head_length` is not used.
    pub centre: LiveCentre,
    /// Outline of the head behind its front (`z = 0`), as steps `(z, r)` that each hold
    /// from there to the next; the last closes it with `r = 0`.
    pub head: Vec<Zr>,
    /// How far the column under the head stands from the spindle axis, on the side away
    /// from the tools.
    pub column: f64,
}

/// Where a tailstock stands during a setup. `z` in the setup's coordinates (work zero, +Z
/// towards the tailstock).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TailstockPlace {
    /// Reading on the scale (mm).
    pub reading: f64,
    /// Front of the head.
    pub head_z: f64,
    /// How far the quill stands out of it (mm).
    pub quill_out: f64,
    /// `true` when its centre holds the work: it is brought here once the centre hole is
    /// drilled and pushed back to [`Tailstock::parked`] before the work is cut off.
    /// `false` when it only stands here, its quill back, all the time.
    pub supports: bool,
}

/// What to do with the tailstock.
///
/// Written as `false`, `true` or the reading on the scale, so that files from before there
/// was a position still load.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(from = "Written", into = "Written")]
pub enum TailstockUse {
    /// Not used: it stands parked.
    #[default]
    Off,
    /// Slender work is held in its centre, at the place the planner chooses.
    Auto,
    /// As [`Self::Auto`], but it stands at this reading of its scale (mm). When the work
    /// does not need it, the tools are kept off it there.
    At(f64),
}

impl TailstockUse {
    /// `true` when slender work may be held in the centre.
    #[must_use]
    pub fn wanted(self) -> bool {
        self != Self::Off
    }
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Written {
    Used(bool),
    At(f64),
}

impl From<Written> for TailstockUse {
    fn from(w: Written) -> Self {
        match w {
            Written::Used(false) => Self::Off,
            Written::Used(true) => Self::Auto,
            Written::At(mm) => Self::At(mm),
        }
    }
}

impl From<TailstockUse> for Written {
    fn from(u: TailstockUse) -> Self {
        match u {
            TailstockUse::Off => Self::Used(false),
            TailstockUse::Auto => Self::Used(true),
            TailstockUse::At(mm) => Self::At(mm),
        }
    }
}

impl std::str::FromStr for TailstockUse {
    type Err = String;

    /// `off`, `auto` or the reading on the scale.
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "off" => Ok(Self::Off),
            "auto" => Ok(Self::Auto),
            _ => match s.parse::<f64>() {
                Ok(mm) if mm.is_finite() && mm > 0.0 => Ok(Self::At(mm)),
                _ => Err(format!(
                    "'{s}' is not off, auto or a position on the tailstock's scale in mm"
                )),
            },
        }
    }
}

impl Tailstock {
    /// The tailstock at `reading` with its centre in `hole`, the work's front face at
    /// `z = 0` and the jaws' front at `jaws_z`.
    ///
    /// # Errors
    ///
    /// Why it cannot hold the work there.
    pub fn holding(
        &self,
        reading: f64,
        hole: &CentreHole,
        jaws_z: f64,
    ) -> Result<TailstockPlace, String> {
        let [near, far] = self.travel;
        if !(near - 1e-9..=far + 1e-9).contains(&reading) {
            return Err(format!(
                "it slides from {near:.0} to {far:.0} on its scale, not to {reading:.0}"
            ));
        }
        let quill = self.quill_front(hole);
        let head_z = jaws_z + reading - self.jaw_face;
        let quill_out = head_z - quill;
        let [least, most] = self.quill_out;
        if !(least - 1e-9..=most + 1e-9).contains(&quill_out) {
            let at = |out: f64| quill + out - jaws_z + self.jaw_face;
            return Err(format!(
                "at {reading:.0} on its scale the centre does not reach the work: it has to \
                 stand between {:.0} and {:.0}",
                at(least).max(near).ceil(),
                at(most).min(far).floor()
            ));
        }
        Ok(TailstockPlace {
            reading,
            head_z,
            quill_out,
            supports: true,
        })
    }

    /// The readings, in whole mm, at which the centre reaches the work with the quill at
    /// least [`Self::quill_work`] out, the nearest to that first.
    #[must_use]
    pub fn readings(&self, hole: &CentreHole, jaws_z: f64) -> Vec<f64> {
        let at = |out: f64| self.quill_front(hole) + out - jaws_z + self.jaw_face;
        // half a millimetre less is still the quill's working length on a scale in mm
        let (first, last) = (at(self.quill_work).round(), at(self.quill_out[1]));
        std::iter::successors(Some(first.max(self.travel[0].ceil())), |r| Some(r + 1.0))
            .take_while(|&r| r <= last.min(self.travel[1]))
            .collect()
    }

    /// The tailstock at `reading` with its quill back, holding nothing.
    #[must_use]
    pub fn standing(&self, reading: f64, jaws_z: f64) -> TailstockPlace {
        TailstockPlace {
            reading,
            head_z: jaws_z + reading - self.jaw_face,
            quill_out: self.quill_out[0],
            supports: false,
        }
    }

    /// The quill and the head at `place`, in convex parts about the spindle axis.
    #[must_use]
    pub fn body(&self, place: &TailstockPlace) -> Vec<Vec<Zr>> {
        let ring = |z0: f64, z1: f64, r: f64| {
            vec![
                Zr::new(z0, 0.0),
                Zr::new(z1, 0.0),
                Zr::new(z1, r),
                Zr::new(z0, r),
            ]
        };
        let front = place.head_z;
        let quill = self.centre.head_diameter / 2.0;
        std::iter::once(ring(front - place.quill_out, front, quill))
            .chain(
                self.head
                    .windows(2)
                    .map(|w| ring(front + w[0].z, front + w[1].z, w[0].r)),
            )
            .collect()
    }

    /// The live centre in front of the quill at `place`, in convex parts.
    #[must_use]
    pub fn point(&self, place: &TailstockPlace) -> Vec<Vec<Zr>> {
        let tip = place.head_z - place.quill_out - self.centre.point_length;
        let mut parts = self.centre.parts_from(tip);
        parts.truncate(2);
        parts
    }

    /// Back end of the head at `place`.
    #[must_use]
    pub fn back(&self, place: &TailstockPlace) -> f64 {
        place.head_z + self.head.last().map_or(0.0, |p| p.z)
    }

    /// Largest radius of the head (mm).
    #[must_use]
    pub fn head_radius(&self) -> f64 {
        self.head.iter().map(|p| p.r).fold(0.0, f64::max)
    }

    /// Front of the quill when its centre bears in `hole` in the face at `z = 0`.
    fn quill_front(&self, hole: &CentreHole) -> f64 {
        self.centre.point_length - hole.tip_depth()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MachineProfile;

    fn intui() -> Tailstock {
        MachineProfile::intui_lathe().tailstock.unwrap()
    }

    // Reference: IntuiLATHE `mechanics/params/tailstock.yaml` 0.2.0: the head goes to 190
    // from the spindle nose, where the work ends 147 mm from it or 63 mm (rounded there)
    // out of the jaws, the quill 23 mm out and the face 20 mm in front of it. There the tip
    // stands 4 mm in the work, which a hole Ø4·2·tan 30° does here.
    #[test]
    fn the_nearest_place_holds_work_63_mm_out_of_the_jaws() {
        let t = intui();
        let hole = CentreHole {
            diameter: 8.0 * 30f64.to_radians().tan(),
            ..CentreHole::sizes()[3]
        };
        let jaws = -(147.0 - 74.5);
        assert_eq!(t.readings(&hole, jaws)[0], 190.0);
        let p = t.holding(190.0, &hole, jaws).unwrap();
        assert!((p.quill_out - 23.0).abs() < 1e-9 && (p.head_z - 43.0).abs() < 1e-9);
        // 9 mm shorter work: only the quill all the way out still reaches it
        assert!(t.holding(190.0, &hole, jaws + 9.0).is_ok());
        assert!(t.holding(190.0, &hole, jaws + 9.1).is_err());
        assert!(t.readings(&hole, jaws + 9.1).is_empty());
        let e = t.holding(230.0, &hole, jaws).unwrap_err();
        assert!(e.contains("between 190 and 199"), "{e}");
        assert!(t.holding(189.0, &hole, jaws).is_err());
    }

    // Reference: none outside; regression test of the file format: projects saved before
    // the position existed hold `true` or `false`.
    #[test]
    fn an_old_choice_still_loads() {
        for (text, u) in [
            ("false", TailstockUse::Off),
            ("true", TailstockUse::Auto),
            ("236.0", TailstockUse::At(236.0)),
        ] {
            assert_eq!(serde_json::from_str::<TailstockUse>(text).unwrap(), u);
            assert_eq!(serde_json::to_string(&u).unwrap(), text);
        }
        assert_eq!(
            serde_json::from_str::<TailstockUse>("236").unwrap(),
            TailstockUse::At(236.0)
        );
        assert_eq!("236".parse(), Ok(TailstockUse::At(236.0)));
        assert_eq!("auto".parse(), Ok(TailstockUse::Auto));
        assert!("behind".parse::<TailstockUse>().is_err());
    }
}
