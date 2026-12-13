//! The Intui look, shared by IntuiCAM and IntuiGUI.
//!
//! One set of colour tokens ([`Theme`]) in a light and a dark variant ([`Themes`]), one
//! font (Roboto 2.138, Apache-2.0), and two densities ([`Density`]): `Desktop` for
//! IntuiCAM's mouse-driven window, `Touch` for IntuiGUI's machine screen. Both apps read
//! the same theme file ([`file`]), so a change there restyles both.
//!
//! The light theme's interface colours are egui's own light style (egui 0.38
//! `Visuals::light()`), which is how IntuiCAM has always looked; the dark theme starts
//! from egui's `Visuals::dark()`. Text colours meet WCAG 2.2 success criterion 1.4.3
//! (4.5:1) on the panels they are drawn on, and the status colours keep their IEC 60073
//! meanings (red emergency, yellow abnormal, green normal, blue mandatory; IEC
//! 60073:2002, clause and table **unverified**, the text could not be checked).
//!
//! Theme file (TOML), every key optional; a key overrides the built-in value:
//!
//! ```toml
//! preference = "light"    # "light", "dark" or "system"
//! font = "roboto"         # "roboto" or "egui" (the app's own fonts)
//! [light.ui]
//! selection = "#90D1FF"
//! [dark.view]
//! background = "#1E2024"
//! ```

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke};
use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
pub mod file;

/// An sRGB colour with alpha, written `#RRGGBB` or `#RRGGBBAA` (unmultiplied alpha) in
/// a theme file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    /// An opaque colour.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b, 255])
    }
    /// An opaque grey.
    #[must_use]
    pub const fn gray(v: u8) -> Self {
        Self([v, v, v, 255])
    }
    /// A colour with unmultiplied alpha.
    #[must_use]
    pub const fn rgb_alpha(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self([r, g, b, a])
    }
    /// The egui colour.
    #[must_use]
    pub fn c(self) -> Color32 {
        let [r, g, b, a] = self.0;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }
    /// Parses `#RRGGBB` or `#RRGGBBAA`.
    ///
    /// # Errors
    /// When the text is not one of those forms.
    pub fn parse(s: &str) -> Result<Self, String> {
        let h = s
            .strip_prefix('#')
            .ok_or_else(|| format!("colour {s:?} must be #RRGGBB or #RRGGBBAA"))?;
        if !(h.len() == 6 || h.len() == 8) || !h.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("colour {s:?} must be #RRGGBB or #RRGGBBAA"));
        }
        let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
        let a = if h.len() == 8 { byte(6) } else { 255 };
        Ok(Self([byte(0), byte(2), byte(4), a]))
    }
}

impl std::fmt::Display for Rgba {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [r, g, b, a] = self.0;
        if a == 255 {
            write!(f, "#{r:02X}{g:02X}{b:02X}")
        } else {
            write!(f, "#{r:02X}{g:02X}{b:02X}{a:02X}")
        }
    }
}

impl Serialize for Rgba {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Fill and text colour of an IEC 60073 status role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Swatch {
    /// Background fill.
    pub fill: Rgba,
    /// Text and symbols on the fill.
    pub text: Rgba,
}

/// Interface colours: panels, controls, text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiColors {
    /// Panels and windows.
    pub page: Rgba,
    /// Cards, text fields and other wells on the page.
    pub surface: Rgba,
    /// Button and checkbox background at rest.
    pub control: Rgba,
    /// Control under the pointer.
    pub control_hover: Rgba,
    /// Control being pressed.
    pub control_active: Rgba,
    /// Separators and outlines.
    pub line: Rgba,
    /// Body text.
    pub ink: Rgba,
    /// Text on controls.
    pub ink_strong: Rgba,
    /// Secondary text: units, hints, captions.
    pub ink_muted: Rgba,
    /// Selected item background.
    pub selection: Rgba,
    /// Selection outline and text cursor.
    pub selection_ink: Rgba,
    /// Links.
    pub link: Rgba,
    /// Warning text (needs attention, not dangerous).
    pub warning: Rgba,
    /// Error and critical text.
    pub error: Rgba,
    /// Success text.
    pub ok: Rgba,
}

