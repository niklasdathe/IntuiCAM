//! Axial drill holders, Morse taper shanks, ER collet holders, and station adapters.
//!
//! Conventions follow ISO 841 / DIN 66217:
//! - In the lathe half-plane `(z, r)`, the drill tip sits at `(0, 0)`, the flutes run along
//!   `+z` up to `stickout`, and the holder extends behind the flutes (`z >= stickout`).
//! - Any body of revolution about the drill axis (Morse taper, drill chuck, ER collet nut
//!   and chuck body, turret sleeve) has radial projection equal to its half-section
//!   `(z, r >= 0)`.
//! - An off-axis rectangular [`AdapterKind::ToolpostBlock`] spanning `x ∈ [x0, x1]` and
//!   `y ∈ [-h/2, +h/2]` has exact radial projection `[r_min, r_max]` where `r_min = 0` when
//!   `0 ∈ [x0, x1]` (otherwise `min(|x0|, |x1|)`) and `r_max = max(|x0|, |x1|).hypot(h/2)`.
//!
//! Standards:
//! - DIN 228-1 / ISO 296: Morse taper dimensions (MT0–MT6).
//! - ISO 15488:2003 / DIN 6499: ER collet sizes (ER11–ER40) and Form D nut diameters.
//!   Axial nut lengths and typical keyless chuck housing sizes are shop estimates and are
//!   marked **unverified** where indicated.

use std::fmt;

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::{box_mesh, revolve};
use intuicam_geom::{DVec3, Frame, TriMesh};
use serde::{Deserialize, Serialize};

/// Standardized Morse taper sizes (DIN 228-1 / ISO 296).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MorseTaper {
    /// MT0 (MK0).
    Mt0,
    /// MT1 (MK1).
    Mt1,
    /// MT2 (MK2).
    Mt2,
    /// MT3 (MK3).
    Mt3,
    /// MT4 (MK4).
    Mt4,
    /// MT5 (MK5).
    Mt5,
    /// MT6 (MK6).
    Mt6,
}

/// Dimensions of a Morse taper per DIN 228-1 / ISO 296 (mm).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorseTaperSpec {
    /// Large-end diameter `D` at the gauge plane (mm).
    pub large_diameter: f64,
    /// Taper ratio `1 : taper_ratio` on diameter (`(D - d) / l`).
    pub taper_ratio: f64,
    /// Standard socket gauge length `l1` (mm).
    pub gauge_length: f64,
    /// Standard tang shank length `l2` (mm).
    pub tang_length: f64,
}

impl MorseTaper {
    /// Returns the DIN 228-1 / ISO 296 dimensions for this Morse taper size.
    #[must_use]
    pub const fn spec(self) -> MorseTaperSpec {
        // Reference: DIN 228-1 / ISO 296 (MT0 gauge length l1 is unverified against the
        // paywalled DIN sheet; taper ratios, large diameters, and MT1–MT6 lengths match
        // published DIN 228-1 / ISO 296 engineering tables).
        match self {
            Self::Mt0 => MorseTaperSpec {
                large_diameter: 9.045,
                taper_ratio: 19.212,
                gauge_length: 50.0,
                tang_length: 56.5,
            },
            Self::Mt1 => MorseTaperSpec {
                large_diameter: 12.065,
                taper_ratio: 20.047,
                gauge_length: 53.5,
                tang_length: 62.0,
            },
            Self::Mt2 => MorseTaperSpec {
                large_diameter: 17.780,
                taper_ratio: 20.020,
                gauge_length: 64.0,
                tang_length: 75.0,
            },
            Self::Mt3 => MorseTaperSpec {
                large_diameter: 23.825,
                taper_ratio: 19.922,
                gauge_length: 81.0,
                tang_length: 94.0,
            },
            Self::Mt4 => MorseTaperSpec {
                large_diameter: 31.267,
                taper_ratio: 19.254,
                gauge_length: 102.5,
                tang_length: 117.5,
            },
            Self::Mt5 => MorseTaperSpec {
                large_diameter: 44.399,
                taper_ratio: 19.002,
                gauge_length: 129.5,
                tang_length: 149.5,
            },
            Self::Mt6 => MorseTaperSpec {
                large_diameter: 63.348,
                taper_ratio: 19.180,
                gauge_length: 182.0,
                tang_length: 210.0,
            },
        }
    }

    /// Diameter at `axial_len` mm toward the small end from the gauge diameter `D` (mm).
    #[must_use]
    pub fn small_diameter_at(self, axial_len: f64) -> f64 {
        let s = self.spec();
        (s.large_diameter - axial_len.max(0.0) / s.taper_ratio).max(0.5)
    }

    /// Taper half-angle in degrees (`atan(1 / (2 * taper_ratio))`).
    #[must_use]
    pub fn half_angle_deg(self) -> f64 {
        (0.5 / self.spec().taper_ratio).atan().to_degrees()
    }

