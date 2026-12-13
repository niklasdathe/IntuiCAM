//! The theme file both apps read: `$INTUI_THEME` if set, else `theme.toml` in the
//! `intui` folder of the user's configuration directory (XDG Base Directory
//! Specification 0.8 `$XDG_CONFIG_HOME`, default `~/.config`; `%APPDATA%` on Windows;
//! `~/Library/Application Support` on macOS). A missing file means the built-in themes.
//! The apps poll it ([`Watcher`]), so an edit shows in both within a second.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{apply, Density, Preference, ThemeError, Themes};

/// Where the theme file is (it need not exist).
#[must_use]
pub fn path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("INTUI_THEME").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    config_dir().map(|d| d.join("intui").join("theme.toml"))
}

fn config_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
    }
}

/// Reads a theme file. A missing file gives the built-in themes.
///
/// # Errors
/// When the file exists but cannot be read or parsed.
pub fn load_from(p: &Path) -> Result<Themes, ThemeError> {
    match std::fs::read_to_string(p) {
        Ok(text) => {
            Themes::from_toml(&text).map_err(|e| ThemeError(format!("{}: {e}", p.display())))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Themes::default()),
        Err(e) => Err(ThemeError(format!("{}: {e}", p.display()))),
    }
}

/// Reads the user's theme file ([`path`]).
///
/// # Errors
/// When the file exists but cannot be read or parsed.
pub fn load() -> Result<Themes, ThemeError> {
    path().map_or_else(|| Ok(Themes::default()), |p| load_from(&p))
}

/// Sets `preference = "..."` in a theme file's text, keeping everything else (comments
/// included). The key is replaced where it stands before the first table, else added
/// on top.
#[must_use]
pub fn with_preference(text: &str, p: Preference) -> String {
    let word = match p {
        Preference::Light => "light",
        Preference::Dark => "dark",
        Preference::System => "system",
    };
    let line = format!("preference = \"{word}\"");
    let mut out = Vec::new();
    let mut done = false;
    let mut in_root = true;
    for l in text.lines() {
        let t = l.trim_start();
        if t.starts_with('[') {
            in_root = false;
        }
        let is_key = t
            .strip_prefix("preference")
            .is_some_and(|r| r.trim_start().starts_with('='));
        if in_root && is_key && !done {
            out.push(line.clone());
            done = true;
        } else {
            out.push(l.to_owned());
        }
    }
    if !done {
        out.insert(0, line);
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// Saves a changed preference into the theme file, creating it (and its folder) if
/// needed, so the other app follows.
///
/// # Errors
/// When the file cannot be written.
pub fn save_preference(p: Preference) -> Result<(), ThemeError> {
    let Some(path) = path() else {
        return Err(ThemeError("no configuration folder".into()));
    };
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| ThemeError(format!("{}: {e}", dir.display())))?;
    }
    std::fs::write(&path, with_preference(&old, p))
        .map_err(|e| ThemeError(format!("{}: {e}", path.display())))
}

/// Re-reads the theme file when it changes and applies it.
#[derive(Debug)]
pub struct Watcher {
    path: Option<PathBuf>,
    density: Density,
    stamp: Option<SystemTime>,
    last_check: f64,
    /// The last problem reading the file, for the app to show.
    pub error: Option<ThemeError>,
}

fn stamp(p: Option<&Path>) -> Option<SystemTime> {
    p.and_then(|p| std::fs::metadata(p).ok()?.modified().ok())
}

impl Watcher {
    /// Loads the user's theme file, installs it with the app's own fonts as fallbacks,
    /// and returns a watcher for it.
    pub fn install(
        ctx: &egui::Context,
        density: Density,
        base_fonts: egui::FontDefinitions,
    ) -> Self {
        let path = path();
        let (themes, error) = match path.as_deref().map(load_from) {
            Some(Ok(t)) => (t, None),
            Some(Err(e)) => (Themes::default(), Some(e)),
            None => (Themes::default(), None),
        };
        crate::install(ctx, &themes, density, base_fonts);
        Self {
            stamp: stamp(path.as_deref()),
            path,
            density,
            last_check: 0.0,
            error,
        }
    }

    /// Call once a frame: checks the file's time stamp about once a second and applies
    /// a changed file. Fonts are not reloaded (a font change needs a restart).
    pub fn poll(&mut self, ctx: &egui::Context) {
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        let now = ctx.input(|i| i.time);
        if now - self.last_check < 1.0 {
            return;
        }
        self.last_check = now;
        let s = stamp(self.path.as_deref());
        if s == self.stamp {
            return;
        }
        self.stamp = s;
        if let Some(p) = &self.path {
            match load_from(p) {
                Ok(t) => {
                    apply(ctx, &t, self.density);
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
        ctx.request_repaint();
    }

    /// Saves a preference picked in the app, so the other app follows.
    pub fn save_preference(&mut self, p: Preference) {
        match save_preference(p) {
            Ok(()) => {
                self.stamp = stamp(self.path.as_deref());
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
}
