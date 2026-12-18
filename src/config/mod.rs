//! Configuration: paths, `config.toml` (behaviour) and `theme.toml` (looks).

mod prefs;
mod theme;

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

pub use prefs::{Action, BarButtons, HomeConfig, HomeSection, Keymap};
pub use theme::{Layout, Rgb, StartView, Theme, ThemeWatcher};

/// Stable application id. Used as the Wayland `app_id` (Hyprland `class`),
/// the MPRIS bus name suffix and the config/cache directory name.
pub const APP_ID: &str = "nocturne";
pub const APP_NAME: &str = "Nocturne";

/// Resolved on-disk locations.
#[derive(Debug, Clone)]
pub struct Paths {
    /// `~/.config/nocturne`
    pub config_dir: PathBuf,
    /// `~/.cache/nocturne`
    pub cache_dir: PathBuf,
}

impl Paths {
    pub fn resolve() -> Result<Self> {
        let dirs = directories::ProjectDirs::from("", "", APP_ID)
            .context("could not determine home directory")?;
        let paths = Self {
            config_dir: dirs.config_dir().to_path_buf(),
            cache_dir: dirs.cache_dir().to_path_buf(),
        };
        std::fs::create_dir_all(&paths.config_dir)?;
        std::fs::create_dir_all(&paths.cache_dir)?;
        std::fs::create_dir_all(paths.art_dir())?;
        Ok(paths)
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }
    pub fn theme_file(&self) -> PathBuf {
        self.config_dir.join("theme.toml")
    }
    /// librespot credentials + volume live here.
    pub fn librespot_dir(&self) -> PathBuf {
        self.cache_dir.join("librespot")
    }
    /// librespot's audio file cache.
    pub fn audio_dir(&self) -> PathBuf {
        self.cache_dir.join("audio")
    }
    /// Cached OAuth refresh tokens for the Web API.
    pub fn web_token_file(&self) -> PathBuf {
        self.cache_dir.join("web_token.json")
    }
    /// Album art cache.
    pub fn art_dir(&self) -> PathBuf {
        self.cache_dir.join("art")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Bitrate {
    #[serde(rename = "96")]
    Low,
    #[serde(rename = "160")]
    Normal,
    #[serde(rename = "320")]
    #[default]
    High,
}

/// How the volume slider maps to loudness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum VolumeCurve {
    /// Even steps in perceived loudness (gain = slider²). Half-way ≈ half as loud.
    #[default]
    Natural,
    /// Gain = slider position.
    Linear,
    /// librespot's 60 dB logarithmic curve (quiet for most of the slider).
    Steep,
}

impl VolumeCurve {
    pub const ALL: [VolumeCurve; 3] = [
        VolumeCurve::Natural,
        VolumeCurve::Linear,
        VolumeCurve::Steep,
    ];

    /// Gain (0..=1) for a slider position (0..=1).
    pub fn gain(self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.0 {
            return 0.0;
        }
        match self {
            VolumeCurve::Natural => x * x,
            VolumeCurve::Linear => x,
            // exp(ln(1000) * x) / 1000, i.e. 60 dB of range.
            VolumeCurve::Steep => (6.907_755_278_982_137 * x).exp() / 1000.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            VolumeCurve::Natural => "Natural",
            VolumeCurve::Linear => "Linear",
            VolumeCurve::Steep => "Steep (old)",
        }
    }
}

/// `~/.config/nocturne/config.toml`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Optional Spotify developer client ID used for Web API calls
    /// (search, library, playlists). Leave empty to reuse the playback login.
    pub client_id: Option<String>,
    /// Redirect URI registered for `client_id`.
    pub redirect_uri: String,
    /// Streaming quality: "96", "160" or "320".
    pub bitrate: Bitrate,
    /// Volume normalisation.
    pub normalisation: bool,
    /// Audio backend name passed to librespot (`rodio`, `pulseaudio`, …).
    /// Empty = librespot default.
    pub audio_backend: Option<String>,
    /// Max size of the audio file cache in MiB (0 = don't cache audio).
    pub audio_cache_mb: u64,
    /// Device name shown in Spotify.
    pub device_name: String,
    /// Volume slider → loudness mapping.
    pub volume_curve: VolumeCurve,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            client_id: None,
            redirect_uri: "http://127.0.0.1:8898/login".into(),
            bitrate: Bitrate::High,
            normalisation: true,
            audio_backend: None,
            audio_cache_mb: 1024,
            device_name: APP_NAME.into(),
            volume_curve: VolumeCurve::Natural,
        }
    }
}

impl AppConfig {
    /// Load config, writing a commented default file if none exists.
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            std::fs::write(path, DEFAULT_CONFIG)
                .with_context(|| format!("writing {}", path.display()))?;
        }
        let text = std::fs::read_to_string(path)?;
        let mut cfg: AppConfig =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        if cfg
            .client_id
            .as_deref()
            .is_some_and(|s| s.trim().is_empty())
        {
            cfg.client_id = None;
        }
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let body = toml::to_string_pretty(self)?;
        std::fs::write(path, format!("{CONFIG_HEADER}{body}"))
            .with_context(|| format!("writing {}", path.display()))
    }

    /// Fields that only take effect when the player is recreated.
    pub fn needs_restart(&self, other: &Self) -> bool {
        self.bitrate != other.bitrate
            || self.normalisation != other.normalisation
            || self.audio_backend != other.audio_backend
            || self.audio_cache_mb != other.audio_cache_mb
            || self.device_name != other.device_name
    }
}

const CONFIG_HEADER: &str =
    "# Nocturne configuration — edited from Settings; see README.md for keys.\n\n";

const DEFAULT_CONFIG: &str = r#"# Nocturne configuration

# Optional: your own Spotify developer app client ID, used for the Web API
# (search, library, playlists). Leave commented out to reuse the playback
# login. Set it if you start seeing rate-limit (429) errors. See README.md.
# client_id = "0123456789abcdef0123456789abcdef"
# redirect_uri = "http://127.0.0.1:8898/login"

# Streaming quality: "96", "160" or "320"
bitrate = "320"

# Volume normalisation
normalisation = true

# Volume slider curve: "natural", "linear" or "steep"
volume_curve = "natural"

# librespot audio backend ("rodio" default; "pulseaudio" if built with --features pulse)
# audio_backend = "rodio"

# Audio file cache size in MiB (0 disables)
audio_cache_mb = 1024

# Name shown in Spotify Connect device lists
device_name = "Nocturne"
"#;