    /// Parses `"MT2"`, `"MK2"`, `"MT0"`..`"MT6"`, case-insensitive.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim().to_ascii_uppercase();
        let num = t
            .strip_prefix("MT")
            .or_else(|| t.strip_prefix("MK"))
            .unwrap_or(&t);
        match num.trim() {
            "0" => Some(Self::Mt0),
            "1" => Some(Self::Mt1),
            "2" => Some(Self::Mt2),
            "3" => Some(Self::Mt3),
            "4" => Some(Self::Mt4),
            "5" => Some(Self::Mt5),
            "6" => Some(Self::Mt6),
            _ => None,
        }
    }
}

impl fmt::Display for MorseTaper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = match self {
            Self::Mt0 => 0,
            Self::Mt1 => 1,
            Self::Mt2 => 2,
            Self::Mt3 => 3,
            Self::Mt4 => 4,
            Self::Mt5 => 5,
            Self::Mt6 => 6,
        };
        write!(f, "MT{n}")
    }
}

/// Standardized ER collet sizes (ISO 15488:2003 / DIN 6499).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErColletSize {
    /// ER11 (`0.5..=7.0` mm).
    Er11,
    /// ER16 (`0.5..=10.0` mm).
    Er16,
    /// ER20 (`1.0..=13.0` mm).
    Er20,
    /// ER25 (`1.0..=16.0` mm).
    Er25,
    /// ER32 (`2.0..=20.0` mm).
    Er32,
    /// ER40 (`3.0..=26.0` mm).
    Er40,
}

/// Clamping nut style for an ER collet chuck (ISO 15488:2003 Table 3 / manufacturer styles).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ErNutType {
    /// Standard hexagonal / slotted Form D nut (ISO 15488 Table 3).
    #[default]
    Standard,
    /// Slim A-type nut (reduced outer diameter, same thread where defined).
    SlimA,
    /// Mini M-type nut (finer thread, smallest outer diameter where defined).
    MiniM,
}

/// Key dimensions of an ER collet size per ISO 15488:2003 / DIN 6499 (mm).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ErColletSpec {
    /// Nominal collet outer diameter (mm).
    pub collet_diameter: f64,
    /// Overall collet length (mm).
    pub collet_length: f64,
    /// Smallest nominal tool shank clamped (mm).
    pub min_shank: f64,
    /// Largest nominal tool shank clamped (mm).
    pub max_shank: f64,
    /// Standard Form B collet collapse range (mm).
    pub collapse: f64,
    /// Outer diameter of the standard Form D nut (mm, ISO 15488 Table 3).
    pub nut_od_standard: f64,
    /// Outer diameter of the slim A-type nut (mm; falls back to standard where unstandardized).
    pub nut_od_slim: f64,
    /// Outer diameter of the mini M-type nut (mm; falls back to standard where unstandardized).
    pub nut_od_mini: f64,
    /// Typical axial length of the clamping nut protruding ahead of the chuck face (mm, **unverified**).
    pub typical_nut_length: f64,
}

impl ErColletSize {
    /// Returns ISO 15488:2003 / DIN 6499 dimensions for this ER collet size.
    #[must_use]
    pub const fn spec(self) -> ErColletSpec {
        // Reference: ISO 15488:2003 / DIN 6499 collet diameters, lengths, clamping ranges,
        // and Form D nut outer diameters (`typical_nut_length` is a shop estimate, unverified).
        match self {
            Self::Er11 => ErColletSpec {
                collet_diameter: 11.5,
                collet_length: 18.0,
                min_shank: 0.5,
                max_shank: 7.0,
                collapse: 0.5,
                nut_od_standard: 19.0,
                nut_od_slim: 19.0,
                nut_od_mini: 16.0,
                typical_nut_length: 12.0,
            },
            Self::Er16 => ErColletSpec {
                collet_diameter: 17.0,
                collet_length: 27.5,
                min_shank: 0.5,
                max_shank: 10.0,
                collapse: 1.0,
                nut_od_standard: 32.0,
                nut_od_slim: 28.0,
                nut_od_mini: 22.0,
                typical_nut_length: 18.0,
            },
            Self::Er20 => ErColletSpec {
                collet_diameter: 21.0,
                collet_length: 31.5,
                min_shank: 1.0,
                max_shank: 13.0,
                collapse: 1.0,
                nut_od_standard: 35.0,
                nut_od_slim: 34.0,
                nut_od_mini: 28.0,
                typical_nut_length: 20.0,
            },
            Self::Er25 => ErColletSpec {
                collet_diameter: 26.0,
                collet_length: 34.0,
                min_shank: 1.0,
                max_shank: 16.0,
                collapse: 1.0,
                nut_od_standard: 42.0,
                nut_od_slim: 42.0,
                nut_od_mini: 35.0,
                typical_nut_length: 22.0,
            },
            Self::Er32 => ErColletSpec {
                collet_diameter: 33.0,
                collet_length: 40.0,
                min_shank: 2.0,
                max_shank: 20.0,
                collapse: 1.0,
                nut_od_standard: 50.0,
                nut_od_slim: 50.0,
                nut_od_mini: 50.0,
                typical_nut_length: 24.0,
            },
            Self::Er40 => ErColletSpec {
                collet_diameter: 41.0,
                collet_length: 46.0,
                min_shank: 3.0,
                max_shank: 26.0,
                collapse: 1.0,
                nut_od_standard: 63.0,
                nut_od_slim: 63.0,
                nut_od_mini: 63.0,
                typical_nut_length: 27.0,
            },
        }
    }

