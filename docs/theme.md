# Theme

IntuiCAM and IntuiGUI share one look, from the crate `intuicam-theme`: colour tokens in a
light and a dark variant, one font (Roboto 2.138, Apache-2.0), and two densities
(`Desktop` for IntuiCAM, `Touch` for IntuiGUI's machine screen).

- **Light** is egui 0.38's own light style, IntuiCAM's look from the start. Only the link
  colour and the success text are darker, to meet WCAG 2.2 success criterion 1.4.3 (4.5:1).
- **Dark** starts from egui 0.38's dark style; the drawings get lighter lines.
- **Status colours** (banners, buttons that carry a meaning) keep their IEC 60073
  meanings in both variants: red emergency, yellow abnormal, green normal, blue mandatory
  (IEC 60073:2002, clause and table **unverified**).

## Changing it

Both apps have a **Theme** choice (Light, Dark, Like the system). The choice is saved in
the theme file, so the other app follows within a second.

The theme file is `$INTUI_THEME` if that is set, otherwise `theme.toml` in the `intui`
folder of the configuration directory (`$XDG_CONFIG_HOME` or `~/.config` on Linux,
`~/Library/Application Support` on macOS, `%APPDATA%` on Windows). Every key is
optional and overrides the built-in value; a misspelt key is reported by name and the
built-in theme stays. Colours are CSS hex, `#RRGGBB` or `#RRGGBBAA` (CSS Color 4 §5.2).

```toml
preference = "dark"      # "light", "dark" or "system"
font = "roboto"          # "roboto", or "egui" for the app's own fonts (restart to apply)

[light.ui]
selection = "#FFD54F"    # selected tab and operation

[dark.view]
background = "#101214"   # lathe view
feed = "#4FC3F7"         # cutting moves
```

All keys with their built-in values: `Themes::default().to_toml()`
(`cargo test -p intuicam-theme` checks that this full file reads back unchanged).

| Table | What it colours |
| --- | --- |
| `ui` | panels (`page`), wells (`surface`), controls, lines, text (`ink`, `ink_strong`, `ink_muted`), selection, links, `warning` / `error` / `ok` text |
| `status` | `emergency`, `abnormal`, `normal`, `mandatory`, `neutral`, each a `fill` and a `text` |
| `view` | the lathe and 3D views: stock, part, chuck, toolpaths (`rapid`, `feed`), tool (`holder`, `insert`), picks |
| `shape` | `corner_radius`, `window_radius` |

## Sharing between the repositories

`intuicam-theme` lives in IntuiCAM's workspace and depends on egui only (no default
features, so it adds no fonts of egui's). IntuiGUI uses it as a git dependency pinned to
a commit, the way IntuiCAM pins solidcore; a theme change lands here first, then IntuiGUI
moves its pin.
