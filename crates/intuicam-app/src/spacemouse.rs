//! 3Dconnexion's SpaceMouse moves the 3D views (issue #5). Its reports are read from the
//! device itself, without the maker's driver, on a thread of its own; the window moves the
//! view that shows by what the cap does at that frame.
//!
//! What the device reports (USB HID, all numbers little-endian): report 1 holds the push
//! along X, Y, Z as 16-bit numbers, report 2 the turn about them; newer models put all six
//! into report 1. Report 3 holds one bit per button. Axes: USB HID Usage Tables §4.2, as
//! [`Cap`]. The layout, the ±350 a full push gives and the place of the Fit button are not
//! published by the maker; they are taken from two implementations that work with the
//! devices, Open CASCADE's `WNT_HIDSpaceMouse` and PySpaceMouse's device table.

use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use async_hid::{AsyncHidRead, HidBackend};
use egui::Ui;
use futures_lite::{future::block_on, StreamExt};
use intuicam_geom::DVec3;
use intuicam_view::view3d::{Cap, Orbit};

/// 3Dconnexion, and Logitech for its older devices.
const VENDORS: [u16; 2] = [0x256f, 0x046d];
/// Generic desktop page, multi-axis controller (USB HID Usage Tables §4.1).
const USAGE: (u16, u16) = (0x01, 0x08);
/// What a full push or turn reports.
const FULL: f64 = 350.0;
/// Share of it that counts as at rest: our own choice, so that a hand lying on the cap does
/// not move the view.
const AT_REST: f64 = 0.03;
/// Wait between looks for a device.
const LOOK_AGAIN: Duration = Duration::from_secs(3);
/// The longest step of the view (s), when a frame took long.
const MAX_STEP_S: f32 = 0.1;

/// Whether there is a device.
#[derive(Debug, Clone, Default, PartialEq)]
enum Link {
    #[default]
    None,
    /// There is one, but the system does not let the app read it.
    Refused(String),
    Open,
}

/// What the device reported last.
#[derive(Debug, Default)]
struct State {
    link: Link,
    product: u16,
    push: [i16; 3],
    turn: [i16; 3],
    /// Turns come in report 2. A report 1 may then still be long: Windows fills every report
    /// up to the longest.
    split: bool,
    buttons: u32,
    /// The Fit button was pressed since the last frame.
    fit: bool,
    /// The window has the focus: reports ask for a frame.
    focused: bool,
}

fn three(bytes: &[u8]) -> Option<[i16; 3]> {
    let b = bytes.get(..6)?;
    Some([0, 2, 4].map(|i| i16::from_le_bytes([b[i], b[i + 1]])))
}

impl State {
    /// Takes in one report, its number in front. Others, and cut ones, change nothing.
    fn report(&mut self, bytes: &[u8]) {
        let Some((id, rest)) = bytes.split_first() else {
            return;
        };
        match id {
            1 => {
                self.push = three(rest).unwrap_or(self.push);
                if !self.split {
                    self.turn = rest.get(6..).and_then(three).unwrap_or(self.turn);
                }
            }
            2 => {
                if let Some(turn) = three(rest) {
                    self.turn = turn;
                    self.split = true;
                }
            }
            3 => {
                let bits = rest
                    .iter()
                    .take(4)
                    .rev()
                    .fold(0, |n, b| n << 8 | u32::from(*b));
                let fit = 1
                    << match self.product {
                        0xc625 => 14, // SpacePilot
                        0xc627 => 10, // SpaceExplorer
                        _ => 1,
                    };
                self.fit |= bits & !self.buttons & fit != 0;
                self.buttons = bits;
            }
            _ => {}
        }
    }

    /// The cap, with fine control near its rest.
    fn cap(&self) -> Cap {
        let axis = |raw: i16| {
            let v = f64::from(raw) / FULL;
            let share = ((v.abs() - AT_REST) / (1.0 - AT_REST)).clamp(0.0, 1.0);
            share * share * v.signum()
        };
        Cap {
            push: DVec3::from_array(self.push.map(axis)),
            turn: DVec3::from_array(self.turn.map(axis)),
        }
    }
}

