//! The job file.

use super::{
    frame, frame_out, id, ids, keyed, list, material, material_out, maybe, not, shape, shape_out,
    side, text, texts, word, Result,
};
use crate::{job as j, saved as s, Digest, Input, Job, Operation};

fn finding(a: s::JobFinding) -> Result<j::Finding> {
    let s::JobFinding {
        source,
        severity,
        message,
        action,
        surfaces,
        steps,
        extensions,
    } = a;
    Ok(j::Finding {
        source: word!(j::FoundBy, source)?,
        severity: word!(j::Severity, severity)?,
        message,
        action: maybe(action, |a| {
            let s::JobFindingAction {
                when,
                text,
                extensions,
            } = a;
            Ok(j::Action {
                when: word!(j::When, when)?,
                text,
                extensions,
            })
        })?,
        surfaces: ids(&surfaces)?,
        steps: ids(&steps)?,
        extensions,
    })
}

fn finding_out(a: &j::Finding) -> s::JobFinding {
    let j::Finding {
        source,
        severity,
        message,
        action,
        surfaces,
        steps,
        extensions,
    } = a.clone();
    s::JobFinding {
        source: source.word().into(),
        severity: severity.word().into(),
        message,
        action: action.map(|a| {
            let j::Action {
                when,
                text,
                extensions,
            } = a;
            s::JobFindingAction {
                when: when.word().into(),
                text,
                extensions,
            }
        }),
        surfaces: texts(&surfaces),
        steps: texts(&steps),
        extensions,
    }
}

fn input(text: &str) -> Result<Input> {
    Ok(match text {
        "material" => Input::Material,
        "stock" => Input::Stock,
        "machine" => Input::Machine,
        _ => Input::Fact(id::<()>(text)?.uuid()),
    })
}

fn input_out(a: Input) -> String {
    match a {
        Input::Material => "material".into(),
        Input::Stock => "stock".into(),
        Input::Machine => "machine".into(),
        Input::Fact(i) => i.to_string(),
    }
}

fn digest(text: &str) -> Result<Digest> {
    Digest::parse(text).ok_or_else(|| not(text, "SHA-256"))
}

fn step(a: s::JobProgramSteps) -> Result<j::Step> {
    let s::JobProgramSteps {
        id: own,
        operation,
        side: on,
        tool,
        made_from,
        time_s,
        extensions,
    } = a;
    Ok(j::Step {
        id: id(&own)?,
        operation: Operation::from_word(&operation),
        side: maybe(on, side)?,
        tool,
        made_from: made_from
            .iter()
            .map(|(k, v)| Ok((input(k)?, digest(v)?)))
            .collect::<Result<_>>()?,
        time_s,
        extensions,
    })
}

fn step_out(a: &j::Step) -> s::JobProgramSteps {
    let j::Step {
        id,
        operation,
        side,
        tool,
        made_from,
        time_s,
        extensions,
    } = a.clone();
    s::JobProgramSteps {
        id: id.to_string(),
        operation: operation.word().into(),
        side: side.map(|w| w.word().into()),
        tool,
        made_from: made_from
            .into_iter()
            .map(|(k, v)| (input_out(k), v.to_string()))
            .collect(),
        time_s,
        extensions,
    }
}

fn program(a: s::JobProgram) -> Result<j::Program> {
    let s::JobProgram {
        file,
        sha256,
        bytes,
        dialect,
        does,
        work_offset,
        steps,
        lines,
        cycle_time_s,
        released_unverified,
        findings,
        extensions,
    } = a;
    Ok(j::Program {
        file,
        sha256: digest(&sha256)?,
        bytes,
        dialect,
        does: maybe(does, |w| word!(j::Does, w))?,
        work_offset,
        steps: list(steps, step)?,
        lines: list(lines, |l| {
            let s::JobLines {
                first,
                last,
                step,
                finishes,
                roughs,
                extensions,
            } = l;
            Ok(j::Lines {
                first,
                last,
                step: maybe(step, |i| id(&i))?,
                finishes: ids(&finishes)?,
                roughs: ids(&roughs)?,
                extensions,
            })
        })?,
        cycle_time_s,
        released_unverified: released_unverified.is_some(),
        findings: list(findings, finding)?,
        extensions,
    })
}

