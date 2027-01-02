//! ZIP files within ISO/IEC 21320-1:2015: entries stored or deflated, not encrypted, in one
//! volume. Record names and numbers follow PKWARE's APPNOTE.TXT 6.3.10, which that standard
//! refers to. ZIP64 is refused: nothing this large is taken anyway.

use std::collections::BTreeMap;

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::decompress_to_vec_with_limit;

use crate::Limits;

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
const LOCAL_LEN: usize = 30;
const CENTRAL_LEN: usize = 46;
const END_LEN: usize = 22;
/// 1 January 1980, the first day a ZIP can name.
const DATE: u16 = 0x0021;
/// Made by UNIX, version 2.0: what deflate needs.
const MADE_BY: u16 = (3 << 8) | 20;
const NEEDS: u16 = 20;
const FILE_MODE: u32 = 0o100_644 << 16;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn usize_at(b: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32_at(b, at)?).ok()
}

/// What the directory at the end says of an entry.
struct Listed {
    name: String,
    method: u16,
    crc: u32,
    packed: usize,
    bytes: usize,
    at: usize,
}

const CUT: &str = "the file is damaged or was cut off";

/// Every entry by its name. `name_ok` is asked before anything of an entry is unpacked.
///
/// # Errors
/// The first thing that is wrong, naming the entry.
pub fn read(
    file: &[u8],
    limits: Limits,
    name_ok: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let list = directory(file, &name_ok)?;
    let mut total = 0_usize;
    for e in &list {
        if e.bytes > limits.entry {
            return Err(format!(
                "{}: too large ({} bytes, at most {} are read)",
                e.name, e.bytes, limits.entry
            ));
        }
        total = total.saturating_add(e.bytes);
    }
    if total > limits.total {
        return Err(format!(
            "too large: {total} bytes unpacked, at most {} are read",
            limits.total
        ));
    }
    // in the order they lie in: none may reach into the next, or a few bytes unpack to a lot
    let mut order: Vec<&Listed> = list.iter().collect();
    order.sort_by_key(|e| e.at);
    let mut free = 0;
    let mut out = BTreeMap::new();
    for e in order {
        let damaged = || format!("{}: damaged", e.name);
        let (start, end) = data(file, e).ok_or_else(damaged)?;
        if e.at < free {
            return Err(format!("{}: lies over another entry", e.name));
        }
        free = end;
        let packed = &file[start..end];
        let bytes = match e.method {
            STORED => packed.to_vec(),
            _ => decompress_to_vec_with_limit(packed, e.bytes).map_err(|_| damaged())?,
        };
        if bytes.len() != e.bytes || crc32fast::hash(&bytes) != e.crc {
            return Err(damaged());
        }
        if out.insert(e.name.clone(), bytes).is_some() {
            return Err(format!("{}: twice in the file", e.name));
        }
    }
    Ok(out)
}

fn directory(file: &[u8], name_ok: &impl Fn(&str) -> bool) -> Result<Vec<Listed>, String> {
    let last = file.len().checked_sub(END_LEN).ok_or("no ZIP file")?;
    // a comment of at most 65535 bytes can follow the end record
    let end = (last.saturating_sub(usize::from(u16::MAX))..=last)
        .rev()
        .find(|&i| {
            u32_at(file, i) == Some(END) && u16_at(file, i + 20).map(usize::from) == Some(last - i)
        })
        .ok_or(if u32_at(file, 0) == Some(LOCAL) {
            CUT
        } else {
            "no ZIP file"
        })?;
    let short = |at| u16_at(file, end + at).ok_or(CUT);
    let (disk, first_disk, here, count) = (short(4)?, short(6)?, short(8)?, short(10)?);
    let size = usize_at(file, end + 12).ok_or(CUT)?;
    let mut at = usize_at(file, end + 16).ok_or(CUT)?;
    if count == u16::MAX || u32_at(file, end + 16) == Some(u32::MAX) {
        return Err("a ZIP64 file: larger than this program reads".into());
    }
    if disk != 0 || first_disk != 0 || here != count {
        return Err("a ZIP file in several volumes, which this format does not allow".into());
    }
    if at.checked_add(size) != Some(end) {
        return Err(CUT.into());
    }
    let mut list = Vec::new();
    for _ in 0..count {
        list.push(listed(file, &mut at, name_ok)?);
    }
    if at == end {
        Ok(list)
    } else {
        Err(CUT.into())
    }
}

