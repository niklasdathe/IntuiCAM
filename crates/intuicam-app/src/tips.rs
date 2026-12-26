//! The illustrated tips on the settings (`intuicam-tips`, plan
//! `docs/plans/setting-tips.md`): a card on hover, pinned with its long form by `F1`.
//! The drawings are planned on the example part with the job's material, machine and
//! tools, off the UI thread natively, and redrawn when those change.

use std::collections::HashMap;

use egui::{Key, Response};
use intuicam_project::Settings;
use intuicam_tips::example::Inputs;
use intuicam_tips::{illustrate, Context, Illustration, TipId};

/// What the drawings depend on: material, machine and tool library, by id.
type Inputs3 = (String, String, String);

fn key(s: &Settings) -> Inputs3 {
    (
        s.material.id.clone(),
        s.machine.id.clone(),
        s.tools.id.clone(),
    )
}

fn compute(inputs: Inputs) -> Vec<(TipId, Illustration)> {
    let ctx = Context::new(inputs);
    TipId::ALL
        .into_iter()
        .map(|id| (id, illustrate(id, &ctx)))
        .collect()
}

/// The tips' drawings and the pinned tip.
#[derive(Default)]
pub struct Tips {
    /// The inputs the drawings in `ill` (or being computed) are for.
    key: Option<Inputs3>,
    ill: HashMap<TipId, Illustration>,
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<std::sync::mpsc::Receiver<Vec<(TipId, Illustration)>>>,
    /// A tip was asked for this frame (the web app computes on demand).
    wanted: bool,
    /// The tip shown in a window with its long form (`F1`).
    pinned: Option<TipId>,
}

impl Tips {
    /// Attaches tip `id` to a setting's response: the card on hover, `F1` pins it.
    pub fn attach(&mut self, resp: Response, id: TipId) -> Response {
        if resp.hovered() || resp.has_focus() {
            self.wanted = true;
            if resp.ctx.input(|i| i.key_pressed(Key::F1)) {
                self.pinned = Some(id);
            }
        }
        let ill = self.ill.get(&id);
        resp.on_hover_ui(|ui| intuicam_view::tips::card(ui, id.tip(), ill, false))
    }

    /// Once per frame, after the panels: starts or collects the drawings, and shows the
    /// pinned tip (closed by its button or `Esc`).
    pub fn frame(&mut self, ctx: &egui::Context, settings: &Settings) {
        let k = key(settings);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(rx) = &self.pending {
                if let Ok(v) = rx.try_recv() {
                    self.ill = v.into_iter().collect();
                    self.pending = None;
                }
            }
            if self.key.as_ref() != Some(&k) {
                let inputs = Inputs {
                    material: settings.material.clone(),
                    machine: settings.machine.clone(),
                    tools: settings.tools.clone(),
                    ..Inputs::default()
                };
                let (tx, rx) = std::sync::mpsc::channel();
                let repaint = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(compute(inputs));
                    repaint.request_repaint();
                });
                self.pending = Some(rx);
                self.key = Some(k);
            }
        }
        #[cfg(target_arch = "wasm32")]
        if self.wanted && self.key.as_ref() != Some(&k) {
            // no threads on the web: computed once on the first hover
            self.ill = compute(Inputs {
                material: settings.material.clone(),
                machine: settings.machine.clone(),
                tools: settings.tools.clone(),
                ..Inputs::default()
            })
            .into_iter()
            .collect();
            self.key = Some(k);
        }
        self.wanted = false;

        if let Some(id) = self.pinned {
            let mut open = true;
            egui::Window::new(id.tip().title)
                .id(egui::Id::unique("pinned tip"))
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .show(ctx, |ui| {
                    intuicam_view::tips::card(ui, id.tip(), self.ill.get(&id), true);
                });
            if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.pinned = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use intuicam_tips::TipId;

    // Reference: none outside the app (a coverage check, kept as a regression test): every
    // tip of `intuicam-tips` is attached to a setting in the app's panels, so none is
    // written and then never shown (plan `docs/plans/setting-tips.md`, "Every setting
    // gets one").
    #[test]
    fn every_tip_is_attached_to_a_setting() {
        let app = include_str!("app.rs");
        for id in TipId::ALL {
            let name = format!("TipId::{id:?}");
            assert!(
                app.contains(&format!("attach(r, {name})")),
                "{name} is not attached in app.rs"
            );
        }
    }
}
