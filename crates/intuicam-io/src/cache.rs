//! STEP files read once: the exact solids are kept beside, in solidcore's own binary body
//! format, and taken from there while the STEP file and the kernel stay the same. Making the
//! B-reps from STEP takes most of the time a machine needs to load (the Intui lathe 9.9 s on
//! one processor, 0.24 s from the kernel's files; measured 2026-12-25).
//!
//! STEP stays the format that is stored and exchanged. The kernel's format changes with the
//! kernel, so its files live in the user's cache folder only and can be deleted at any time.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use solidcore_record::brep::{envelope, Brep};
use solidcore_record::native::{decode, encode, Runtime, Saved};

use intuicam_geom::DMat4;

use crate::step::{read_step_solids, StepSolid};

/// The commit of solidcore this workspace is built with (`Cargo.toml`), and a count for
/// changes of our own reader. Files of another version are not used.
const VERSION: &str = "91bb5536298f63077b19b136eec90a1d610e42ec-1";

/// Every solid of the STEP file at `path`, as [`read_step_solids`] gives them, from the cache
/// when it has them. A cache that cannot be read or written only costs time.
///
/// # Errors
///
/// When the file cannot be read, or not every solid in it.
pub fn load_step_solids(path: &Path) -> Result<Vec<StepSolid>, String> {
    load_with(path, folder().as_deref())
}

/// [`load_step_solids`] without the places in the file's assembly, for parts that the caller
/// places.
///
/// # Errors
///
/// As [`load_step_solids`].
pub fn load_step_breps(path: &Path) -> Result<Vec<(String, Brep)>, String> {
    let solids = load_step_solids(path)?;
    Ok(solids.into_iter().map(|s| (s.name, s.brep)).collect())
}

/// [`load_step_solids`] with the cache in `folder`, or without one.
///
/// # Errors
///
/// As [`load_step_solids`].
pub fn load_with(path: &Path, folder: Option<&Path>) -> Result<Vec<StepSolid>, String> {
    let at = |e: String| format!("{}: {e}", path.display());
    let text = std::fs::read_to_string(path).map_err(|e| at(e.to_string()))?;
    let kept = folder.map(|f| f.join(VERSION).join(format!("{}.scbreps", key(&text))));
    if let Some(solids) = kept.as_ref().and_then(|f| unpack(&std::fs::read(f).ok()?)) {
        return Ok(solids);
    }
    let solids = read_step_solids(&text).map_err(|e| at(e.to_string()))?;
    // the reader leaves out a solid it cannot read as long as another is left
    let stated: usize = ["MANIFOLD_SOLID_BREP(", "BREP_WITH_VOIDS("]
        .iter()
        .map(|k| text.matches(k).count())
        .sum();
    if solids.len() < stated {
        return Err(at(format!("{} of {stated} solids read", solids.len())));
    }
    if let (Some(file), Some(bytes)) = (kept, pack(&solids)) {
        if let Err(e) = write_whole(&file, &bytes) {
            log::debug!("{}: {e}", file.display());
        }
    }
    Ok(solids)
}

/// `INTUI_CACHE`, else the user's cache folder of the system.
fn folder() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(own) = var("INTUI_CACHE") {
        return Some(own);
    }
    let base = if cfg!(target_os = "windows") {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Caches"))
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))
    };
    base.map(|b| b.join("intui").join("breps"))
}

/// Tells the contents of STEP files apart: their length and two 64-bit hashes.
fn key(text: &str) -> String {
    let hash = |salt: u8| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (salt, text).hash(&mut h);
        h.finish()
    };
    format!("{:x}-{:016x}{:016x}", text.len(), hash(0), hash(1))
}