    /// Outer diameter (mm) of `nut` for this ER collet size.
    #[must_use]
    pub const fn nut_od(self, nut: ErNutType) -> f64 {
        let s = self.spec();
        match nut {
            ErNutType::Standard => s.nut_od_standard,
            ErNutType::SlimA => s.nut_od_slim,
            ErNutType::MiniM => s.nut_od_mini,
        }
    }

    /// `true` when `shank_diameter` (mm) lies within this collet size's clamping range.
    #[must_use]
    pub fn clamps(self, shank_diameter: f64) -> bool {
        let s = self.spec();
        shank_diameter >= s.min_shank - 1e-9 && shank_diameter <= s.max_shank + 1e-9
    }

    /// Parses `"ER11"`..`"ER40"`, case-insensitive.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_uppercase().as_str() {
            "ER11" => Some(Self::Er11),
            "ER16" => Some(Self::Er16),
            "ER20" => Some(Self::Er20),
            "ER25" => Some(Self::Er25),
            "ER32" => Some(Self::Er32),
            "ER40" => Some(Self::Er40),
            _ => None,
        }
    }
}

impl fmt::Display for ErColletSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Er11 => "ER11",
            Self::Er16 => "ER16",
            Self::Er20 => "ER20",
            Self::Er25 => "ER25",
            Self::Er32 => "ER32",
            Self::Er40 => "ER40",
        };
        f.write_str(s)
    }
}

/// How a tool station is mounted on the lathe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StationMountKind {
    /// Axial bore on an indexing drum/disc turret (tools point along `-Z`).
    #[default]
    TurretAxial,
    /// Radial pocket on an indexing turret (tools point along `-X`).
    TurretRadial,
    /// Quick-change or four-way toolpost block on the cross slide.
    Toolpost,
    /// Morse taper socket in the manual or programmable tailstock quill.
    TailstockQuill,
    /// Gang-plate slot on the cross slide.
    GangSlot,
}

impl StationMountKind {
    /// Human-readable display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::TurretAxial => "axial turret station",
            Self::TurretRadial => "radial turret station",
            Self::Toolpost => "toolpost block",
            Self::TailstockQuill => "tailstock quill",
            Self::GangSlot => "gang plate slot",
        }
    }
}

/// Adapter or mounting body behind a chuck or collet holder (mm).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AdapterKind {
    /// Exposed Morse taper arbor behind a drill chuck or holder.
    MorseTaperArbor {
        /// Morse taper size (DIN 228-1).
        taper: MorseTaper,
        /// Exposed taper length behind the chuck body (mm).
        exposed_length: f64,
    },
    /// Rectangular toolpost mounting block clamping an axial collet holder on the cross slide.
    ToolpostBlock {
        /// Cross-slide (`X`) width of the block (mm).
        width: f64,
        /// Vertical (`Y`) height of the block (mm).
        height: f64,
        /// Axial (`Z`) length of the block behind the collet chuck body (mm).
        length: f64,
        /// `X` coordinate of the block centre relative to the spindle axis (`0.0` = centred).
        center_offset_x: f64,
    },
    /// Coaxial turret mounting sleeve / flange behind an ER collet holder.
    TurretSleeve {
        /// Sleeve outer diameter (mm).
        outer_diameter: f64,
        /// Sleeve length behind any front flange (mm).
        length: f64,
        /// Optional front locating flange diameter (mm).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flange_diameter: Option<f64>,
        /// Axial thickness of the front flange (mm).
        #[serde(default)]
        flange_length: f64,
    },
}

/// One coaxial frustum/cylinder segment of an axial holder in `(z, r)` relative to the drill tip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AxialSegment {
    /// Front axial coordinate `z0` (mm, relative to drill tip).
    pub z0: f64,
    /// Back axial coordinate `z1` (`z1 > z0`, mm).
    pub z1: f64,
    /// Outer radius at `z0` (mm).
    pub r0: f64,
    /// Outer radius at `z1` (mm).
    pub r1: f64,
}

impl AxialSegment {
    /// Closed counter-clockwise trapezoid in the `(z, r)` half-plane (`r >= 0`).
    #[must_use]
    pub fn to_polygon(self) -> Vec<Zr> {
        vec![
            Zr::new(self.z0, 0.0),
            Zr::new(self.z1, 0.0),
            Zr::new(self.z1, self.r1),
            Zr::new(self.z0, self.r0),
        ]
    }
}

