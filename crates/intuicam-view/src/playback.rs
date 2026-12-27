//! Machining playback controls (`docs/plans/machining-playback.md`, P1): the clock that
//! runs a [`Timeline`] at a chosen speed, the transport bar under the view, and the
//! keyboard shortcuts. The clock takes the wall time from the host (`dt` per frame), so
//! it is tested with any clock and never reads one itself.
//!
//! Controls per WCAG 2.2 SC 2.1.1 (every function from the keyboard) and SC 2.2.2 (moving
//! content can be paused), and ISO 9241-110:2020 (controllability, conformity with user
//! expectations: `Space` plays and pauses as in media players). Symbols after ISO/IEC
//! 18035:2003 (icon symbols for controlling multimedia software), **unverified**: the
//! standard's text has not been checked; the shapes are the common ones (▶ ⏸ ⏮ ⏭).

use egui::{Color32, Key, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use intuicam_nc::Timeline;

/// The speeds offered, as multiples of real time. `1.0` (100 %) is the default.
pub const SPEEDS: [f64; 9] = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 25.0, 100.0];

/// Index of 100 % in [`SPEEDS`].
pub const REAL_TIME: usize = 3;

/// What a control or a key asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Play or pause.
    PlayPause,
    /// One speed step up.
    Faster,
    /// One speed step down.
    Slower,
    /// Back to 100 %.
    RealTime,
    /// To the start of the next timed step (pauses).
    StepForward,
    /// To the start of the current step, or the one before (pauses).
    StepBack,
    /// To the start of the next operation.
    NextOperation,
    /// To the start of the current operation, or the one before.
    PreviousOperation,
    /// To the start of the run.
    Start,
    /// To the end of the run.
    End,
    /// Switch between the 2D and the 3D view.
    ToggleView,
}

impl Action {
    /// The keys, as the tooltips show them.
    #[must_use]
    pub fn keys(self) -> &'static str {
        match self {
            Action::PlayPause => "Space",
            Action::Faster => "+ or ]",
            Action::Slower => "- or [",
            Action::RealTime => "1",
            Action::StepForward => "→",
            Action::StepBack => "←",
            Action::NextOperation => "Shift + →",
            Action::PreviousOperation => "Shift + ←",
            Action::Start => "Home",
            Action::End => "End",
            Action::ToggleView => "V",
        }
    }
}

/// The playback clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transport {
    /// Time in the run, s.
    pub t: f64,
    /// Running.
    pub playing: bool,
    /// Index into [`SPEEDS`].
    pub speed: usize,
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            t: 0.0,
            playing: false,
            speed: REAL_TIME,
        }
    }
}

impl Transport {
    /// The speed as a multiple of real time.
    #[must_use]
    pub fn rate(&self) -> f64 {
        SPEEDS[self.speed.min(SPEEDS.len() - 1)]
    }

    /// Advances by `dt` seconds of wall time on a run of `total` seconds; stops at the
    /// end.
    pub fn advance(&mut self, dt: f64, total: f64) {
        if !self.playing || dt.is_nan() || dt <= 0.0 {
            return;
        }
        self.t = (self.t + dt * self.rate()).min(total);
        if self.t >= total {
            self.playing = false;
        }
    }

    /// [`Transport::advance`], stopping at the first of `stops` (s) it would pass: the
    /// clock pauses exactly there and the stop's index is returned. A stop the clock
    /// stands on does not stop it again, so play continues from there.
    pub fn advance_with_stops(&mut self, dt: f64, total: f64, stops: &[f64]) -> Option<usize> {
        let before = self.t;
        self.advance(dt, total);
        let hit = stops
            .iter()
            .enumerate()
            .filter(|(_, &s)| s > before && s <= self.t)
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map(|(k, &s)| (k, s));
        if let Some((k, s)) = hit {
            self.t = s;
            self.playing = false;
            return Some(k);
        }
        None
    }

