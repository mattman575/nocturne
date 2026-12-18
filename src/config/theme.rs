//! `theme.toml`: colours, radius, fonts. Hot-reloaded via `notify`.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::Result;
use notify::{RecursiveMode, Watcher};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An sRGB colour written as `"#rrggbb"` in TOML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('#');
        if s.len() != 6 {
            return None;
        }
        let v = u32::from_str_radix(s, 16).ok()?;
        Some(Self((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2))
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgb::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid colour {s:?}")))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    /// Window background colour.
    pub background: Rgb,
    /// Window background opacity (0.0–1.0). Hyprland blurs what's behind.
    pub background_alpha: f32,
    /// Colour of raised surfaces (sidebar, now-playing bar, cards).
    pub surface: Rgb,
    /// Opacity of raised surfaces, layered on top of the background.
    pub surface_alpha: f32,
    /// The single accent colour.
    pub accent: Rgb,
    /// Take the accent from the current album art instead.
    pub accent_from_art: bool,
    /// Primary text.
    pub text: Rgb,
    /// Secondary / muted text.
    pub text_muted: Rgb,
    /// Hairline border colour and opacity.
    pub border: Rgb,
    pub border_alpha: f32,
    /// Corner radius for panels and cards, in points.
    pub corner_radius: f32,
    /// Font family name, resolved through fontconfig (`fc-match`).
    /// Empty = egui's bundled font.
    pub font: String,
    /// Base body font size in points.
    pub font_size: f32,
    /// UI scale factor (1.0 = native).
    pub scale: f32,
    /// Sizes and arrangement (`[layout]` table).
    pub layout: Layout,
    /// Optional now-playing bar buttons (`[bar]`).
    pub bar: super::prefs::BarButtons,
    /// What Home shows (`[home]`).
    pub home: super::prefs::HomeConfig,
    /// Keyboard shortcuts (`[keys]`).
    pub keys: super::prefs::Keymap,
    /// Add-to-playlist picker (`[playlists]`).
    pub playlists: super::prefs::PlaylistPrefs,
}

/// Which page opens at startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StartView {
    #[default]
    Home,
    Search,
    Liked,
    Podcasts,
}

/// Sizes and arrangement of the main window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// Sidebar width in points (also resizable by dragging its edge).
    pub sidebar_width: f32,
    /// Now-playing bar height (also resizable by dragging its top edge).
    pub bar_height: f32,
    /// Height of a song row in lists.
    pub row_height: f32,
    /// Minimum width of album / playlist / podcast cards.
    pub card_width: f32,
    /// Space between the sidebar, content and now-playing bar.
    pub panel_gap: f32,
    /// Show the Album column in song lists.
    pub show_album_column: bool,
    /// Show Podcasts in the sidebar.
    pub show_podcasts: bool,
    /// Lyrics text size multiplier.
    pub lyrics_scale: f32,
    /// Centre lyrics instead of left-aligning them.
    pub lyrics_center: bool,
    /// How long notifications stay on screen, in seconds.
    pub toast_seconds: f32,
    /// Page shown at startup.
    pub start_view: StartView,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sidebar_width: 236.0,
            bar_height: 82.0,
            row_height: 54.0,
            card_width: 158.0,
            panel_gap: 10.0,
            show_album_column: true,
            show_podcasts: true,
            lyrics_scale: 1.0,
            lyrics_center: false,
            toast_seconds: 6.0,
            start_view: StartView::Home,
        }
    }
}

impl Layout {
    pub const SIDEBAR: std::ops::RangeInclusive<f32> = 160.0..=420.0;
    pub const BAR: std::ops::RangeInclusive<f32> = 74.0..=140.0;
    pub const ROW: std::ops::RangeInclusive<f32> = 40.0..=80.0;
    pub const CARD: std::ops::RangeInclusive<f32> = 120.0..=280.0;
    pub const GAP: std::ops::RangeInclusive<f32> = 0.0..=24.0;
    pub const LYRICS: std::ops::RangeInclusive<f32> = 0.6..=1.8;
    pub const TOAST: std::ops::RangeInclusive<f32> = 2.0..=15.0;

    fn clamp(v: f32, r: &std::ops::RangeInclusive<f32>) -> f32 {
        if v.is_finite() {
            v.clamp(*r.start(), *r.end())
        } else {
            *r.start()
        }
    }

    pub fn sanitized(mut self) -> Self {
        self.sidebar_width = Self::clamp(self.sidebar_width, &Self::SIDEBAR);
        self.bar_height = Self::clamp(self.bar_height, &Self::BAR);
        self.row_height = Self::clamp(self.row_height, &Self::ROW);
        self.card_width = Self::clamp(self.card_width, &Self::CARD);
        self.panel_gap = Self::clamp(self.panel_gap, &Self::GAP);
        self.lyrics_scale = Self::clamp(self.lyrics_scale, &Self::LYRICS);
        self.toast_seconds = Self::clamp(self.toast_seconds, &Self::TOAST);
        self
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: Rgb(0x0c, 0x0c, 0x10),
            background_alpha: 0.70,
            surface: Rgb(0xff, 0xff, 0xff),
            surface_alpha: 0.035,
            accent: Rgb(0x7a, 0xa2, 0xf7),
            accent_from_art: false,
            text: Rgb(0xe8, 0xe8, 0xee),
            text_muted: Rgb(0x8a, 0x8a, 0x99),
            border: Rgb(0xff, 0xff, 0xff),
            border_alpha: 0.07,
            corner_radius: 12.0,
            font: "Inter".into(),
            font_size: 14.0,
            scale: 1.0,
            layout: Layout::default(),
            bar: Default::default(),
            home: Default::default(),
            keys: Default::default(),
            playlists: Default::default(),
        }
    }
}