/// Physical drill holder style and dimensions (mm).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DrillHolderKind {
    /// Keyless or keyed drill chuck mounted on a Morse taper arbor (e.g. MK2 1–13 mm).
    KeylessChuck {
        /// Minimum clamped drill diameter (mm).
        capacity_min: f64,
        /// Maximum clamped drill diameter (mm).
        capacity_max: f64,
        /// Front clamping jaw/nose diameter (mm).
        nose_diameter: f64,
        /// Main cylindrical body outer diameter (mm).
        body_diameter: f64,
        /// Overall chuck body length from nose to arbor shoulder (mm).
        body_length: f64,
        /// Mounting Morse taper (DIN 228-1).
        taper: MorseTaper,
        /// Exposed Morse taper arbor length behind the chuck body (mm).
        exposed_arbor: f64,
    },
    /// ER collet chuck (ISO 15488 / DIN 6499) with optional turret/toolpost adapter.
    ErColletChuck {
        /// ER collet size.
        collet: ErColletSize,
        /// Nut style (standard, slim, mini).
        #[serde(default)]
        nut: ErNutType,
        /// Cylindrical chuck body diameter behind the clamping nut (mm).
        body_diameter: f64,
        /// Cylindrical chuck body length behind the clamping nut (mm).
        body_length: f64,
        /// Optional station adapter behind the chuck body.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        adapter: Option<AdapterKind>,
    },
    /// Morse taper shank drill seated directly in a taper sleeve/quill (DIN 228-1).
    MorseTaperDirect {
        /// Morse taper size.
        taper: MorseTaper,
        /// Exposed taper length behind the drill flutes (mm).
        exposed_length: f64,
    },
    /// Explicit coaxial segments behind `stickout` (offsets added to `stickout`).
    Custom {
        /// Coaxial segments starting at `z = 0` (shifted to `stickout` when queried).
        segments: Vec<AxialSegment>,
    },
}

/// Complete drill holder, adapter, and station mounting description.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrillHolder {
    /// Holder kind and geometry.
    pub kind: DrillHolderKind,
    /// Exposed drill length from the drill tip to the holder nose (mm); `None` uses `flute_length`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stickout: Option<f64>,
    /// Where on the lathe the holder is mounted.
    #[serde(default)]
    pub mount: StationMountKind,
    /// Source note for dimensions and verification status.
    #[serde(default)]
    pub source: String,
}

impl DrillHolder {
    /// Standard 1–13 mm keyless drill chuck on a DIN 228-1 MT2 (MK2) arbor, suitable for a
    /// tailstock quill or axial mount.
    ///
    /// Taper dimensions (`D = 17.780`, `1:20.020`) follow DIN 228-1; chuck housing sizes
    /// (`Ø24` nose, `Ø42 × 68` mm body, `24` mm exposed arbor) are typical shop figures and
    /// are **unverified** against a manufacturer drawing.
    #[must_use]
    pub fn mk2_chuck_13mm() -> Self {
        Self {
            kind: DrillHolderKind::KeylessChuck {
                capacity_min: 1.0,
                capacity_max: 13.0,
                nose_diameter: 24.0,
                body_diameter: 42.0,
                body_length: 68.0,
                taper: MorseTaper::Mt2,
                exposed_arbor: 24.0,
            },
            stickout: None,
            mount: StationMountKind::TailstockQuill,
            source: "DIN 228-1 MT2 arbor; typical 1–13 mm keyless chuck housing (unverified)"
                .into(),
        }
    }

    /// Axial ER collet holder mounted in a rectangular toolpost block sized for `shank_height`.
    ///
    /// Collet and Form D nut diameters follow ISO 15488:2003 / DIN 6499; nut axial length,
    /// chuck body length, and toolpost block dimensions are typical shop estimates (**unverified**).
    #[must_use]
    pub fn er_collet_toolpost(collet: ErColletSize, shank_height: f64) -> Self {
        let s = collet.spec();
        let nut_od = collet.nut_od(ErNutType::Standard);
        let body_d = (nut_od * 0.85).max(s.collet_diameter + 5.0);
        let body_len = (s.collet_length * 0.7).max(20.0);
        let block_h = shank_height.max(12.0);
        let block_w = nut_od.max(24.0);
        // Offset the block slightly toward +X while keeping the spindle axis inside the block.
        let center_offset_x = (block_w * 0.25).min(block_w * 0.5 - 2.0);
        Self {
            kind: DrillHolderKind::ErColletChuck {
                collet,
                nut: ErNutType::Standard,
                body_diameter: body_d,
                body_length: body_len,
                adapter: Some(AdapterKind::ToolpostBlock {
                    width: block_w,
                    height: block_h,
                    length: 45.0,
                    center_offset_x,
                }),
            },
            stickout: None,
            mount: StationMountKind::Toolpost,
            source: format!(
                "ISO 15488:2003 {collet} nut OD; body and {shank_height:.0} mm toolpost block unverified"
            ),
        }
    }