    /// Does `action` on `timeline`, whose operations start at `operations` (s, sorted).
    /// [`Action::ToggleView`] is the host's; it changes nothing here.
    pub fn apply(&mut self, action: Action, timeline: &Timeline, operations: &[f64]) {
        let total = timeline.total_s();
        const EPS: f64 = 1e-9;
        match action {
            Action::PlayPause => {
                if !self.playing && self.t >= total - EPS {
                    self.t = 0.0;
                }
                self.playing = !self.playing;
            }
            Action::Faster => self.speed = (self.speed + 1).min(SPEEDS.len() - 1),
            Action::Slower => self.speed = self.speed.saturating_sub(1),
            Action::RealTime => self.speed = REAL_TIME,
            Action::StepForward => {
                self.playing = false;
                self.t = timeline
                    .items
                    .iter()
                    .map(|i| i.start_s)
                    .find(|&s| s > self.t + EPS)
                    .unwrap_or(total);
            }
            Action::StepBack => {
                self.playing = false;
                self.t = timeline
                    .items
                    .iter()
                    .map(|i| i.start_s)
                    .rev()
                    .find(|&s| s < self.t - EPS)
                    .unwrap_or(0.0);
            }
            Action::NextOperation => {
                self.t = operations
                    .iter()
                    .copied()
                    .find(|&s| s > self.t + EPS)
                    .unwrap_or(total);
            }
            Action::PreviousOperation => {
                // within the first second of an operation, go to the one before
                self.t = operations
                    .iter()
                    .copied()
                    .rev()
                    .find(|&s| s < self.t - 1.0)
                    .unwrap_or(0.0);
            }
            Action::Start => self.t = 0.0,
            Action::End => {
                self.t = total;
                self.playing = false;
            }
            Action::ToggleView => {}
        }
        self.t = self.t.clamp(0.0, total);
    }
}

/// The shortcuts pressed this frame. None while a text field has the keyboard, so they
/// never fire while the user types.
#[must_use]
pub fn keyboard(ctx: &egui::Context) -> Vec<Action> {
    if ctx.egui_wants_keyboard_input() {
        return Vec::new();
    }
    ctx.input(|i| {
        let mut out = Vec::new();
        let shift = i.modifiers.shift;
        for (key, action) in [
            (Key::Space, Action::PlayPause),
            (Key::Plus, Action::Faster),
            (Key::Equals, Action::Faster),
            (Key::CloseBracket, Action::Faster),
            (Key::Minus, Action::Slower),
            (Key::OpenBracket, Action::Slower),
            (Key::Num1, Action::RealTime),
            (Key::Home, Action::Start),
            (Key::End, Action::End),
            (Key::V, Action::ToggleView),
        ] {
            if i.key_pressed(key) && !out.contains(&action) {
                out.push(action);
            }
        }
        if i.key_pressed(Key::ArrowRight) {
            out.push(if shift {
                Action::NextOperation
            } else {
                Action::StepForward
            });
        }
        if i.key_pressed(Key::ArrowLeft) {
            out.push(if shift {
                Action::PreviousOperation
            } else {
                Action::StepBack
            });
        }
        out
    })
}

/// A marker on the time bar (an operation start, a finding).
#[derive(Debug, Clone)]
pub struct Marker {
    /// When, s.
    pub t_s: f64,
    /// Colour.
    pub color: Color32,
    /// Hover text.
    pub label: String,
}

/// The symbols of the transport bar, drawn as shapes so that no font needs to hold them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Previous,
    StepBack,
    Play,
    Pause,
    StepForward,
    Next,
    Slower,
    Faster,
}