/// Per solid its name, its places (16 numbers each, column by column) and its body file, each
/// after its length in bytes.
fn pack(solids: &[StepSolid]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for StepSolid { name, brep, at } in solids {
        let body = encode(&Saved {
            solid: brep.clone(),
            metadata: envelope::Metadata {
                version: envelope::VERSION,
                color: None,
                paint: None,
                boundaries: None,
                face_sources: None,
                history: None,
                preserve_boundaries: false,
            },
            runtime: Runtime {
                size: 0.0,
                coarse_missing: None,
            },
        })
        .ok()?;
        let at = at.iter().flat_map(DMat4::to_cols_array);
        let at: Vec<u8> = at.flat_map(f64::to_le_bytes).collect();
        for part in [name.as_bytes(), &at, &body] {
            out.extend((part.len() as u64).to_le_bytes());
            out.extend(part);
        }
    }
    Some(out)
}

fn unpack(mut bytes: &[u8]) -> Option<Vec<StepSolid>> {
    let mut part = || -> Option<Option<&[u8]>> {
        if bytes.is_empty() {
            return Some(None);
        }
        let (n, rest) = bytes.split_first_chunk::<8>()?;
        let (part, rest) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*n)).ok()?)?;
        bytes = rest;
        Some(Some(part))
    };
    let mut out = Vec::new();
    while let Some(name) = part()? {
        let name = std::str::from_utf8(name).ok()?.to_owned();
        let mut numbers = part()??
            .chunks(8)
            .map(|b| Some(f64::from_le_bytes(b.try_into().ok()?)));
        let mut at = Vec::new();
        while let Some(first) = numbers.next() {
            let mut place = [first?; 16];
            for n in &mut place[1..] {
                *n = numbers.next()??;
            }
            at.push(DMat4::from_cols_array(&place));
        }
        let brep = decode(part()??).ok()?.solid;
        out.push(StepSolid { name, brep, at });
    }
    (!out.is_empty()).then_some(out)
}

/// Another program that reads the same part at the same time sees the whole file or none.
fn write_whole(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let own = std::thread::current().id();
    let draft = file.with_extension(format!("{}-{own:?}.tmp", std::process::id()));
    std::fs::write(&draft, bytes)
        .and_then(|()| std::fs::rename(&draft, file))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&draft);
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference: the reader without a cache on the same file; the solid is a cylinder of
    /// radius 5 and length 10 (volume 250π).
    #[test]
    fn a_kept_solid_is_the_one_read() {
        let dir = std::env::temp_dir().join(format!("intui-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let section = [(0.0, 0.0), (0.0, 5.0), (10.0, 5.0), (10.0, 0.0)]
            .map(|(z, r)| intuicam_geom::Zr::new(z, r));
        let text = crate::revolved_section_step(&section, "bar", "").unwrap();
        let file = dir.join("bar.step");
        std::fs::write(&file, &text).unwrap();
        let same = |a: &[StepSolid], b: &[StepSolid]| {
            let all = |s: &[StepSolid]| -> Vec<_> {
                let one = |s: &StepSolid| {
                    let brep = serde_json::to_string(&s.brep).unwrap();
                    (s.name.clone(), s.at.clone(), brep)
                };
                s.iter().map(one).collect()
            };
            all(a) == all(b)
        };
        let plain = load_with(&file, None).unwrap();
        let first = load_with(&file, Some(&dir)).unwrap();
        let kept = dir.join(VERSION).join(format!("{}.scbreps", key(&text)));
        assert!(same(
            &unpack(&std::fs::read(&kept).unwrap()).unwrap(),
            &plain
        ));
        assert!(same(&first, &plain) && same(&load_with(&file, Some(&dir)).unwrap(), &plain));
        let volume = crate::mesh_brep(&plain[0].brep, 1e-3).unwrap().volume();
        assert!(
            (volume - 250.0 * std::f64::consts::PI).abs() < 0.5,
            "{volume}"
        );
        // a spoilt file is read again from STEP
        std::fs::write(&kept, b"spoilt").unwrap();
        assert!(same(&load_with(&file, Some(&dir)).unwrap(), &plain));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// No outside reference: the kept files belong to the kernel in use.
    #[test]
    fn the_version_names_the_kernel_in_use() {
        let manifest = include_str!("../../../Cargo.toml");
        let commit = VERSION.split('-').next().unwrap();
        for line in manifest.lines().filter(|l| l.starts_with("solidcore-")) {
            assert!(line.contains(commit), "count VERSION on: {line}");
        }
    }
}