    /// Axial ER collet holder mounted on an indexing turret station with a flanged turret sleeve.
    ///
    /// Collet and Form D nut diameters follow ISO 15488:2003 / DIN 6499; nut length and
    /// turret sleeve dimensions are typical shop estimates (**unverified**).
    #[must_use]
    pub fn er_collet_turret(collet: ErColletSize) -> Self {
        let s = collet.spec();
        let nut_od = collet.nut_od(ErNutType::Standard);
        let body_d = (nut_od * 0.9).max(s.collet_diameter + 6.0);
        let body_len = (s.collet_length * 0.75).max(22.0);
        let flange_d = (nut_od + 10.0).max(body_d + 8.0);
        Self {
            kind: DrillHolderKind::ErColletChuck {
                collet,
                nut: ErNutType::Standard,
                body_diameter: body_d,
                body_length: body_len,
                adapter: Some(AdapterKind::TurretSleeve {
                    outer_diameter: (body_d * 0.95).max(20.0),
                    length: 36.0,
                    flange_diameter: Some(flange_d),
                    flange_length: 8.0,
                }),
            },
            stickout: None,
            mount: StationMountKind::TurretAxial,
            source: format!("ISO 15488:2003 {collet} nut OD; axial turret sleeve unverified"),
        }
    }

    /// Direct DIN 228-1 Morse taper drill shank without an intermediate chuck.
    #[must_use]
    pub fn morse_taper_direct(
        taper: MorseTaper,
        exposed_length: f64,
        mount: StationMountKind,
    ) -> Self {
        Self {
            kind: DrillHolderKind::MorseTaperDirect {
                taper,
                exposed_length: exposed_length.max(5.0),
            },
            stickout: None,
            mount,
            source: format!("DIN 228-1 / ISO 296 {taper}"),
        }
    }

    /// Effective drill stickout (mm) ahead of the holder nose.
    #[must_use]
    pub fn effective_stickout(&self, flute_length: f64) -> f64 {
        self.stickout.unwrap_or(flute_length).max(1.0)
    }

    /// Valid shank/drill diameter range `[min, max]` (mm) when constrained by the holder.
    #[must_use]
    pub const fn clamping_range(&self) -> Option<(f64, f64)> {
        match &self.kind {
            DrillHolderKind::KeylessChuck {
                capacity_min,
                capacity_max,
                ..
            } => Some((*capacity_min, *capacity_max)),
            DrillHolderKind::ErColletChuck { collet, .. } => {
                let s = collet.spec();
                Some((s.min_shank, s.max_shank))
            }
            DrillHolderKind::MorseTaperDirect { .. } | DrillHolderKind::Custom { .. } => None,
        }
    }

    /// `true` when this holder can clamp a drill of `drill_diameter` (mm).
    #[must_use]
    pub fn can_clamp(&self, drill_diameter: f64) -> bool {
        match &self.kind {
            DrillHolderKind::KeylessChuck {
                capacity_min,
                capacity_max,
                ..
            } => drill_diameter >= *capacity_min - 1e-9 && drill_diameter <= *capacity_max + 1e-9,
            DrillHolderKind::ErColletChuck { collet, .. } => collet.clamps(drill_diameter),
            DrillHolderKind::MorseTaperDirect { .. } | DrillHolderKind::Custom { .. } => true,
        }
    }

