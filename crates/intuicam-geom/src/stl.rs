//! STL import and export (binary and ASCII).

use crate::TriMesh;
use glam::DVec3;

/// Errors of STL parsing.
#[derive(Debug, thiserror::Error)]
pub enum StlError {
    /// The data is neither valid binary nor ASCII STL.
    #[error("not a valid STL file: {0}")]
    Invalid(String),
}

/// Parses binary or ASCII STL data into a welded mesh.
///
/// # Errors
///
/// [`StlError::Invalid`] when the data cannot be read as STL.
pub fn read(data: &[u8]) -> Result<TriMesh, StlError> {
    let mesh = if is_binary(data) {
        read_binary(data)?
    } else {
        read_ascii(data)?
    };
    if mesh.is_empty() {
        return Err(StlError::Invalid("no triangles".into()));
    }
    let tol = (mesh.bounds().diagonal() * 1e-9).max(1e-9);
    Ok(mesh.welded(tol))
}

fn is_binary(data: &[u8]) -> bool {
    if data.len() < 84 {
        return false;
    }
    let n = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as usize;
    // An exact size match is decisive; ASCII files may also start with "solid".
    data.len() == 84 + n * 50 || !data.starts_with(b"solid")
}

fn read_binary(data: &[u8]) -> Result<TriMesh, StlError> {
    let n = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as usize;
    if data.len() < 84 + n * 50 {
        return Err(StlError::Invalid("truncated binary STL".into()));
    }
    let mut mesh = TriMesh::new();
    let f = |o: usize| {
        f64::from(f32::from_le_bytes([
            data[o],
            data[o + 1],
            data[o + 2],
            data[o + 3],
        ]))
    };
    for t in 0..n {
        let base = 84 + t * 50 + 12; // skip the facet normal
        let mut idx = [0u32; 3];
        for (v, slot) in idx.iter_mut().enumerate() {
            let o = base + v * 12;
            *slot = mesh.push_vertex(DVec3::new(f(o), f(o + 4), f(o + 8)));
        }
        mesh.push_triangle(idx[0], idx[1], idx[2]);
    }
    Ok(mesh)
}

fn read_ascii(data: &[u8]) -> Result<TriMesh, StlError> {
    let text = std::str::from_utf8(data).map_err(|_| StlError::Invalid("not UTF-8".into()))?;
    let mut mesh = TriMesh::new();
    let mut pending = Vec::with_capacity(3);
    for line in text.lines() {
        let mut it = line.split_whitespace();
        if it.next() != Some("vertex") {
            continue;
        }
        let mut c = [0.0; 3];
        for v in &mut c {
            *v = it
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| StlError::Invalid(format!("bad vertex line: {line}")))?;
        }
        pending.push(mesh.push_vertex(DVec3::from_array(c)));
        if pending.len() == 3 {
            mesh.push_triangle(pending[0], pending[1], pending[2]);
            pending.clear();
        }
    }
    Ok(mesh)
}

/// Writes a mesh as binary STL.
#[must_use]
pub fn write_binary(mesh: &TriMesh, header: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + mesh.triangles.len() * 50);
    let mut h = [0u8; 80];
    for (d, s) in h.iter_mut().zip(header.bytes()) {
        *d = s;
    }
    out.extend_from_slice(&h);
    out.extend_from_slice(
        &u32::try_from(mesh.triangles.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    #[allow(clippy::cast_possible_truncation)]
    let put = |out: &mut Vec<u8>, v: DVec3| {
        for c in v.to_array() {
            out.extend_from_slice(&(c as f32).to_le_bytes());
        }
    };
    for [a, b, c] in mesh.triangle_points() {
        put(&mut out, (b - a).cross(c - a).normalize_or_zero());
        put(&mut out, a);
        put(&mut out, b);
        put(&mut out, c);
        out.extend_from_slice(&[0, 0]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mesh::revolve, Frame, Zr};

    #[test]
    fn binary_round_trip() {
        let p = [
            Zr::new(0.0, 0.0),
            Zr::new(10.0, 0.0),
            Zr::new(10.0, 5.0),
            Zr::new(0.0, 5.0),
        ];
        let m = revolve(&p, 32, &Frame::WORLD);
        let bytes = write_binary(&m, "test");
        let back = read(&bytes).unwrap();
        assert_eq!(back.triangles.len(), m.triangles.len());
        assert!((back.volume() - m.volume()).abs() / m.volume() < 1e-5);
    }

    #[test]
    fn ascii() {
        let s = "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid t\n";
        let m = read(s.as_bytes()).unwrap();
        assert_eq!(m.triangles.len(), 1);
    }
}