/// IEC 60073 status roles, for banners and buttons that carry a meaning.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusColors {
    /// Hazardous state, act now (IEC 60073 red).
    pub emergency: Swatch,
    /// Needs attention soon (IEC 60073 yellow).
    pub abnormal: Swatch,
    /// Safe, as expected (IEC 60073 green).
    pub normal: Swatch,
    /// The operator has to do this (IEC 60073 blue).
    pub mandatory: Swatch,
    /// No specific meaning (IEC 60073 white / grey).
    pub neutral: Swatch,
}

/// Colours of the drawings: the lathe section, the 3D part and toolpaths.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewColors {
    /// Background of the 2D lathe view.
    pub background: Rgba,
    /// Background of the 3D view.
    pub background_3d: Rgba,
    /// The raw bar before any cut.
    pub raw_stock: Rgba,
    /// Material left after the shown operation.
    pub stock: Rgba,
    /// The 3D part's base colour.
    pub part: Rgba,
    /// The finished section's outline.
    pub section: Rgba,
    /// The spindle axis.
    pub axis: Rgba,
    /// The spindle axis in the 3D view.
    pub spindle_axis: Rgba,
    /// Chuck outline.
    pub chuck_line: Rgba,
    /// Chuck fill.
    pub chuck_fill: Rgba,
    /// Chuck jaws.
    pub jaw: Rgba,
    /// Clamped length and chuck face.
    pub grip: Rgba,
    /// Stock outline rings in 3D.
    pub stock_ring: Rgba,
    /// Rapid moves (G00).
    pub rapid: Rgba,
    /// Cutting moves (G01-G03).
    pub feed: Rgba,
    /// Tool holder outline.
    pub holder: Rgba,
    /// Insert outline.
    pub insert: Rgba,
    /// Caption drawn on the view.
    pub caption: Rgba,
    /// Hint drawn on the view.
    pub hint: Rgba,
    /// The picked face or edge.
    pub picked: Rgba,
    /// The face or edge under the pointer.
    pub hovered: Rgba,
    /// A threaded face.
    pub threaded: Rgba,
    /// A chamfered edge.
    pub chamfered: Rgba,
    /// A rounded edge.
    pub rounded: Rgba,
    /// A broken (deburred) edge.
    pub broken: Rgba,
}

/// Shapes of controls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shapes {
    /// Corner radius of buttons, fields and cards, points.
    pub corner_radius: u8,
    /// Corner radius of windows and menus, points.
    pub window_radius: u8,
}

/// One complete theme: a light or a dark variant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// Interface colours.
    pub ui: UiColors,
    /// IEC 60073 status roles.
    pub status: StatusColors,
    /// Drawing colours.
    pub view: ViewColors,
    /// Corner radii.
    pub shape: Shapes,
}

const fn sw(fill: Rgba, text: Rgba) -> Swatch {
    Swatch { fill, text }
}

/// Text on light fills (Material "grey 900"-like near-black).
const INK_ON_LIGHT: Rgba = Rgba::rgb(0x1A, 0x1C, 0x1E);