    /// Coaxial frustum/cylinder segments of the holder in `(z, r)` relative to the drill tip.
    #[must_use]
    pub fn axial_segments(&self, stickout: f64) -> Vec<AxialSegment> {
        let z_base = stickout.max(1.0);
        let mut segs = Vec::new();
        match &self.kind {
            DrillHolderKind::KeylessChuck {
                nose_diameter,
                body_diameter,
                body_length,
                taper,
                exposed_arbor,
                ..
            } => {
                let r_nose = (nose_diameter * 0.5).max(0.5);
                let r_body = (body_diameter * 0.5).max(r_nose);
                let len = body_length.max(10.0);
                let taper_len = (len * 0.2).clamp(6.0, 14.0);
                segs.push(AxialSegment {
                    z0: z_base,
                    z1: z_base + taper_len,
                    r0: r_nose,
                    r1: r_body,
                });
                let z_body_end = z_base + len;
                segs.push(AxialSegment {
                    z0: z_base + taper_len,
                    z1: z_body_end,
                    r0: r_body,
                    r1: r_body,
                });
                let arbor_len = exposed_arbor.max(0.0);
                if arbor_len > 1e-6 {
                    let r_big = taper.spec().large_diameter * 0.5;
                    let r_small = taper.small_diameter_at(arbor_len) * 0.5;
                    segs.push(AxialSegment {
                        z0: z_body_end,
                        z1: z_body_end + arbor_len,
                        r0: r_big,
                        r1: r_small,
                    });
                }
            }
            DrillHolderKind::ErColletChuck {
                collet,
                nut,
                body_diameter,
                body_length,
                adapter,
            } => {
                let spec = collet.spec();
                let r_nut = collet.nut_od(*nut) * 0.5;
                let nut_len = spec.typical_nut_length.max(8.0);
                let z_nut_end = z_base + nut_len;
                segs.push(AxialSegment {
                    z0: z_base,
                    z1: z_nut_end,
                    r0: r_nut,
                    r1: r_nut,
                });
                let r_body = (body_diameter * 0.5).max(0.5);
                let z_body_end = z_nut_end + body_length.max(5.0);
                segs.push(AxialSegment {
                    z0: z_nut_end,
                    z1: z_body_end,
                    r0: r_body,
                    r1: r_body,
                });
                match adapter {
                    Some(AdapterKind::MorseTaperArbor {
                        taper,
                        exposed_length,
                    }) if *exposed_length > 1e-6 => {
                        let r_big = taper.spec().large_diameter * 0.5;
                        let r_small = taper.small_diameter_at(*exposed_length) * 0.5;
                        segs.push(AxialSegment {
                            z0: z_body_end,
                            z1: z_body_end + *exposed_length,
                            r0: r_big,
                            r1: r_small,
                        });
                    }
                    Some(AdapterKind::TurretSleeve {
                        outer_diameter,
                        length,
                        flange_diameter,
                        flange_length,
                    }) => {
                        let mut z_cur = z_body_end;
                        if let Some(fd) = flange_diameter {
                            if *flange_length > 1e-6 && *fd > 0.0 {
                                let rf = fd * 0.5;
                                segs.push(AxialSegment {
                                    z0: z_cur,
                                    z1: z_cur + *flange_length,
                                    r0: rf,
                                    r1: rf,
                                });
                                z_cur += *flange_length;
                            }
                        }
                        if *length > 1e-6 && *outer_diameter > 0.0 {
                            let rs = outer_diameter * 0.5;
                            segs.push(AxialSegment {
                                z0: z_cur,
                                z1: z_cur + *length,
                                r0: rs,
                                r1: rs,
                            });
                        }
                    }
                    Some(
                        AdapterKind::ToolpostBlock { .. } | AdapterKind::MorseTaperArbor { .. },
                    )
                    | None => {}
                }
            }
            DrillHolderKind::MorseTaperDirect {
                taper,
                exposed_length,
            } => {
                let len = exposed_length.max(1.0);
                let r_small = taper.small_diameter_at(len) * 0.5;
                let r_big = taper.spec().large_diameter * 0.5;
                segs.push(AxialSegment {
                    z0: z_base,
                    z1: z_base + len,
                    r0: r_small,
                    r1: r_big,
                });
            }
            DrillHolderKind::Custom { segments } => {
                for seg in segments {
                    if seg.z1 > seg.z0 && seg.r0 >= 0.0 && seg.r1 >= 0.0 {
                        segs.push(AxialSegment {
                            z0: z_base + seg.z0,
                            z1: z_base + seg.z1,
                            r0: seg.r0,
                            r1: seg.r1,
                        });
                    }
                }
            }
        }
        segs
    }

    /// Exact radial projection of an attached [`AdapterKind::ToolpostBlock`] `(z0, z1, r_min, r_max)`,
    /// if present.
    fn toolpost_block_band(&self, stickout: f64) -> Option<(f64, f64, f64, f64, [f64; 4])> {
        let DrillHolderKind::ErColletChuck {
            collet,
            body_length,
            adapter:
                Some(AdapterKind::ToolpostBlock {
                    width,
                    height,
                    length,
                    center_offset_x,
                }),
            ..
        } = &self.kind
        else {
            return None;
        };
        if *width <= 1e-6 || *height <= 1e-6 || *length <= 1e-6 {
            return None;
        }
        let z_block0 =
            stickout.max(1.0) + collet.spec().typical_nut_length.max(8.0) + body_length.max(5.0);
        let z_block1 = z_block0 + *length;
        let x0 = center_offset_x - width * 0.5;
        let x1 = center_offset_x + width * 0.5;
        let r_min = if x0 <= 0.0 && x1 >= 0.0 {
            0.0
        } else {
            x0.abs().min(x1.abs())
        };
        let r_max = x0.abs().max(x1.abs()).hypot(height * 0.5);
        Some((
            z_block0,
            z_block1,
            r_min,
            r_max,
            [x0, x1, -height * 0.5, height * 0.5],
        ))
    }

