//! STL, the stereolithography format (3D Systems, *StereoLithography Interface
//! Specification*, 1989): ASCII (`solid … facet normal … outer loop vertex …`) and
//! binary (80-byte header, `u32` triangle count, 50 bytes per triangle: normal, three
//! vertices as little-endian `f32`, 2-byte attribute).
//!
//! STL has no units; millimetres are assumed. Vertices that are bit-for-bit equal are
//! joined so that the mesh is indexed.

use std::collections::HashMap;

use intuicam_geom::mesh::TriMesh;
use intuicam_geom::DVec3;

use crate::ImportError;

/// Reads an ASCII or binary STL.
///
/// # Errors
///
/// [`ImportError::Parse`] for malformed data.
pub fn read_stl(bytes: &[u8]) -> Result<TriMesh, ImportError> {
    // A binary file's size is fixed by its count; ASCII files start with "solid" but
    // some binary exporters write "solid" into the header too, so check the size first.
    if bytes.len() >= 84 {
        let n = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        if bytes.len() == 84 + 50 * n {
            return Ok(binary(bytes, n));
        }
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ImportError::Parse("STL: neither binary nor ASCII".into()))?;
    ascii(text)
}

/// Binary STL of `mesh` (80-byte header carrying `name`, `u32` count, 50 bytes per
/// triangle: unit normal, three vertices as little-endian `f32`, zero attribute), in
/// millimetres, triangles counter-clockwise seen from outside as the mesh holds them.
#[must_use]
pub fn write_stl(name: &str, mesh: &TriMesh) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + 50 * mesh.triangles.len());
    let mut head = [0u8; 80];
    let label = format!("IntuiCAM {name}");
    let n = label.len().min(80);
    head[..n].copy_from_slice(&label.as_bytes()[..n]);
    out.extend_from_slice(&head);
    #[allow(clippy::cast_possible_truncation)]
    out.extend_from_slice(&(mesh.triangles.len() as u32).to_le_bytes());
    for [a, b, c] in mesh.triangle_points() {
        let normal = (b - a).cross(c - a).normalize_or_zero();
        #[allow(clippy::cast_possible_truncation)]
        for v in [normal, a, b, c] {
            for x in [v.x, v.y, v.z] {
                out.extend_from_slice(&(x as f32).to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

struct Builder {
    mesh: TriMesh,
    index: HashMap<[u64; 3], u32>,
}

impl Builder {
    fn new() -> Self {
        Self {
            mesh: TriMesh::new(),
            index: HashMap::new(),
        }
    }

    fn vertex(&mut self, p: [f64; 3]) -> u32 {
        let key = p.map(f64::to_bits);
        if let Some(&i) = self.index.get(&key) {
            return i;
        }
        let i = self.mesh.push_vertex(DVec3::from_array(p));
        self.index.insert(key, i);
        i
    }

    fn triangle(&mut self, v: [[f64; 3]; 3]) {
        let [a, b, c] = v.map(|p| self.vertex(p));
        if a != b && b != c && a != c {
            self.mesh.push_triangle(a, b, c);
        }
    }
}

fn binary(bytes: &[u8], n: usize) -> TriMesh {
    let mut b = Builder::new();
    let f = |o: usize| {
        f64::from(f32::from_le_bytes([
            bytes[o],
            bytes[o + 1],
            bytes[o + 2],
            bytes[o + 3],
        ]))
    };
    for t in 0..n {
        let o = 84 + 50 * t + 12; // skip the normal
        let v = [0, 1, 2].map(|k| {
            let p = o + 12 * k;
            [f(p), f(p + 4), f(p + 8)]
        });
        b.triangle(v);
    }
    b.mesh
}

fn ascii(text: &str) -> Result<TriMesh, ImportError> {
    let mut b = Builder::new();
    let mut corners: Vec<[f64; 3]> = Vec::with_capacity(3);
    let mut seen_solid = false;
    for (no, line) in text.lines().enumerate() {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("solid") => seen_solid = true,
            Some("vertex") => {
                let mut p = [0.0; 3];
                for c in &mut p {
                    *c = words.next().and_then(|w| w.parse().ok()).ok_or_else(|| {
                        ImportError::Parse(format!("STL line {}: bad vertex", no + 1))
                    })?;
                }
                corners.push(p);
            }
            Some("endloop") => {
                if corners.len() != 3 {
                    return Err(ImportError::Parse(format!(
                        "STL line {}: a facet with {} vertices",
                        no + 1,
                        corners.len()
                    )));
                }
                b.triangle([corners[0], corners[1], corners[2]]);
                corners.clear();
            }
            _ => {}
        }
    }
    if !seen_solid {
        return Err(ImportError::Parse("STL: no 'solid' keyword".into()));
    }
    Ok(b.mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tetra_ascii() -> String {
        // the unit right tetrahedron, outward facets
        let f = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
            format!(
                "facet normal 0 0 0\n outer loop\n  vertex {} {} {}\n  vertex {} {} {}\n  vertex {} {} {}\n endloop\nendfacet\n",
                a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]
            )
        };
        let (o, x, y, z) = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        format!(
            "solid t\n{}{}{}{}endsolid t\n",
            f(o, y, x),
            f(o, x, z),
            f(o, z, y),
            f(x, y, z)
        )
    }

    fn to_binary(m: &TriMesh) -> Vec<u8> {
        let mut out = vec![0u8; 80];
        out.extend_from_slice(&(m.triangles.len() as u32).to_le_bytes());
        for t in &m.triangles {
            out.extend_from_slice(&[0u8; 12]);
            for &i in t {
                for c in m.positions[i as usize].to_array() {
                    out.extend_from_slice(&(c as f32).to_le_bytes());
                }
            }
            out.extend_from_slice(&[0u8; 2]);
        }
        out
    }

    // Reference: the right tetrahedron with unit legs has volume 1/6 (closed form), and
    // a closed indexed mesh of it has 4 vertices (Euler: V − E + F = 4 − 6 + 4 = 2).
    #[test]
    fn ascii_and_binary_tetrahedron() {
        let m = read_stl(tetra_ascii().as_bytes()).unwrap();
        assert_eq!(m.positions.len(), 4);
        assert_eq!(m.triangles.len(), 4);
        assert!((m.volume() - 1.0 / 6.0).abs() < 1e-12);
        let b = read_stl(&to_binary(&m)).unwrap();
        assert_eq!(b.positions.len(), 4);
        assert!((b.volume() - 1.0 / 6.0).abs() < 1e-7);
    }
}