impl Theme {
    /// The light theme: egui 0.38 `Visuals::light()` for the interface (IntuiCAM's look).
    #[must_use]
    pub fn light() -> Self {
        Self {
            ui: UiColors {
                page: Rgba::gray(248),
                surface: Rgba::gray(255),
                control: Rgba::gray(230),
                control_hover: Rgba::gray(220),
                control_active: Rgba::gray(165),
                line: Rgba::gray(190),
                ink: Rgba::gray(80),
                ink_strong: Rgba::gray(60),
                ink_muted: Rgba::gray(110),
                selection: Rgba::rgb(144, 209, 255),
                selection_ink: Rgba::rgb(0, 83, 125),
                link: Rgba::rgb(0, 110, 190),
                warning: Rgba::rgb(185, 65, 0),
                error: Rgba::rgb(200, 30, 30),
                ok: Rgba::rgb(30, 125, 50),
            },
            status: StatusColors {
                emergency: sw(Rgba::rgb(0xC6, 0x28, 0x28), Rgba::gray(255)),
                abnormal: sw(Rgba::rgb(0xFF, 0xC1, 0x07), INK_ON_LIGHT),
                normal: sw(Rgba::rgb(0x2E, 0x7D, 0x32), Rgba::gray(255)),
                mandatory: sw(Rgba::rgb(0x15, 0x65, 0xC0), Rgba::gray(255)),
                neutral: sw(Rgba::gray(230), Rgba::gray(60)),
            },
            view: ViewColors {
                background: Rgba::rgb(248, 249, 251),
                background_3d: Rgba::rgb(236, 239, 243),
                raw_stock: Rgba::rgb(226, 230, 236),
                stock: Rgba::rgb(150, 170, 196),
                part: Rgba::rgb(160, 185, 220),
                section: Rgba::rgb(30, 40, 60),
                axis: Rgba::gray(120),
                spindle_axis: Rgba::rgb(200, 40, 40),
                chuck_line: Rgba::gray(85),
                chuck_fill: Rgba::rgb_alpha(120, 125, 134, 155),
                jaw: Rgba::gray(145),
                grip: Rgba::rgb(200, 120, 0),
                stock_ring: Rgba::rgb_alpha(90, 90, 90, 160),
                rapid: Rgba::rgb(220, 60, 60),
                feed: Rgba::rgb(20, 110, 220),
                holder: Rgba::rgb(95, 105, 120),
                insert: Rgba::rgb(230, 140, 20),
                caption: Rgba::gray(40),
                hint: Rgba::gray(110),
                picked: Rgba::rgb(40, 110, 230),
                hovered: Rgba::rgb(120, 175, 245),
                threaded: Rgba::rgb(235, 150, 40),
                chamfered: Rgba::rgb(20, 150, 70),
                rounded: Rgba::rgb(150, 60, 190),
                broken: Rgba::rgb(70, 80, 100),
            },
            shape: Shapes {
                corner_radius: 6,
                window_radius: 6,
            },
        }
    }

    /// The dark theme: egui 0.38 `Visuals::dark()` for the interface, drawings and
    /// status colours lifted so they read on a dark page.
    #[must_use]
    pub fn dark() -> Self {
        Self {
            ui: UiColors {
                page: Rgba::gray(27),
                surface: Rgba::gray(10),
                control: Rgba::gray(60),
                control_hover: Rgba::gray(70),
                control_active: Rgba::gray(55),
                line: Rgba::gray(60),
                ink: Rgba::gray(170),
                ink_strong: Rgba::gray(215),
                ink_muted: Rgba::gray(140),
                selection: Rgba::rgb(0, 92, 128),
                selection_ink: Rgba::rgb(192, 222, 255),
                link: Rgba::rgb(90, 170, 255),
                warning: Rgba::rgb(255, 150, 60),
                error: Rgba::rgb(255, 110, 100),
                ok: Rgba::rgb(110, 200, 120),
            },
            status: StatusColors {
                emergency: sw(Rgba::rgb(0xC6, 0x28, 0x28), Rgba::gray(255)),
                abnormal: sw(Rgba::rgb(0xFF, 0xC1, 0x07), INK_ON_LIGHT),
                normal: sw(Rgba::rgb(0x2E, 0x7D, 0x32), Rgba::gray(255)),
                mandatory: sw(Rgba::rgb(0x15, 0x65, 0xC0), Rgba::gray(255)),
                neutral: sw(Rgba::gray(60), Rgba::gray(215)),
            },
            view: ViewColors {
                background: Rgba::rgb(30, 32, 36),
                background_3d: Rgba::rgb(36, 39, 44),
                raw_stock: Rgba::rgb(58, 63, 72),
                stock: Rgba::rgb(95, 118, 150),
                part: Rgba::rgb(160, 185, 220),
                section: Rgba::rgb(205, 215, 230),
                axis: Rgba::gray(140),
                spindle_axis: Rgba::rgb(255, 100, 100),
                chuck_line: Rgba::gray(170),
                chuck_fill: Rgba::rgb_alpha(120, 125, 134, 155),
                jaw: Rgba::gray(100),
                grip: Rgba::rgb(230, 150, 30),
                stock_ring: Rgba::rgb_alpha(200, 200, 200, 160),
                rapid: Rgba::rgb(255, 100, 100),
                feed: Rgba::rgb(80, 160, 255),
                holder: Rgba::rgb(160, 170, 185),
                insert: Rgba::rgb(245, 160, 40),
                caption: Rgba::gray(220),
                hint: Rgba::gray(150),
                picked: Rgba::rgb(70, 140, 255),
                hovered: Rgba::rgb(120, 175, 245),
                threaded: Rgba::rgb(235, 150, 40),
                chamfered: Rgba::rgb(40, 180, 90),
                rounded: Rgba::rgb(180, 100, 220),
                broken: Rgba::rgb(150, 160, 180),
            },
            shape: Shapes {
                corner_radius: 6,
                window_radius: 6,
            },
        }
    }