    /// Radial projection decomposed into convex counter-clockwise polygons in `(z, r)`
    /// (`r >= 0`), for exact sweep simulation and `ConfigSpace` inflation.
    #[must_use]
    pub fn parts(&self, stickout: f64) -> Vec<Vec<Zr>> {
        let mut out: Vec<Vec<Zr>> = self
            .axial_segments(stickout)
            .into_iter()
            .filter(|s| s.z1 > s.z0 + 1e-9 && (s.r0 > 1e-9 || s.r1 > 1e-9))
            .map(AxialSegment::to_polygon)
            .collect();
        if let Some((z0, z1, r_min, r_max, _)) = self.toolpost_block_band(stickout) {
            out.push(vec![
                Zr::new(z0, r_min),
                Zr::new(z1, r_min),
                Zr::new(z1, r_max),
                Zr::new(z0, r_max),
            ]);
        }
        out
    }

    /// Closed counter-clockwise radial-projection outline of the drill holder in `(z, r)`
    /// (`r >= 0`), relative to the drill tip at `(0, 0)`.
    #[must_use]
    pub fn outline(&self, stickout: f64) -> Vec<Zr> {
        let mut bands: Vec<(f64, f64, f64, f64, f64)> = self
            .axial_segments(stickout)
            .into_iter()
            .filter(|s| s.z1 > s.z0 + 1e-9 && (s.r0 > 1e-9 || s.r1 > 1e-9))
            .map(|s| (s.z0, s.z1, 0.0, s.r0, s.r1))
            .collect();
        if let Some((z0, z1, r_min, r_max, _)) = self.toolpost_block_band(stickout) {
            bands.push((z0, z1, r_min, r_max, r_max));
        }
        if bands.is_empty() {
            return Vec::new();
        }
        let mut pts = Vec::with_capacity(bands.len() * 4);
        for &(z0, z1, r_lo, _, _) in &bands {
            pts.push(Zr::new(z0, r_lo));
            pts.push(Zr::new(z1, r_lo));
        }
        for &(z0, z1, _, r0, r1) in bands.iter().rev() {
            pts.push(Zr::new(z1, r1));
            pts.push(Zr::new(z0, r0));
        }
        pts.dedup_by(|a, b| (a.z - b.z).abs() < 1e-9 && (a.r - b.r).abs() < 1e-9);
        while pts.len() > 1 {
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            if (a.z - b.z).abs() < 1e-9 && (a.r - b.r).abs() < 1e-9 {
                pts.pop();
            } else {
                break;
            }
        }
        pts
    }