impl Theme {
    /// Load the theme, writing the default file if missing. Parse errors fall
    /// back to defaults (and are returned so the UI can surface them).
    pub fn load(path: &Path) -> (Self, Option<String>) {
        if !path.exists() {
            let _ = std::fs::write(path, DEFAULT_THEME);
        }
        match std::fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Theme>(&text) {
                Ok(t) => (t.sanitized(), None),
                Err(e) => (Self::default(), Some(format!("theme.toml: {e}"))),
            },
            Err(e) => (Self::default(), Some(format!("theme.toml: {e}"))),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let body = toml::to_string_pretty(self)?;
        std::fs::write(
            path,
            format!("# Nocturne theme — edits apply live.\n\n{body}"),
        )?;
        Ok(())
    }

    fn sanitized(mut self) -> Self {
        self.background_alpha = self.background_alpha.clamp(0.0, 1.0);
        self.surface_alpha = self.surface_alpha.clamp(0.0, 1.0);
        self.border_alpha = self.border_alpha.clamp(0.0, 1.0);
        self.corner_radius = self.corner_radius.clamp(0.0, 40.0);
        self.font_size = self.font_size.clamp(8.0, 32.0);
        self.scale = self.scale.clamp(0.5, 3.0);
        self.layout = self.layout.sanitized();
        self.home = self.home.sanitized();
        self.keys = self.keys.sanitized();
        self
    }
}

/// Watches the config directory and signals when `theme.toml` changes.
pub struct ThemeWatcher {
    _watcher: notify::RecommendedWatcher,
    rx: mpsc::Receiver<()>,
}

impl ThemeWatcher {
    /// `on_change` is called from the watcher thread (use it to wake the UI).
    pub fn new(theme_file: PathBuf, on_change: impl Fn() + Send + 'static) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let name = theme_file.file_name().map(|n| n.to_owned());
        let mut watcher =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                let Ok(ev) = res else { return };
                // Editors often save via rename, so match on file name, not path.
                let touches_theme = ev
                    .paths
                    .iter()
                    .any(|p| p.file_name().map(|n| n.to_owned()) == name);
                if touches_theme && (ev.kind.is_modify() || ev.kind.is_create()) {
                    let _ = tx.send(());
                    on_change();
                }
            })?;
        let dir = theme_file.parent().unwrap_or(Path::new("."));
        watcher.watch(dir, RecursiveMode::NonRecursive)?;
        Ok(Self {
            _watcher: watcher,
            rx,
        })
    }

    /// True if the theme changed since the last call (debounced: drains all
    /// pending events).
    pub fn changed(&self) -> bool {
        let mut any = false;
        while self.rx.try_recv().is_ok() {
            any = true;
        }
        if any {
            // Let the editor finish writing.
            std::thread::sleep(Duration::from_millis(30));
            while self.rx.try_recv().is_ok() {}
        }
        any
    }
}

const DEFAULT_THEME: &str = r##"# Nocturne theme — edits apply live.

# Window background; Hyprland blurs whatever shows through.
background = "#0c0c10"
background_alpha = 0.70

# Raised surfaces (sidebar, now-playing bar, cards), layered over the background
surface = "#ffffff"
surface_alpha = 0.035

# One accent colour
accent = "#7aa2f7"
# Use the dominant colour of the current album art as the accent
accent_from_art = false

text = "#e8e8ee"
text_muted = "#8a8a99"

# 1px hairline borders
border = "#ffffff"
border_alpha = 0.07

corner_radius = 12.0

# Any font fontconfig knows ("Inter", "SF Pro Display", "sans-serif", ...)
font = "Inter"
font_size = 14.0

# UI scale (1.0 = native)
scale = 1.0

# Sizes and arrangement (all adjustable in Settings → Layout)
[layout]
sidebar_width = 236.0
bar_height = 82.0
row_height = 54.0
card_width = 158.0
panel_gap = 10.0
show_album_column = true
show_podcasts = true
lyrics_scale = 1.0
lyrics_center = false
toast_seconds = 6.0
start_view = "home"   # home, search, liked or podcasts
"##;

#[cfg(test)]
mod tests {
    use super::*;

    /// Theme files from before `[layout]` existed still load, with defaults,
    /// and out-of-range layout values are clamped.
    #[test]
    fn old_files_and_clamping() {
        let t: Theme = toml::from_str("scale = 1.2\nfont = \"Inter\"").unwrap();
        assert_eq!(t.layout, Layout::default());
        let t: Theme =
            toml::from_str("[layout]\nsidebar_width = 9000.0\nrow_height = 1.0").unwrap();
        let l = t.sanitized().layout;
        assert_eq!(l.sidebar_width, *Layout::SIDEBAR.end());
        assert_eq!(l.row_height, *Layout::ROW.start());
        assert_eq!(l.bar_height, Layout::default().bar_height);
    }

    /// Autosave relies on a saved theme reading back identical (so the file
    /// watcher can recognise its own write).
    #[test]
    fn save_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("nocturne-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("theme.toml");
        let t = Theme {
            background_alpha: 0.83,
            corner_radius: 11.0,
            font_size: 14.5,
            scale: 1.15,
            accent: Rgb(12, 200, 99),
            ..Theme::default()
        };
        t.save(&path).unwrap();
        let (back, err) = Theme::load(&path);
        std::fs::remove_dir_all(&dir).ok();
        assert!(err.is_none(), "{err:?}");
        assert_eq!(back, t);
    }
}