fn program_out(a: &j::Program) -> s::JobProgram {
    let j::Program {
        file,
        sha256,
        bytes,
        dialect,
        does,
        work_offset,
        steps,
        lines,
        cycle_time_s,
        released_unverified,
        findings,
        extensions,
    } = a.clone();
    s::JobProgram {
        file,
        sha256: sha256.hex(),
        bytes,
        dialect,
        does: does.map(|w| w.word().into()),
        work_offset,
        steps: steps.iter().map(step_out).collect(),
        lines: lines
            .into_iter()
            .map(|l| {
                let j::Lines {
                    first,
                    last,
                    step,
                    finishes,
                    roughs,
                    extensions,
                } = l;
                s::JobLines {
                    first,
                    last,
                    step: text(step),
                    finishes: texts(&finishes),
                    roughs: texts(&roughs),
                    extensions,
                }
            })
            .collect(),
        cycle_time_s,
        released_unverified: released_unverified.then_some(true),
        findings: findings.iter().map(finding_out).collect(),
        extensions,
    }
}

fn holding(a: s::Holding) -> j::Holding {
    let s::Holding {
        diameter_mm,
        bore_mm,
        length_mm,
        stick_out_mm,
        front_z_mm,
        jaw_face_z_mm,
        stop,
        tailstock,
        extensions,
    } = a;
    j::Holding {
        diameter_mm,
        bore_mm,
        length_mm,
        stick_out_mm,
        front_z_mm,
        jaw_face_z_mm,
        stop: stop.map(|a| {
            let s::HoldingStop {
                tool,
                loose_stick_out_mm,
                extensions,
            } = a;
            j::Stop {
                tool,
                loose_stick_out_mm,
                extensions,
            }
        }),
        tailstock: tailstock.map(|a| {
            let s::HoldingTailstock {
                reading_mm,
                quill_out_mm,
                supports,
                extensions,
            } = a;
            j::Tailstock {
                reading_mm,
                quill_out_mm,
                supports: supports.is_some(),
                extensions,
            }
        }),
        extensions,
    }
}

fn holding_out(a: j::Holding) -> s::Holding {
    let j::Holding {
        diameter_mm,
        bore_mm,
        length_mm,
        stick_out_mm,
        front_z_mm,
        jaw_face_z_mm,
        stop,
        tailstock,
        extensions,
    } = a;
    s::Holding {
        diameter_mm,
        bore_mm,
        length_mm,
        stick_out_mm,
        front_z_mm,
        jaw_face_z_mm,
        stop: stop.map(|a| {
            let j::Stop {
                tool,
                loose_stick_out_mm,
                extensions,
            } = a;
            s::HoldingStop {
                tool,
                loose_stick_out_mm,
                extensions,
            }
        }),
        tailstock: tailstock.map(|a| {
            let j::Tailstock {
                reading_mm,
                quill_out_mm,
                supports,
                extensions,
            } = a;
            let supports = supports.then_some(true);
            s::HoldingTailstock {
                reading_mm,
                quill_out_mm,
                supports,
                extensions,
            }
        }),
        extensions,
    }
}

fn setup(a: s::JobSetup) -> Result<j::Setup> {
    let s::JobSetup {
        number,
        part_frame,
        programs,
        holding: held,
        work_mm,
        tools,
        extensions,
    } = a;
    Ok(j::Setup {
        number,
        part_frame: frame(part_frame),
        programs: list(programs, program)?,
        holding: held.map(holding),
        work_mm,
        tools: tools
            .into_iter()
            .map(|t| {
                let s::JobSetupTools {
                    number,
                    name,
                    nose_radius_mm,
                    programmed_point,
                    outline_mm,
                    extensions,
                } = t;
                j::JobTool {
                    number,
                    name,
                    nose_radius_mm,
                    programmed_point,
                    outline_mm,
                    extensions,
                }
            })
            .collect(),
        extensions,
    })
}

fn setup_out(a: &j::Setup) -> s::JobSetup {
    let j::Setup {
        number,
        part_frame,
        programs,
        holding,
        work_mm,
        tools,
        extensions,
    } = a.clone();
    s::JobSetup {
        number,
        part_frame: frame_out(&part_frame),
        programs: programs.iter().map(program_out).collect(),
        holding: holding.map(holding_out),
        work_mm,
        tools: tools
            .into_iter()
            .map(|t| {
                let j::JobTool {
                    number,
                    name,
                    nose_radius_mm,
                    programmed_point,
                    outline_mm,
                    extensions,
                } = t;
                s::JobSetupTools {
                    number,
                    name,
                    nose_radius_mm,
                    programmed_point,
                    outline_mm,
                    extensions,
                }
            })
            .collect(),
        extensions,
    }
}