    /// Closed, outward-oriented 3D mesh of the holder (excluding the drill flutes) relative
    /// to the drill tip at `(0, 0, 0)`, with the holder along `+Z`.
    #[must_use]
    pub fn mesh_3d(&self, stickout: f64, segments: usize) -> TriMesh {
        let segs = segments.max(12);
        let axial = self.axial_segments(stickout);
        let mut out = TriMesh::new();
        if !axial.is_empty() {
            let mut poly = Vec::with_capacity(axial.len() * 2 + 2);
            poly.push(Zr::new(axial[0].z0, 0.0));
            poly.push(Zr::new(axial.last().expect("non-empty").z1, 0.0));
            for s in axial.iter().rev() {
                poly.push(Zr::new(s.z1, s.r1));
                poly.push(Zr::new(s.z0, s.r0));
            }
            poly.dedup_by(|a, b| (a.z - b.z).abs() < 1e-9 && (a.r - b.r).abs() < 1e-9);
            let mut m = revolve(&poly, segs, &Frame::WORLD).welded(1e-9);
            if m.volume() < 0.0 {
                m.flip();
            }
            out.append(&m);
        }
        if let Some((z0, z1, _, _, [x0, x1, y0, y1])) = self.toolpost_block_band(stickout) {
            out.append(&box_mesh(DVec3::new(x0, y0, z0), DVec3::new(x1, y1, z1)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::lathe::polygon_area;

    fn slice(p: &[Zr], z: f64) -> Option<(f64, f64)> {
        let mut rs = Vec::new();
        for (i, a) in p.iter().enumerate() {
            let b = p[(i + 1) % p.len()];
            if (a.z - z) * (b.z - z) <= 0.0 && (a.z - b.z).abs() > 1e-12 {
                rs.push(a.r + (z - a.z) / (b.z - a.z) * (b.r - a.r));
            }
        }
        let lo = rs.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = rs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (lo <= hi).then_some((lo, hi))
    }

    // Reference: DIN 228-1 / ISO 296 — MT2 large diameter D = 17.780 mm, taper 1:20.020
    // (gauge length 64 mm -> d = 14.583 mm; tang length 75 mm -> d = 14.034 mm), MT5
    // D = 44.399 mm (matches ModuLathe v2 MT5 spindle bore).
    #[test]
    fn morse_taper_table_matches_din_228() {
        let mt2 = MorseTaper::Mt2;
        assert!((mt2.spec().large_diameter - 17.780).abs() < 1e-9);
        assert!((mt2.small_diameter_at(64.0) - 14.583).abs() < 1e-3);
        assert!((mt2.small_diameter_at(75.0) - 14.034).abs() < 1e-3);
        assert!((MorseTaper::Mt5.spec().large_diameter - 44.399).abs() < 1e-9);
        assert_eq!(MorseTaper::parse("MK2"), Some(MorseTaper::Mt2));
        assert_eq!(MorseTaper::parse("mt5"), Some(MorseTaper::Mt5));
    }

    // Reference: ISO 15488:2003 / DIN 6499 — clamping ranges (ER16 0.5–10 mm, ER20 1–13 mm,
    // ER25 1–16 mm, ER32 2–20 mm, ER40 3–26 mm) and Form D nut outer diameters (32, 35, 42,
    // 50, 63 mm).
    #[test]
    fn er_collets_follow_iso_15488() {
        assert_eq!(ErColletSize::Er16.nut_od(ErNutType::Standard), 32.0);
        assert_eq!(ErColletSize::Er16.nut_od(ErNutType::SlimA), 28.0);
        assert_eq!(ErColletSize::Er20.nut_od(ErNutType::Standard), 35.0);
        assert_eq!(ErColletSize::Er25.nut_od(ErNutType::Standard), 42.0);
        assert_eq!(ErColletSize::Er32.nut_od(ErNutType::Standard), 50.0);
        assert_eq!(ErColletSize::Er40.nut_od(ErNutType::Standard), 63.0);

        assert!(ErColletSize::Er16.clamps(10.0));
        assert!(!ErColletSize::Er16.clamps(10.5));
        assert!(ErColletSize::Er25.clamps(14.0));
        assert!(ErColletSize::Er32.clamps(20.0));
        assert!(!ErColletSize::Er32.clamps(21.0));
    }

    // Reference: radial projection of a 3D solid around the spindle axis maps every surface
    // point (x, y, z) to (z, sqrt(x² + y²)). Dense barycentric samples of `mesh_3d` must lie
    // within the 2D `outline` and reach its outer boundary (both for the axisymmetric MK2
    // chuck and for the non-axisymmetric ToolpostBlock ER collet holder).
    #[test]
    fn radial_projection_matches_dense_3d_surface_oracle() {
        for holder in [
            DrillHolder::mk2_chuck_13mm(),
            DrillHolder::er_collet_turret(ErColletSize::Er25),
            DrillHolder::er_collet_toolpost(ErColletSize::Er20, 16.0),
        ] {
            let stickout = 40.0;
            let outline = holder.outline(stickout);
            let parts = holder.parts(stickout);
            let whole_area = polygon_area(&outline);
            let parts_area: f64 = parts.iter().map(|p| polygon_area(p)).sum();
            assert!(whole_area > 0.0, "{holder:?} must be CCW");
            assert!(
                (whole_area - parts_area).abs() < 1e-6 * whole_area,
                "parts area {parts_area} != outline {whole_area}"
            );
            for part in &parts {
                for i in 0..part.len() {
                    let (a, b, c) = (
                        part[i],
                        part[(i + 1) % part.len()],
                        part[(i + 2) % part.len()],
                    );
                    let cross = (b.z - a.z) * (c.r - b.r) - (b.r - a.r) * (c.z - b.z);
                    assert!(cross > -1e-9, "part not convex at {b:?}");
                }
            }

            let mesh = holder.mesh_3d(stickout, 72);
            assert!(mesh.volume() > 0.0);

            // Every sampled 3D surface point projects inside the 2D radial outline.
            let mut max_r_by_z: Vec<(f64, f64)> = Vec::new();
            for [a, b, c] in mesh.triangle_points() {
                for i in 0..=4 {
                    for j in 0..=(4 - i) {
                        let k = 4 - i - j;
                        let p = a * (f64::from(i) * 0.25)
                            + b * (f64::from(j) * 0.25)
                            + c * (f64::from(k) * 0.25);
                        let r = p.x.hypot(p.y);
                        if let Some((lo, hi)) = slice(&outline, p.z) {
                            assert!(
                                r >= lo - 1e-6 && r <= hi + 1e-6,
                                "3D sample z={:.3} r={:.3} outside [{lo:.3}, {hi:.3}]",
                                p.z,
                                r
                            );
                        }
                        max_r_by_z.push((p.z, r));
                    }
                }
            }

            // On the toolpost block, the corners at (±width/2 + offset, ±height/2) must
            // reach the analytical r_max = max(|x0|, |x1|).hypot(height/2).
            if let Some((zb0, zb1, _, r_max, _)) = holder.toolpost_block_band(stickout) {
                let z_mid = 0.5 * (zb0 + zb1);
                let sampled_max = max_r_by_z
                    .iter()
                    .filter(|(z, _)| *z >= zb0 - 1e-4 && *z <= zb1 + 1e-4)
                    .map(|(_, r)| *r)
                    .fold(0.0_f64, f64::max);
                assert!(
                    (sampled_max - r_max).abs() < 1e-4,
                    "toolpost block corner max r {sampled_max:.4} vs closed form {r_max:.4}"
                );
                let (_, hi) = slice(&outline, z_mid).unwrap();
                assert!((hi - r_max).abs() < 1e-6);
            }
        }
    }
}