fn listed(file: &[u8], at: &mut usize, name_ok: &impl Fn(&str) -> bool) -> Result<Listed, String> {
    let head = file.get(*at..*at + CENTRAL_LEN).ok_or(CUT)?;
    if u32_at(head, 0) != Some(CENTRAL) {
        return Err(CUT.into());
    }
    let short = |i| usize::from(u16_at(head, i).unwrap_or(0));
    let long = |i| u32_at(head, i).unwrap_or(0);
    let size = |i| usize::try_from(long(i)).map_err(|_| CUT.to_string());
    let names = *at + CENTRAL_LEN;
    let name = file.get(names..names + short(28)).ok_or(CUT)?;
    *at = names + short(28) + short(30) + short(32);
    let name = match std::str::from_utf8(name) {
        Ok(n) if name_ok(n) => n.to_string(),
        _ => {
            return Err(format!(
                "{:?}: a name this format does not allow",
                String::from_utf8_lossy(name)
            ))
        }
    };
    let flags = short(8);
    // bit 0 encrypted, 5 patch data, 6 strong encryption, 13 hidden names
    if flags & (1 | 1 << 5 | 1 << 6 | 1 << 13) != 0 {
        return Err(format!(
            "{name}: encrypted, which this format does not allow"
        ));
    }
    let method = u16_at(head, 10).unwrap_or(u16::MAX);
    if method != STORED && method != DEFLATED {
        return Err(format!(
            "{name}: packed in a way this format does not allow (method {method})"
        ));
    }
    if [20, 24, 42].iter().any(|&i| long(i) == u32::MAX) {
        return Err(format!("{name}: larger than this program reads (ZIP64)"));
    }
    Ok(Listed {
        name,
        method,
        crc: long(16),
        packed: size(20)?,
        bytes: size(24)?,
        at: size(42)?,
    })
}

/// Where the packed bytes of `e` lie; `None` when its own head says something else than the
/// directory.
fn data(file: &[u8], e: &Listed) -> Option<(usize, usize)> {
    let head = file.get(e.at..e.at.checked_add(LOCAL_LEN)?)?;
    let names = e.at + LOCAL_LEN;
    let name = names..names + usize::from(u16_at(head, 26)?);
    let start = name.end + usize::from(u16_at(head, 28)?);
    let end = start.checked_add(e.packed)?;
    let same = u32_at(head, 0)? == LOCAL
        && u16_at(head, 8)? == e.method
        && file.get(name)? == e.name.as_bytes()
        && end <= file.len()
        && (e.method != STORED || e.packed == e.bytes);
    same.then_some((start, end))
}

/// A ZIP of `entries` in the order given, the first one stored. The same entries give the
/// same bytes.
///
/// # Errors
/// If it gets larger than a ZIP without ZIP64 can be.
pub fn write(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let too_large = || "more than a ZIP file holds".to_string();
    let long = |n: usize| u32::try_from(n).map_err(|_| too_large());
    let short = |n: usize| u16::try_from(n).map_err(|_| too_large());
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (i, (name, bytes)) in entries.iter().enumerate() {
        let packed = (i > 0)
            .then(|| compress_to_vec(bytes, 6))
            .filter(|p| p.len() < bytes.len());
        let method = if packed.is_some() { DEFLATED } else { STORED };
        let data = packed.as_deref().unwrap_or(bytes);
        let at = long(out.len())?;
        // what the head of the entry and the directory both say
        let mut both = Vec::with_capacity(26);
        for v in [NEEDS, 0, method, 0, DATE] {
            both.extend(v.to_le_bytes());
        }
        for v in [
            crc32fast::hash(bytes),
            long(data.len())?,
            long(bytes.len())?,
        ] {
            both.extend(v.to_le_bytes());
        }
        both.extend(short(name.len())?.to_le_bytes());
        both.extend([0; 2]); // no extra field
        out.extend(LOCAL.to_le_bytes());
        out.extend(&both);
        out.extend(name.as_bytes());
        out.extend(data);
        list.extend(CENTRAL.to_le_bytes());
        list.extend(MADE_BY.to_le_bytes());
        list.extend(&both);
        list.extend([0; 6]); // no comment, volume 0, no attributes
        list.extend(FILE_MODE.to_le_bytes());
        list.extend(at.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let (at, size, count) = (long(out.len())?, long(list.len())?, short(entries.len())?);
    out.extend(list);
    out.extend(END.to_le_bytes());
    out.extend([0; 4]); // volume 0
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0; 2]); // no comment
    Ok(out)
}
