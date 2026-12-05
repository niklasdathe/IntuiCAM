//! Rigid placements.

use glam::{DMat3, DMat4, DVec3};
use serde::{Deserialize, Serialize};

/// A right-handed orthonormal frame: an origin and three unit axes.
///
/// For a lathe setup the frame's `z` axis is the spindle axis and its origin is the
/// work zero (usually the finished front face of the part).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    /// Origin in world coordinates.
    pub origin: DVec3,
    /// Unit X axis.
    pub x: DVec3,
    /// Unit Y axis.
    pub y: DVec3,
    /// Unit Z axis.
    pub z: DVec3,
}

impl Default for Frame {
    fn default() -> Self {
        Self::WORLD
    }
}

impl Frame {
    /// The world frame.
    pub const WORLD: Self = Self {
        origin: DVec3::ZERO,
        x: DVec3::X,
        y: DVec3::Y,
        z: DVec3::Z,
    };

    /// Frame at `origin` whose Z axis is `z_dir`; X is chosen perpendicular to it,
    /// preferring `x_hint` when that is not parallel to `z_dir`.
    #[must_use]
    pub fn from_z(origin: DVec3, z_dir: DVec3, x_hint: DVec3) -> Self {
        let z = z_dir.normalize_or(DVec3::Z);
        let mut x = x_hint - z * x_hint.dot(z);
        if x.length_squared() < 1e-12 {
            x = z.any_orthonormal_vector();
        }
        let x = x.normalize();
        let y = z.cross(x);
        Self { origin, x, y, z }
    }

    /// Maps a point given in this frame to world coordinates.
    #[must_use]
    pub fn to_world(&self, p: DVec3) -> DVec3 {
        self.origin + self.x * p.x + self.y * p.y + self.z * p.z
    }

    /// Maps a world point into this frame.
    #[must_use]
    pub fn to_local(&self, p: DVec3) -> DVec3 {
        let d = p - self.origin;
        DVec3::new(d.dot(self.x), d.dot(self.y), d.dot(self.z))
    }

    /// Maps a world direction into this frame.
    #[must_use]
    pub fn dir_to_local(&self, v: DVec3) -> DVec3 {
        DVec3::new(v.dot(self.x), v.dot(self.y), v.dot(self.z))
    }

    /// The 4x4 matrix taking local coordinates to world coordinates.
    #[must_use]
    pub fn local_to_world(&self) -> DMat4 {
        DMat4::from_cols(
            self.x.extend(0.0),
            self.y.extend(0.0),
            self.z.extend(0.0),
            self.origin.extend(1.0),
        )
    }

    /// The 4x4 matrix taking world coordinates to local coordinates.
    #[must_use]
    pub fn world_to_local(&self) -> DMat4 {
        let r = DMat3::from_cols(self.x, self.y, self.z).transpose();
        let t = -(r * self.origin);
        DMat4::from_cols(
            r.x_axis.extend(0.0),
            r.y_axis.extend(0.0),
            r.z_axis.extend(0.0),
            t.extend(1.0),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let f = Frame::from_z(
            DVec3::new(1.0, 2.0, 3.0),
            DVec3::new(1.0, 1.0, 0.0),
            DVec3::Z,
        );
        let p = DVec3::new(0.3, -4.0, 7.5);
        let back = f.to_local(f.to_world(p));
        assert!((back - p).length() < 1e-12);
        let m = f.world_to_local() * f.local_to_world();
        assert!(m.abs_diff_eq(DMat4::IDENTITY, 1e-12));
    }
}