    /// The egui visuals for this theme.
    #[must_use]
    pub fn visuals(&self, dark: bool) -> egui::Visuals {
        let u = &self.ui;
        let mut v = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let r = CornerRadius::same(self.shape.corner_radius);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = u.page.c();
        w.noninteractive.weak_bg_fill = u.page.c();
        w.noninteractive.bg_stroke.color = u.line.c();
        w.noninteractive.fg_stroke.color = u.ink.c();
        w.inactive.bg_fill = u.control.c();
        w.inactive.weak_bg_fill = u.control.c();
        w.inactive.fg_stroke.color = u.ink_strong.c();
        w.hovered.bg_fill = u.control_hover.c();
        w.hovered.weak_bg_fill = u.control_hover.c();
        w.active.bg_fill = u.control_active.c();
        w.active.weak_bg_fill = u.control_active.c();
        w.open.bg_fill = u.control_hover.c();
        w.open.weak_bg_fill = u.control_hover.c();
        for s in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            s.corner_radius = r;
        }
        v.selection.bg_fill = u.selection.c();
        v.selection.stroke = Stroke::new(1.0, u.selection_ink.c());
        v.text_cursor.stroke.color = u.selection_ink.c();
        v.hyperlink_color = u.link.c();
        v.extreme_bg_color = u.surface.c();
        v.panel_fill = u.page.c();
        v.window_fill = u.page.c();
        v.window_stroke.color = u.line.c();
        v.warn_fg_color = u.warning.c();
        v.error_fg_color = u.error.c();
        v.window_corner_radius = CornerRadius::same(self.shape.window_radius);
        v.menu_corner_radius = CornerRadius::same(self.shape.window_radius);
        v
    }
}

/// Which variant to show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preference {
    /// Always light (the default: a bright shop floor, and IntuiCAM's look).
    #[default]
    Light,
    /// Always dark.
    Dark,
    /// Follow the operating system.
    System,
}

impl Preference {
    /// All choices, in the order a selector shows them.
    pub const ALL: [Preference; 3] = [Preference::Light, Preference::Dark, Preference::System];

    /// The word shown in a selector.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Preference::Light => "Light",
            Preference::Dark => "Dark",
            Preference::System => "Like the system",
        }
    }

    fn egui(self) -> egui::ThemePreference {
        match self {
            Preference::Light => egui::ThemePreference::Light,
            Preference::Dark => egui::ThemePreference::Dark,
            Preference::System => egui::ThemePreference::System,
        }
    }
}

/// Which typeface the interface uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Font {
    /// Roboto 2.138 (Apache-2.0), shipped with this crate.
    #[default]
    Roboto,
    /// The fonts the app had before the theme was installed (egui's own where enabled).
    Egui,
}

/// Everything a theme file sets: both variants, which one to show, and the font.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Themes {
    /// Which variant to show.
    pub preference: Preference,
    /// The typeface.
    pub font: Font,
    /// The light variant.
    pub light: Theme,
    /// The dark variant.
    pub dark: Theme,
}

impl Default for Themes {
    fn default() -> Self {
        Self {
            preference: Preference::default(),
            font: Font::default(),
            light: Theme::light(),
            dark: Theme::dark(),
        }
    }
}

/// A theme file that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeError(pub String);

impl std::fmt::Display for ThemeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ThemeError {}