/// A button with `icon` drawn in it; `true` when clicked.
fn icon_button(ui: &mut Ui, icon: Icon, hover: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(32.0, 26.0), Sense::click());
    let visuals = ui.style().interact(&resp);
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        visuals.corner_radius,
        visuals.weak_bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    let c = rect.center();
    let col = visuals.fg_stroke.color;
    let tri = |dir: f32, x: f32| {
        // a triangle pointing right (dir 1) or left (dir -1), 10 px high
        egui::Shape::convex_polygon(
            vec![
                Pos2::new(x - 5.0 * dir, c.y - 6.0),
                Pos2::new(x + 5.0 * dir, c.y),
                Pos2::new(x - 5.0 * dir, c.y + 6.0),
            ],
            col,
            Stroke::NONE,
        )
    };
    let bar = |x: f32| {
        egui::Shape::rect_filled(
            Rect::from_center_size(Pos2::new(x, c.y), Vec2::new(2.5, 12.0)),
            0.0,
            col,
        )
    };
    let shapes = match icon {
        Icon::Play => vec![tri(1.0, c.x + 1.0)],
        Icon::Pause => vec![
            egui::Shape::rect_filled(
                Rect::from_center_size(Pos2::new(c.x - 3.5, c.y), Vec2::new(4.0, 12.0)),
                0.0,
                col,
            ),
            egui::Shape::rect_filled(
                Rect::from_center_size(Pos2::new(c.x + 3.5, c.y), Vec2::new(4.0, 12.0)),
                0.0,
                col,
            ),
        ],
        Icon::StepForward => vec![tri(1.0, c.x - 2.0), bar(c.x + 5.5)],
        Icon::StepBack => vec![bar(c.x - 5.5), tri(-1.0, c.x + 2.0)],
        Icon::Next => vec![tri(1.0, c.x - 6.0), tri(1.0, c.x + 2.0), bar(c.x + 8.5)],
        Icon::Previous => vec![bar(c.x - 8.5), tri(-1.0, c.x - 2.0), tri(-1.0, c.x + 6.0)],
        Icon::Slower => vec![egui::Shape::rect_filled(
            Rect::from_center_size(c, Vec2::new(12.0, 2.5)),
            0.0,
            col,
        )],
        Icon::Faster => vec![
            egui::Shape::rect_filled(Rect::from_center_size(c, Vec2::new(12.0, 2.5)), 0.0, col),
            egui::Shape::rect_filled(Rect::from_center_size(c, Vec2::new(2.5, 12.0)), 0.0, col),
        ],
    };
    painter.extend(shapes);
    resp.on_hover_text(hover).clicked()
}

/// `m:ss.s` for a time in seconds.
#[must_use]
pub fn clock(t: f64) -> String {
    let t = t.max(0.0);
    let m = (t / 60.0).floor();
    format!("{m:.0}:{:04.1}", t - 60.0 * m)
}

/// A length of time as `1:44`, to the second.
#[must_use]
pub fn minutes(t: f64) -> String {
    let s = t.max(0.0).round();
    let m = (s / 60.0).floor();
    format!("{m:.0}:{:02.0}", s - 60.0 * m)
}

