//! The shared theme against its references: WCAG 2.2 (contrast), egui 0.38's own light
//! and dark styles (the look IntuiCAM had), IEC 60073 (status hues), CSS Color 4 (hex
//! notation) and TOML 1.0 (the file).

use intuicam_theme::file::with_preference;
use intuicam_theme::{contrast, Preference, Rgba, Theme, Themes};

// Reference: WCAG 2.2 glossary, "contrast ratio": black on white is 21:1 and a colour
// against itself is 1:1 (closed form).
#[test]
fn contrast_formula_matches_wcag_end_points() {
    assert!((contrast(Rgba::gray(0), Rgba::gray(255)) - 21.0).abs() < 1e-9);
    assert!((contrast(Rgba::gray(80), Rgba::gray(80)) - 1.0).abs() < 1e-12);
}

// Reference: WCAG 2.2 success criterion 1.4.3 (contrast minimum): 4.5:1 for text, in
// both variants, for every text colour on every background it is drawn on.
#[test]
fn every_text_colour_meets_wcag_aa_in_both_variants() {
    for (name, t) in [("light", Theme::light()), ("dark", Theme::dark())] {
        let u = &t.ui;
        for (bg, bn) in [(u.page, "page"), (u.surface, "surface")] {
            for (fg, f) in [
                (u.ink, "ink"),
                (u.ink_muted, "ink_muted"),
                (u.warning, "warning"),
                (u.error, "error"),
                (u.ok, "ok"),
                (u.link, "link"),
            ] {
                let c = contrast(fg, bg);
                assert!(c >= 4.5, "{name}: {f} on {bn}: {c:.2}:1");
            }
        }
        for (bg, bn) in [(u.control, "control"), (u.control_hover, "control_hover")] {
            let c = contrast(u.ink_strong, bg);
            assert!(c >= 4.5, "{name}: ink_strong on {bn}: {c:.2}:1");
        }
        let c = contrast(t.view.caption, t.view.background);
        assert!(c >= 4.5, "{name}: view caption {c:.2}:1");
        let s = &t.status;
        for (sw, r) in [
            (s.emergency, "emergency"),
            (s.abnormal, "abnormal"),
            (s.normal, "normal"),
            (s.mandatory, "mandatory"),
            (s.neutral, "neutral"),
        ] {
            let c = contrast(sw.fill, sw.text);
            assert!(c >= 4.5, "{name}: {r}: {c:.2}:1");
        }
    }
}

// Reference: IEC 60073:2002 colour meanings (clause unverified): red, yellow, green and
// blue are told apart by hue, so each role's dominant channel is the named one.
#[test]
fn status_roles_keep_their_iec_60073_hues() {
    for t in [Theme::light(), Theme::dark()] {
        let [r, g, b, _] = t.status.emergency.fill.0;
        assert!(r > g && r > b);
        let [r, g, b, _] = t.status.abnormal.fill.0;
        assert!(r > b && g > b);
        let [r, g, b, _] = t.status.normal.fill.0;
        assert!(g > r && g > b);
        let [r, g, b, _] = t.status.mandatory.fill.0;
        assert!(b > r && b > g);
    }
}

// Reference: egui 0.38 `Visuals::light()` (the known implementation IntuiCAM's look came
// from). The light theme reproduces it; the only change is the link colour, darkened
// from #009BFF (2.9:1 on the page) to meet WCAG 1.4.3.
#[test]
fn light_theme_is_eguis_light_style() {
    let mut ours = Theme::light().visuals(false);
    let egui = egui::Visuals::light();
    assert_ne!(ours.hyperlink_color, egui.hyperlink_color);
    ours.hyperlink_color = egui.hyperlink_color;
    assert_eq!(ours.warn_fg_color, egui::Color32::from_rgb(185, 65, 0));
    ours.warn_fg_color = egui.warn_fg_color;
    ours.error_fg_color = egui.error_fg_color;
    assert_eq!(ours, egui);
}

// Reference: egui 0.38 `Visuals::dark()`: the dark theme keeps its page, selection and
// control fills.
#[test]
fn dark_theme_starts_from_eguis_dark_style() {
    let ours = Theme::dark().visuals(true);
    let egui = egui::Visuals::dark();
    assert!(ours.dark_mode);
    assert_eq!(ours.panel_fill, egui.panel_fill);
    assert_eq!(ours.window_fill, egui.window_fill);
    assert_eq!(ours.selection, egui.selection);
    assert_eq!(ours.extreme_bg_color, egui.extreme_bg_color);
    assert_eq!(ours.widgets.hovered.bg_fill, egui.widgets.hovered.bg_fill);
}