fn merge(base: &mut toml::Table, over: toml::Table, path: &str) -> Result<(), ThemeError> {
    for (k, v) in over {
        let here = if path.is_empty() {
            k.clone()
        } else {
            format!("{path}.{k}")
        };
        match (base.get_mut(&k), v) {
            (None, _) => return Err(ThemeError(format!("unknown key `{here}`"))),
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o, &here)?,
            (Some(toml::Value::Table(_)), _) => {
                return Err(ThemeError(format!("`{here}` must be a table")));
            }
            (Some(slot), v) => *slot = v,
        }
    }
    Ok(())
}

impl Themes {
    /// The built-in themes with a theme file's keys laid over them. Every key in the
    /// file is optional; an unknown key or a bad colour is an error naming the key.
    ///
    /// # Errors
    /// On TOML syntax errors, unknown keys and values of the wrong form.
    pub fn from_toml(text: &str) -> Result<Self, ThemeError> {
        let over: toml::Table = text.parse().map_err(|e| ThemeError(format!("{e}")))?;
        let mut base = toml::Table::try_from(Self::default())
            .map_err(|e| ThemeError(format!("built-in theme: {e}")))?;
        merge(&mut base, over, "")?;
        base.try_into()
            .map_err(|e: toml::de::Error| ThemeError(e.to_string()))
    }

    /// The whole theme as TOML: a complete file to start editing from.
    #[must_use]
    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    /// The variant for an egui theme.
    #[must_use]
    pub fn get(&self, t: egui::Theme) -> &Theme {
        match t {
            egui::Theme::Light => &self.light,
            egui::Theme::Dark => &self.dark,
        }
    }
}

/// How much room controls take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    /// Mouse and keyboard (IntuiCAM): egui's own sizes and type scale.
    Desktop,
    /// Touch screen on a machine (IntuiGUI): 48 pt targets, 20 pt body text.
    Touch,
}

/// Smallest touch target, logical points. Platform guidance: Material Design 48 dp,
/// Apple HIG 44 pt; the larger one.
pub const TOUCH_MIN: f32 = 48.0;
/// Height of a button that starts or changes machine motion.
pub const TOUCH_MOTION: f32 = 64.0;

/// Spacing scale for the touch density, logical points.
pub mod space {
    /// Inside a control.
    pub const S: f32 = 8.0;
    /// Between controls.
    pub const M: f32 = 16.0;
    /// Between areas.
    pub const L: f32 = 24.0;
}

/// The font family of the medium (heavier) weight, for titles and readouts.
#[must_use]
pub fn medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

/// Type scale of the touch density, logical points.
pub mod text {
    use super::{medium, FontFamily, FontId};

    /// Units, secondary labels.
    #[must_use]
    pub fn small() -> FontId {
        FontId::new(16.0, FontFamily::Proportional)
    }
    /// Body and button text.
    #[must_use]
    pub fn body() -> FontId {
        FontId::new(20.0, FontFamily::Proportional)
    }
    /// The machine state and page titles.
    #[must_use]
    pub fn title() -> FontId {
        FontId::new(28.0, medium())
    }
    /// Position readout (Roboto's figures are tabular, so digits do not jump).
    #[must_use]
    pub fn readout() -> FontId {
        FontId::new(48.0, medium())
    }
}

/// The app's fonts with Roboto put first. `base` is what the app had (for IntuiCAM
/// egui's bundled fonts, kept as fallbacks for symbols Roboto lacks; for IntuiGUI
/// nothing). A family with no font left gets Roboto too.
#[must_use]
pub fn fonts(base: FontDefinitions, font: Font) -> FontDefinitions {
    let mut f = base;
    f.font_data.insert(
        "roboto".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Roboto-Regular.ttf"
        ))),
    );
    f.font_data.insert(
        "roboto-medium".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Roboto-Medium.ttf"
        ))),
    );
    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
        let list = f.families.entry(fam.clone()).or_default();
        if font == Font::Roboto && fam == FontFamily::Proportional {
            list.insert(0, "roboto".into());
        } else if list.is_empty() {
            list.push("roboto".into());
        }
    }
    let regular = f.families[&FontFamily::Proportional].clone();
    let mut med = if font == Font::Roboto {
        vec!["roboto-medium".to_owned()]
    } else {
        Vec::new()
    };
    med.extend(regular);
    f.families.insert(medium(), med);
    f
}