/// The SpaceMouse, and what it does at this frame.
#[derive(Default)]
pub struct SpaceMouse {
    state: Arc<Mutex<State>>,
    cap: Cap,
    fit: bool,
}

impl SpaceMouse {
    /// Looks for a device and reads it from now on; one plugged in later is found too.
    pub fn listen(&self, ctx: &egui::Context) {
        let (state, ctx) = (Arc::downgrade(&self.state), ctx.clone());
        std::thread::spawn(move || {
            while state.strong_count() > 0 {
                let link = match block_on(read(&state, &ctx)) {
                    Ok(()) => Link::None,
                    Err(why) => Link::Refused(why),
                };
                set_link(&state, &ctx, link, 0);
                std::thread::sleep(LOOK_AGAIN);
            }
        });
    }

    /// Once a frame, before the views: takes what the device does now.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        let mut state = self.state.lock().unwrap();
        state.focused = focused;
        // a press meant for another window, or while no 3D view shows, is not kept
        self.fit = std::mem::take(&mut state.fit) && focused;
        self.cap = if focused { state.cap() } else { Cap::default() };
    }

    /// Moves the view that shows; its Fit button brings back `home`.
    pub fn steer(&self, ctx: &egui::Context, orbit: &mut Orbit, home: Orbit) {
        if self.fit {
            *orbit = home;
        }
        if self.cap != Cap::default() {
            let dt = ctx.input(|i| i.stable_dt).min(MAX_STEP_S);
            orbit.follow(&self.cap, f64::from(dt));
            // a cap held still sends nothing new
            ctx.request_repaint();
        }
    }

    /// Says that there is a device, and why it does nothing where the system keeps it.
    pub fn note(&self, ui: &mut Ui) {
        let link = self.state.lock().unwrap().link.clone();
        match link {
            Link::None => {}
            Link::Open => {
                ui.label("SpaceMouse").on_hover_text(
                    "Push and turn its cap to move the 3D view. Its Fit button (the right one \
                     of two) shows everything again.",
                );
            }
            Link::Refused(why) => {
                let linux = if cfg!(target_os = "linux") {
                    "\nLinux needs a rule for it: see docs/spacemouse.md."
                } else {
                    ""
                };
                ui.weak("SpaceMouse: no access").on_hover_text(format!(
                    "The system does not let IntuiCAM read it: {why}{linux}"
                ));
            }
        }
    }
}

/// Notes `link`, with the cap at rest, and shows it.
fn set_link(state: &Weak<Mutex<State>>, ctx: &egui::Context, link: Link, product: u16) {
    let Some(state) = state.upgrade() else {
        return;
    };
    let mut state = state.lock().unwrap();
    if state.link != link {
        *state = State {
            link,
            product,
            focused: state.focused,
            ..State::default()
        };
        ctx.request_repaint();
    }
}

