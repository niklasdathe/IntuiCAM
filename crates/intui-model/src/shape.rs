//! What a surface looks like, in the frame of the part: ISO 841, mm, z = 0 at the finished
//! front face, positive away from the chuck of the first clamping.

use crate::words::words;
use crate::{Extensions, Unknown};

words! {
    /// Seen from the material.
    Side {
        /// Turned from outside.
        Outer = "outer",
        /// A bore.
        Inner = "inner",
    }
}

words! {
    /// Where the free side of a face looks.
    Towards { Front = "front", Back = "back", }
}

words! {
    /// Which way an arc of the outline bulges.
    Bulge {
        /// The material is inside the arc: a rounded edge.
        Out = "out",
        /// A fillet.
        In = "in",
    }
}

/// A place on the turned outline.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Point {
    pub z_mm: f64,
    pub diameter_mm: f64,
    pub extensions: Extensions,
}

impl Point {
    #[must_use]
    pub fn new(z_mm: f64, diameter_mm: f64) -> Self {
        Self {
            z_mm,
            diameter_mm,
            extensions: Extensions::new(),
        }
    }
}

/// Where the part's frame lies, in the coordinates of a drawing, a scan or a program. A point
/// `(x, y, z)` of the part is `origin + x·x_axis + y·(z_axis × x_axis) + z·z_axis` there.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub origin_mm: [f64; 3],
    pub z_axis: [f64; 3],
    pub x_axis: [f64; 3],
    pub extensions: Extensions,
}

impl Default for Frame {
    /// Both frames are the same.
    fn default() -> Self {
        Self {
            origin_mm: [0.0; 3],
            z_axis: [0.0, 0.0, 1.0],
            x_axis: [1.0, 0.0, 0.0],
            extensions: Extensions::new(),
        }
    }
}

impl Frame {
    /// Whether the axes are unit vectors square to each other.
    #[must_use]
    pub fn is_square(&self) -> bool {
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let (z, x) = (self.z_axis, self.x_axis);
        [dot(z, z) - 1.0, dot(x, x) - 1.0, dot(z, x)]
            .iter()
            .all(|e| e.abs() <= 2e-9)
    }

    /// A point of the part in the coordinates of whatever carries this frame.
    #[must_use]
    pub fn place(&self, point_mm: [f64; 3]) -> [f64; 3] {
        let (z, x) = (self.z_axis, self.x_axis);
        let y = [
            z[1] * x[2] - z[2] * x[1],
            z[2] * x[0] - z[0] * x[2],
            z[0] * x[1] - z[1] * x[0],
        ];
        std::array::from_fn(|i| {
            self.origin_mm[i] + point_mm[0] * x[i] + point_mm[1] * y[i] + point_mm[2] * z[i]
        })
    }
}

/// The shape of a surface where it was seen.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// Plane square to the axis.
    Face {
        z_mm: f64,
        towards: Towards,
        inner_diameter_mm: Option<f64>,
        outer_diameter_mm: Option<f64>,
        extensions: Extensions,
    },
    /// Cylinder about the axis.
    Cylinder {
        side: Side,
        diameter_mm: f64,
        z_front_mm: f64,
        z_back_mm: f64,
        extensions: Extensions,
    },
    /// Cone about the axis, chamfers included.
    Cone {
        side: Side,
        front: Point,
        back: Point,
        extensions: Extensions,
    },
    /// Torus with a circular arc as outline.
    Round {
        side: Side,
        radius_mm: f64,
        bulge: Bulge,
        front: Point,
        back: Point,
        extensions: Extensions,
    },
    /// Any other surface of revolution; its exact shape is in the drawing.
    Contour {
        side: Side,
        front: Point,
        back: Point,
        extensions: Extensions,
    },
    /// Of an extension (`milling:flat`).
    Other(Unknown),
}