#[derive(Clone)]
struct Installed(Arc<Themes>);

fn key() -> egui::Id {
    egui::Id::unique("intuicam-theme")
}

/// Installs fonts, both variants' styles and the preference on a context. `base_fonts`
/// is the app's own font set ([`fonts`]).
pub fn install(
    ctx: &egui::Context,
    themes: &Themes,
    density: Density,
    base_fonts: FontDefinitions,
) {
    ctx.set_fonts(fonts(base_fonts, themes.font));
    apply(ctx, themes, density);
}

/// Applies a (re-read) theme without touching the fonts.
pub fn apply(ctx: &egui::Context, themes: &Themes, density: Density) {
    for t in [egui::Theme::Light, egui::Theme::Dark] {
        let theme = themes.get(t);
        let mut style = (*ctx.style_of(t)).clone();
        style.visuals = theme.visuals(t == egui::Theme::Dark);
        if density == Density::Touch {
            style.spacing.interact_size.y = TOUCH_MIN;
            style.spacing.button_padding = egui::vec2(space::M, space::S);
            style.spacing.item_spacing = egui::vec2(space::S, space::S);
            // fields and buttons sit on cards (`surface`): give them an edge and the
            // page colour, so they stand out from the card
            style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, theme.ui.line.c());
            style.visuals.extreme_bg_color = theme.ui.page.c();
            style
                .text_styles
                .insert(egui::TextStyle::Body, text::body());
            style
                .text_styles
                .insert(egui::TextStyle::Button, text::body());
            style
                .text_styles
                .insert(egui::TextStyle::Small, text::small());
            style
                .text_styles
                .insert(egui::TextStyle::Heading, text::title());
            style
                .text_styles
                .insert(egui::TextStyle::Monospace, FontId::monospace(20.0));
        }
        ctx.set_style_of(t, style);
    }
    // with "system" and no answer from the OS, stay light
    ctx.options_mut(|o| o.fallback_theme = egui::Theme::Light);
    ctx.set_theme(themes.preference.egui());
    ctx.data_mut(|d| d.insert_temp(key(), Installed(Arc::new(themes.clone()))));
}

/// The installed themes (the built-ins if none were installed).
#[must_use]
pub fn themes(ctx: &egui::Context) -> Arc<Themes> {
    ctx.data(|d| d.get_temp::<Installed>(key()))
        .map_or_else(|| Arc::new(Themes::default()), |i| i.0)
}

/// The variant showing now.
#[must_use]
pub fn current(ctx: &egui::Context) -> Theme {
    themes(ctx).get(ctx.theme()).clone()
}

/// Changes the preference on the context (and in the stored themes).
pub fn set_preference(ctx: &egui::Context, p: Preference) {
    let mut t = (*themes(ctx)).clone();
    t.preference = p;
    ctx.set_theme(p.egui());
    ctx.data_mut(|d| d.insert_temp(key(), Installed(Arc::new(t))));
}

/// A row of words to pick light, dark or system. Returns the new choice when the user
/// changed it (the context already shows it; the app may save it with
/// [`file::save_preference`]).
pub fn preference_selector(ui: &mut egui::Ui) -> Option<Preference> {
    let now = themes(ui.ctx()).preference;
    let mut picked = None;
    for p in Preference::ALL {
        if ui.selectable_label(now == p, p.label()).clicked() && now != p {
            picked = Some(p);
        }
    }
    if let Some(p) = picked {
        set_preference(ui.ctx(), p);
    }
    picked
}

/// WCAG 2.2 relative luminance of an sRGB colour ("relative luminance" in the WCAG 2.2
/// glossary, with the sRGB linearisation of IEC 61966-2-1). Alpha is ignored.
#[must_use]
pub fn relative_luminance(c: Rgba) -> f64 {
    let lin = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b, _] = c.0;
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// WCAG 2.2 contrast ratio ("contrast ratio" in the WCAG 2.2 glossary).
#[must_use]
pub fn contrast(a: Rgba, b: Rgba) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}