/// Reads the first device there is until it is gone.
///
/// # Errors
///
/// Why the system does not let the app read it.
async fn read(state: &Weak<Mutex<State>>, ctx: &egui::Context) -> Result<(), String> {
    let hid = HidBackend::default();
    // a system without any HID device answers with an error
    let Ok(mut devices) = hid.enumerate().await else {
        return Ok(());
    };
    let wanted = |d: &async_hid::Device| {
        VENDORS.contains(&d.vendor_id) && (d.usage_page, d.usage_id) == USAGE
    };
    let Some(device) = devices.find(wanted).await else {
        return Ok(());
    };
    let mut reader = device.open_readable().await.map_err(|e| e.to_string())?;
    set_link(state, ctx, Link::Open, device.product_id);
    let mut report = [0; 64];
    while let Ok(n) = reader.read_input_report(&mut report).await {
        let Some(state) = state.upgrade() else {
            break;
        };
        let mut state = state.lock().unwrap();
        state.report(&report[..n.min(report.len())]);
        if state.focused {
            ctx.request_repaint();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(id: u8, values: &[i16]) -> Vec<u8> {
        let bytes = values.iter().flat_map(|v| v.to_le_bytes());
        std::iter::once(id).chain(bytes).collect()
    }

    // Reference: PySpaceMouse 2.2.0, `devices.toml` (known working implementation): the
    // SpaceNavigator has x, y, z at bytes 1–2, 3–4, 5–6 of channel 1 and the turns at the
    // same bytes of channel 2, the SpaceMouse Enterprise all six at bytes 1–12 of channel 1,
    // 350 at full scale. Open CASCADE 7.8 `WNT_HIDSpaceMouse` reads both the same way.
    #[test]
    fn both_kinds_of_reports_are_read() {
        let mut old = State::default();
        old.report(&report(1, &[350, 0, -350]));
        old.report(&report(2, &[0, -350, 350]));
        let mut new = State::default();
        new.report(&report(1, &[350, 0, -350, 0, -350, 350]));
        let expected = Cap {
            push: DVec3::new(1.0, 0.0, -1.0),
            turn: DVec3::new(0.0, -1.0, 1.0),
        };
        assert_eq!(old.cap(), expected);
        assert_eq!(new.cap(), expected);

        // a report 1 filled up with zeros leaves the turn of report 2
        old.report(&report(1, &[0, 0, 0, 0, 0, 0]));
        assert_eq!(old.cap().turn, expected.turn);
        assert_eq!(old.cap().push, DVec3::ZERO);
        // cut, empty and unknown reports change nothing
        for bytes in [&[][..], &[1, 9], &[2, 9, 9, 9], &[23, 100, 0, 0, 0, 0, 0]] {
            new.report(bytes);
        }
        assert_eq!(new.cap(), expected);
    }

    // Reference: PySpaceMouse 2.2.0, `devices.toml`: the button that fits the view is byte
    // 1, bit 1 of channel 3 on the SpaceNavigator (its right one) and the Enterprise
    // (`FIT`), and byte 2, bit 2 on the SpaceExplorer; Open CASCADE's key tables agree and
    // give the SpacePilot's as key 14. That it acts once a press is this app's own choice.
    #[test]
    fn the_fit_button_counts_once_a_press() {
        for (product, bytes) in [
            (0xc626, [3, 0b10, 0]),
            (0xc633, [3, 0b10, 0]),
            (0xc627, [3, 0, 0b100]),
            (0xc625, [3, 0, 0b100_0000]),
        ] {
            let mut s = State {
                product,
                ..State::default()
            };
            s.report(&[3, 1, 0]);
            assert!(!s.fit);
            s.report(&bytes);
            assert!(std::mem::take(&mut s.fit), "{product:x}");
            s.report(&bytes);
            assert!(!s.fit);
            s.report(&[3, 0, 0]);
            s.report(&bytes);
            assert!(s.fit);
        }
    }

    // No outside reference: a view moves only while its window has the focus, comes back
    // with the Fit button, and stands still when the cap is let go.
    #[test]
    fn the_view_follows_while_the_window_has_the_focus() {
        let mut mouse = SpaceMouse::default();
        let ctx = egui::Context::default();
        let home = Orbit::default();
        let mut orbit = home;
        let mut frame = |focused, bytes: &[u8]| {
            mouse.state.lock().unwrap().report(bytes);
            let input = egui::RawInput {
                focused,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                mouse.poll(ui.ctx());
                mouse.steer(ui.ctx(), &mut orbit, home);
            });
            output.textures_delta.clear();
            orbit
        };
        let twist = report(2, &[0, 0, 350]);
        assert_eq!(frame(false, &twist), home);
        let turned = frame(true, &twist);
        assert!(turned.yaw < home.yaw && turned.zoom == home.zoom);
        assert_eq!(frame(true, &report(2, &[0, 0, 5])), turned);
        assert_eq!(frame(false, &[3, 2]), turned);
        assert_eq!(frame(true, &[3, 0]), turned);
        assert_eq!(frame(true, &[3, 2]), home);
    }
}
