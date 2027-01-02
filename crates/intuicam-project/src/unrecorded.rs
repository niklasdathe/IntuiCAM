//! The surfaces of a part that has no record: one made here or scanned, without a drawing file.
//! A job file names them all the same, by IDs that hold in this file only.

use intui_model::{Design, Digest, Drawing, Extensions, Facts, Id, Part};
use intuicam_analysis::{add_drawing, surfaces, Found};

use crate::record::RecordError;
use crate::{Job, JobError};

/// A part, and whether it is a record somebody can look up.
pub(crate) struct Known {
    pub(crate) part: Part,
    pub(crate) recorded: bool,
}

impl Job {
    /// The record of the part, or what stands for it.
    pub(crate) fn known(&mut self) -> Result<Known, JobError> {
        match self.record() {
            Ok(part) if !part.facts.surfaces.is_empty() => {
                return Ok(Known {
                    part: part.clone(),
                    recorded: true,
                })
            }
            // until the record has surfaces (#754, #757)
            Ok(_) | Err(RecordError::NoDrawing) => {}
            Err(RecordError::Job(e)) => return Err(e),
            Err(e) => return Err(JobError::JobFile(e.to_string())),
        }
        let faces = self.exact_faces.clone();
        let found = surfaces(self.analysis()?, &faces, &[]);
        let mut known = of(self.part_name(), &found)?;
        let facts = &mut known.part.facts;
        facts.material = Some(crate::record::material_of(&self.settings.material));
        facts.making.machine = Some(self.settings.machine.name.clone());
        Ok(known)
    }
}

/// A part that has what was `found`.
pub(crate) fn of(name: &str, found: &Found) -> Result<Known, JobError> {
    let name = if name.is_empty() { "part" } else { name };
    let sha = Digest::of(format!("{name}{found:?}").as_bytes()).0;
    let mut facts = Facts::new(Id::of_import(&sha, "part"), name);
    let drawing = Drawing {
        file: "design/none".into(),
        part_frame: found.frame.clone(),
        original_name: None,
        unit_mm: None,
        extensions: Extensions::new(),
    };
    let design: Id<Design> = Id::of_import(&sha, "design");
    add_drawing(&mut facts, design, drawing, found, &sha)
        .map_err(|p| JobError::JobFile(p.to_string()))?;
    Ok(Known {
        part: Part::new(facts),
        recorded: false,
    })
}