// Reference: CSS Color Module Level 4 §5.2 (hex notation): #RRGGBB, and #RRGGBBAA with
// the alpha as the last pair.
#[test]
fn colours_read_and_write_css_hex() {
    assert_eq!(Rgba::parse("#90D1FF"), Ok(Rgba::rgb(0x90, 0xD1, 0xFF)));
    assert_eq!(
        Rgba::parse("#787D869B"),
        Ok(Rgba::rgb_alpha(120, 125, 134, 155))
    );
    assert_eq!(Rgba::rgb_alpha(120, 125, 134, 155).to_string(), "#787D869B");
    assert_eq!(Rgba::rgb(0, 83, 125).to_string(), "#00537D");
    for bad in ["90D1FF", "#90D1F", "#GGGGGG", "#90D1FF0"] {
        assert!(Rgba::parse(bad).is_err(), "{bad}");
    }
}

// Reference: TOML 1.0 (an empty document is a valid empty table; dotted keys and
// tables name the same nested keys). No outside reference for the override rule
// itself: regression test.
#[test]
fn theme_file_overrides_only_the_keys_it_names() {
    assert_eq!(Themes::from_toml(""), Ok(Themes::default()));
    let t = Themes::from_toml(
        "# my look\npreference = \"dark\"\n[light.ui]\nselection = \"#FFCC00\"\n[dark]\nview.background = \"#000000\"\n",
    )
    .expect("valid file");
    assert_eq!(t.preference, Preference::Dark);
    assert_eq!(t.light.ui.selection, Rgba::rgb(0xFF, 0xCC, 0));
    assert_eq!(t.dark.view.background, Rgba::rgb(0, 0, 0));
    let mut expect = Themes {
        preference: Preference::Dark,
        ..Themes::default()
    };
    expect.light.ui.selection = t.light.ui.selection;
    expect.dark.view.background = t.dark.view.background;
    assert_eq!(t, expect);
}

#[test]
fn theme_file_errors_name_the_key() {
    let e = Themes::from_toml("[light.ui]\nselektion = \"#FFCC00\"\n").expect_err("typo");
    assert!(e.0.contains("light.ui.selektion"), "{e}");
    let e = Themes::from_toml("[light.ui]\nselection = \"yellow\"\n").expect_err("colour");
    assert!(e.0.contains("#RRGGBB"), "{e}");
    let e = Themes::from_toml("preference = \"sepia\"\n").expect_err("preference");
    assert!(e.0.contains("sepia"), "{e}");
}

// A complete file written out reads back to the same themes (round trip).
#[test]
fn full_theme_file_round_trips() {
    let t = Themes::default();
    assert_eq!(Themes::from_toml(&t.to_toml()), Ok(t));
}

#[test]
fn saving_the_preference_keeps_the_rest_of_the_file() {
    let before = "# shop lights are dim\npreference = \"light\"\n[dark.ui]\npreference_note = 1\n";
    let after = with_preference(before, Preference::Dark);
    assert_eq!(
        after,
        "# shop lights are dim\npreference = \"dark\"\n[dark.ui]\npreference_note = 1\n"
    );
    assert_eq!(
        with_preference("[light.ui]\nink = \"#000000\"\n", Preference::System),
        "preference = \"system\"\n[light.ui]\nink = \"#000000\"\n"
    );
    assert_eq!(
        with_preference("", Preference::Light),
        "preference = \"light\"\n"
    );
}

// The installed styles are what the context shows for each egui theme.
#[test]
fn install_sets_both_variants_and_the_preference() {
    let ctx = egui::Context::default();
    let themes = Themes {
        preference: Preference::Dark,
        ..Themes::default()
    };
    intuicam_theme::install(
        &ctx,
        &themes,
        intuicam_theme::Density::Touch,
        egui::FontDefinitions::empty(),
    );
    assert_eq!(ctx.theme(), egui::Theme::Dark);
    assert_eq!(
        ctx.style_of(egui::Theme::Light).visuals.panel_fill,
        egui::Color32::from_gray(248)
    );
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).visuals.panel_fill,
        egui::Color32::from_gray(27)
    );
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).spacing.interact_size.y,
        intuicam_theme::TOUCH_MIN
    );
    assert_eq!(intuicam_theme::current(&ctx), Theme::dark());
    intuicam_theme::set_preference(&ctx, Preference::Light);
    assert_eq!(ctx.theme(), egui::Theme::Light);
    assert_eq!(intuicam_theme::current(&ctx), Theme::light());
}
