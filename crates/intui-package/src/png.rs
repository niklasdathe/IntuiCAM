//! A PNG picture (ISO/IEC 15948) for [`PREVIEW`](crate::PREVIEW).

use miniz_oxide::deflate::compress_to_vec_zlib;

/// `rgba` as a PNG, row by row from the top, four bytes a pixel. The same picture gives the
/// same bytes. `None` if the sizes do not fit each other.
#[must_use]
pub fn png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let row = usize::try_from(width).ok()?.checked_mul(4)?;
    if row == 0 || height == 0 || rgba.len() != row.checked_mul(usize::try_from(height).ok()?)? {
        return None;
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        let length = u32::try_from(data.len()).ok()?;
        out.extend(length.to_be_bytes());
        let from = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = crc32fast::hash(&out[from..]);
        out.extend(crc.to_be_bytes());
        Some(())
    };
    let mut head = Vec::from(width.to_be_bytes());
    head.extend(height.to_be_bytes());
    head.extend([8, 6, 0, 0, 0]); // 8 bits, RGBA, no interlace
    chunk(b"IHDR", &head)?;
    let rows: Vec<u8> = rgba
        .chunks(row)
        .flat_map(|r| std::iter::once(0).chain(r.iter().copied())) // no filter
        .collect();
    chunk(b"IDAT", &compress_to_vec_zlib(&rows, 6))?;
    chunk(b"IEND", &[])?;
    Some(out)
}