/// The transport bar: buttons, speed, time readout and the time bar with operation
/// spans and markers. Dragging or clicking the bar seeks. `view_3d` names the view the
/// switch shows; returns the action a button asked for (seeks are applied directly).
pub fn transport_bar(
    ui: &mut Ui,
    transport: &mut Transport,
    timeline: &Timeline,
    operations: &[f64],
    markers: &[Marker],
    view_3d: bool,
) -> Option<Action> {
    let mut asked = None;
    let total = timeline.total_s();
    let theme = intuicam_theme::current(ui.ctx());
    ui.horizontal(|ui| {
        let button = |ui: &mut Ui, icon: Icon, action: Action, what: &str| -> Option<Action> {
            icon_button(ui, icon, &format!("{what} ({})", action.keys())).then_some(action)
        };
        asked = asked.or(button(
            ui,
            Icon::Previous,
            Action::PreviousOperation,
            "Previous operation",
        ));
        asked = asked.or(button(
            ui,
            Icon::StepBack,
            Action::StepBack,
            "Step back one move",
        ));
        if transport.playing {
            asked = asked.or(button(ui, Icon::Pause, Action::PlayPause, "Pause"));
        } else {
            asked = asked.or(button(ui, Icon::Play, Action::PlayPause, "Play"));
        }
        asked = asked.or(button(
            ui,
            Icon::StepForward,
            Action::StepForward,
            "Step forward one move",
        ));
        asked = asked.or(button(
            ui,
            Icon::Next,
            Action::NextOperation,
            "Next operation",
        ));
        ui.separator();
        asked = asked.or(button(ui, Icon::Slower, Action::Slower, "Slower"));
        let rate = transport.rate();
        let speed = format!("{:.0} %", rate * 100.0);
        let r = ui
            .add(
                egui::Button::new(egui::RichText::new(speed).monospace())
                    .min_size(Vec2::new(64.0, 26.0)),
            )
            .on_hover_text(format!(
                "Playback speed; 100 % is real time. Click for 100 % ({})",
                Action::RealTime.keys()
            ));
        if r.clicked() {
            asked = Some(Action::RealTime);
        }
        asked = asked.or(button(ui, Icon::Faster, Action::Faster, "Faster"));
        ui.separator();
        ui.label(
            egui::RichText::new(format!("{} / {}", clock(transport.t), clock(total))).monospace(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if view_3d { "3D" } else { "2D" };
            let r = ui
                .add(egui::Button::new(format!("View: {label}")).min_size(Vec2::new(70.0, 26.0)))
                .on_hover_text(format!(
                    "Switch between the 2D section and the machine in 3D ({})",
                    Action::ToggleView.keys()
                ));
            if r.clicked() {
                asked = Some(Action::ToggleView);
            }
        });
    });

    // the time bar
    let width = ui.available_width().max(100.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let x_of = |t: f64| -> f32 {
        if total > 0.0 {
            rect.left() + rect.width() * (t / total) as f32
        } else {
            rect.left()
        }
    };
    let track = Rect::from_min_max(
        Pos2::new(rect.left(), rect.center().y - 4.0),
        Pos2::new(rect.right(), rect.center().y + 4.0),
    );
    painter.rect_filled(track, 3.0, theme.view.raw_stock.c());
    // operation spans, alternating shades
    for (k, &s) in operations.iter().enumerate() {
        let e = operations.get(k + 1).copied().unwrap_or(total);
        let span = Rect::from_min_max(
            Pos2::new(x_of(s), track.top()),
            Pos2::new(x_of(e), track.bottom()),
        );
        let c = if k % 2 == 0 {
            theme.view.stock.c()
        } else {
            theme.view.feed.c().gamma_multiply(0.5)
        };
        painter.rect_filled(span, 0.0, c);
        painter.line_segment(
            [
                Pos2::new(x_of(s), rect.top() + 2.0),
                Pos2::new(x_of(s), rect.bottom() - 2.0),
            ],
            Stroke::new(1.0, theme.view.caption.c()),
        );
    }
    // played part
    painter.rect_filled(
        Rect::from_min_max(
            track.left_top(),
            Pos2::new(x_of(transport.t), track.bottom()),
        ),
        3.0,
        theme.view.feed.c().gamma_multiply(0.6),
    );
    let mut hover_text: Option<String> = None;
    let pointer = resp.hover_pos();
    for m in markers {
        let x = x_of(m.t_s);
        painter.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(x, rect.top()),
                Pos2::new(x + 5.0, rect.top() + 7.0),
                Pos2::new(x - 5.0, rect.top() + 7.0),
            ],
            m.color,
            Stroke::NONE,
        ));
        if pointer.is_some_and(|p| (p.x - x).abs() < 5.0) {
            hover_text = Some(m.label.clone());
        }
    }
    let head = x_of(transport.t);
    painter.circle_filled(Pos2::new(head, rect.center().y), 6.0, theme.view.insert.c());
    if let Some(p) = resp.interact_pointer_pos() {
        if (resp.dragged() || resp.clicked()) && total > 0.0 {
            transport.t = (f64::from((p.x - rect.left()) / rect.width()) * total).clamp(0.0, total);
        }
    }
    if let Some(p) = pointer {
        if hover_text.is_none() && total > 0.0 {
            let t = f64::from((p.x - rect.left()) / rect.width()) * total;
            hover_text = Some(clock(t.clamp(0.0, total)));
        }
    }
    if let Some(text) = hover_text {
        resp.on_hover_text_at_pointer(text);
    }
    asked
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_nc::{read, Dialect};
    use intuicam_tooling::{MachineDynamics, MachineProfile};

    fn timeline() -> Timeline {
        let mut m = MachineProfile::bench_linuxcnc();
        m.tool_change_time = 0.0;
        m.dynamics = Some(MachineDynamics {
            x_max_vel_mm_s: 50.0,
            z_max_vel_mm_s: 50.0,
            traj_max_vel_mm_s: 50.0,
            x_max_accel_mm_s2: 500.0,
            z_max_accel_mm_s2: 500.0,
            traj_max_accel_mm_s2: Some(500.0),
            spindle_accel_rpm_s: None,
        });
        // two 100 mm rapids of 2.1 s each (T = d/v + v/a)
        let p = read(
            "G7 G18 G21 G40 G80 G90 G94\nT1 M06 G43\nG0 X0 Z0\nG0 X0 Z-100\nG0 X0 Z0\nM2\n",
            Dialect::LinuxCnc,
        )
        .unwrap();
        Timeline::from_program(&p, &m)
    }

    // Reference: the clock is the definition of playback speed: at 100 % one second of
    // wall time is one second of the run, at k it is k seconds (fake clock, no wall
    // time read).
    #[test]
    fn real_time_by_default_and_speed_scales_time() {
        let tl = timeline();
        assert!((tl.total_s() - 4.2).abs() < 1e-9);
        let mut tr = Transport::default();
        assert_eq!(tr.rate(), 1.0);
        tr.apply(Action::PlayPause, &tl, &[]);
        for _ in 0..60 {
            tr.advance(1.0 / 60.0, tl.total_s());
        }
        assert!((tr.t - 1.0).abs() < 1e-9);
        tr.apply(Action::Faster, &tl, &[]);
        assert_eq!(tr.rate(), 2.0);
        tr.advance(0.5, tl.total_s());
        assert!((tr.t - 2.0).abs() < 1e-9);
        // pause holds the time
        tr.apply(Action::PlayPause, &tl, &[]);
        tr.advance(10.0, tl.total_s());
        assert!((tr.t - 2.0).abs() < 1e-9);
        // speed steps stop at both ends; `1` is real time again
        for _ in 0..20 {
            tr.apply(Action::Faster, &tl, &[]);
        }
        assert_eq!(tr.rate(), 100.0);
        for _ in 0..20 {
            tr.apply(Action::Slower, &tl, &[]);
        }
        assert_eq!(tr.rate(), 0.1);
        tr.apply(Action::RealTime, &tl, &[]);
        assert_eq!(tr.rate(), 1.0);
        // playing to the end stops there; play again restarts
        tr.apply(Action::PlayPause, &tl, &[]);
        tr.advance(100.0, tl.total_s());
        assert!(!tr.playing && (tr.t - tl.total_s()).abs() < 1e-12);
        tr.apply(Action::PlayPause, &tl, &[]);
        assert!(tr.playing && tr.t == 0.0);
    }

    // Reference: steps land on the timeline's item boundaries (2.1 s here), operations on
    // the operation starts given.
    #[test]
    fn steps_land_on_boundaries() {
        let tl = timeline();
        let mut tr = Transport::default();
        tr.apply(Action::StepForward, &tl, &[]);
        assert!((tr.t - 2.1).abs() < 1e-9, "{}", tr.t);
        tr.apply(Action::StepForward, &tl, &[]);
        assert!((tr.t - 4.2).abs() < 1e-9);
        tr.apply(Action::StepBack, &tl, &[]);
        assert!((tr.t - 2.1).abs() < 1e-9);
        tr.t = 3.0;
        tr.apply(Action::StepBack, &tl, &[]);
        assert!((tr.t - 2.1).abs() < 1e-9);
        let ops = [0.0, 2.1];
        tr.t = 0.5;
        tr.apply(Action::NextOperation, &tl, &ops);
        assert!((tr.t - 2.1).abs() < 1e-9);
        tr.apply(Action::NextOperation, &tl, &ops);
        assert!((tr.t - 4.2).abs() < 1e-9);
        tr.apply(Action::PreviousOperation, &tl, &ops);
        assert!((tr.t - 2.1).abs() < 1e-9);
        tr.apply(Action::Start, &tl, &ops);
        assert_eq!(tr.t, 0.0);
        tr.apply(Action::End, &tl, &ops);
        assert!((tr.t - 4.2).abs() < 1e-9);
    }

    // Reference: WCAG 2.2 SC 2.2.2 (the user controls moving content) and the plan's P4:
    // with stops at 1.0 s and 3.0 s, playing at 100 % pauses exactly at 1.0 s, play
    // continues from there and pauses at 3.0 s, not before.
    #[test]
    fn stops_pause_exactly_on_them() {
        let tl = timeline();
        let mut tr = Transport::default();
        tr.apply(Action::PlayPause, &tl, &[]);
        let stops = [3.0, 1.0];
        let mut hits = Vec::new();
        for _ in 0..300 {
            if let Some(k) = tr.advance_with_stops(1.0 / 60.0, tl.total_s(), &stops) {
                hits.push((k, tr.t));
                tr.apply(Action::PlayPause, &tl, &[]);
            }
        }
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert_eq!(hits[0], (1, 1.0));
        assert_eq!(hits[1], (0, 3.0));
    }

    #[test]
    fn clock_reads_minutes_and_seconds() {
        assert_eq!(clock(0.0), "0:00.0");
        assert_eq!(clock(125.74), "2:05.7");
        assert_eq!(minutes(103.9), "1:44");
        assert_eq!(minutes(59.7), "1:00");
    }
}