fn job_surface(a: s::JobSurface) -> Result<j::JobSurface> {
    let s::JobSurface {
        name,
        shape: looks,
        wanted,
        expected,
        extensions,
    } = a;
    Ok(j::JobSurface {
        name,
        shape: maybe(looks, shape)?,
        wanted: list(wanted, |w| {
            let s::JobSurfaceWanted {
                requirement,
                text,
                lower_mm,
                upper_mm,
                extensions,
            } = w;
            Ok(j::WantedThen {
                requirement: id(&requirement)?,
                text,
                lower_mm,
                upper_mm,
                extensions,
            })
        })?,
        expected: expected
            .into_iter()
            .map(|e| {
                let s::JobSurfaceExpected {
                    characteristic,
                    value_mm,
                    extensions,
                } = e;
                j::Expected {
                    characteristic,
                    value_mm,
                    extensions,
                }
            })
            .collect(),
        extensions,
    })
}

fn job_surface_out(a: &j::JobSurface) -> s::JobSurface {
    let j::JobSurface {
        name,
        shape,
        wanted,
        expected,
        extensions,
    } = a.clone();
    s::JobSurface {
        name,
        shape: shape.as_ref().map(shape_out),
        wanted: wanted
            .into_iter()
            .map(|w| {
                let j::WantedThen {
                    requirement,
                    text,
                    lower_mm,
                    upper_mm,
                    extensions,
                } = w;
                let requirement = requirement.to_string();
                s::JobSurfaceWanted {
                    requirement,
                    text,
                    lower_mm,
                    upper_mm,
                    extensions,
                }
            })
            .collect(),
        expected: expected
            .into_iter()
            .map(|e| {
                let j::Expected {
                    characteristic,
                    value_mm,
                    extensions,
                } = e;
                s::JobSurfaceExpected {
                    characteristic,
                    value_mm,
                    extensions,
                }
            })
            .collect(),
        extensions,
    }
}

pub(crate) fn job(a: s::Job) -> Result<Job> {
    let s::Job {
        format: _,
        version: _,
        draft: _, // all three hold, or the schema refuses the file
        id: own,
        writer,
        part,
        origin,
        record,
        design,
        machine,
        material: of,
        surfaces,
        setups,
        findings,
        extensions,
    } = a;
    Ok(Job {
        id: id(&own)?,
        writer: {
            let s::Writer {
                name,
                version,
                extensions,
            } = writer;
            j::Writer {
                name,
                version,
                extensions,
            }
        },
        part,
        origin: word!(j::JobOrigin, origin)?,
        record: maybe(record, |i| id(&i))?,
        design: maybe(design, |i| id(&i))?,
        machine,
        material: of.map(material),
        surfaces: surfaces
            .into_iter()
            .map(|(k, v)| Ok((id(&k)?, job_surface(v)?)))
            .collect::<Result<_>>()?,
        setups: list(setups, setup)?,
        findings: list(findings, finding)?,
        extensions,
    })
}

pub(crate) fn job_out(a: &Job) -> s::Job {
    let Job {
        id,
        writer,
        part,
        origin,
        record,
        design,
        machine,
        material,
        surfaces,
        setups,
        findings,
        extensions,
    } = a;
    s::Job {
        format: "intuicam-job".into(),
        version: 3,
        draft: Some(crate::DRAFT),
        id: id.to_string(),
        writer: {
            let j::Writer {
                name,
                version,
                extensions,
            } = writer.clone();
            s::Writer {
                name,
                version,
                extensions,
            }
        },
        part: part.clone(),
        origin: origin.word().into(),
        record: text(*record),
        design: text(*design),
        machine: machine.clone(),
        material: material.as_ref().map(material_out),
        surfaces: keyed(surfaces, job_surface_out),
        setups: setups.iter().map(setup_out).collect(),
        findings: findings.iter().map(finding_out).collect(),
        extensions: extensions.clone(),
    }
}
