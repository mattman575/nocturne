//! User preferences stored in `theme.toml` next to the colours: keyboard
//! shortcuts (`[keys]`), now-playing bar buttons (`[bar]`) and the Home page
//! (`[home]`). All editable from Settings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Everything a keyboard shortcut can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Action {
    PlayPause,
    Next,
    Prev,
    SeekForward,
    SeekBack,
    VolumeUp,
    VolumeDown,
    Mute,
    ToggleShuffle,
    CycleRepeat,
    LikeCurrent,
    Search,
    Back,
    GoHome,
    GoLiked,
    GoPodcasts,
    GoQueue,
    GoLyrics,
    GoSettings,
    AddToPlaylist,
    QuickAdd,
}

impl Action {
    pub const ALL: [Action; 21] = [
        Action::PlayPause,
        Action::Next,
        Action::Prev,
        Action::SeekForward,
        Action::SeekBack,
        Action::VolumeUp,
        Action::VolumeDown,
        Action::Mute,
        Action::ToggleShuffle,
        Action::CycleRepeat,
        Action::LikeCurrent,
        Action::Search,
        Action::Back,
        Action::GoHome,
        Action::GoLiked,
        Action::GoPodcasts,
        Action::GoQueue,
        Action::GoLyrics,
        Action::GoSettings,
        Action::AddToPlaylist,
        Action::QuickAdd,
    ];

    /// Key used in `theme.toml`.
    pub fn id(self) -> &'static str {
        match self {
            Action::PlayPause => "play_pause",
            Action::Next => "next",
            Action::Prev => "previous",
            Action::SeekForward => "seek_forward",
            Action::SeekBack => "seek_back",
            Action::VolumeUp => "volume_up",
            Action::VolumeDown => "volume_down",
            Action::Mute => "mute",
            Action::ToggleShuffle => "shuffle",
            Action::CycleRepeat => "repeat",
            Action::LikeCurrent => "like",
            Action::Search => "search",
            Action::Back => "back",
            Action::GoHome => "go_home",
            Action::GoLiked => "go_liked",
            Action::GoPodcasts => "go_podcasts",
            Action::GoQueue => "go_queue",
            Action::GoLyrics => "go_lyrics",
            Action::GoSettings => "go_settings",
            Action::AddToPlaylist => "add_to_playlist",
            Action::QuickAdd => "quick_add",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::PlayPause => "Play / pause",
            Action::Next => "Next song",
            Action::Prev => "Previous song",
            Action::SeekForward => "Skip forward 10 s",
            Action::SeekBack => "Skip back 10 s",
            Action::VolumeUp => "Volume up",
            Action::VolumeDown => "Volume down",
            Action::Mute => "Mute / unmute",
            Action::ToggleShuffle => "Shuffle",
            Action::CycleRepeat => "Repeat",
            Action::LikeCurrent => "Like the playing song",
            Action::Search => "Search",
            Action::Back => "Go back",
            Action::GoHome => "Go to Home",
            Action::GoLiked => "Go to Liked Songs",
            Action::GoPodcasts => "Go to Podcasts",
            Action::GoQueue => "Show the queue",
            Action::GoLyrics => "Show lyrics",
            Action::GoSettings => "Open Settings",
            Action::AddToPlaylist => "Add the playing song to a playlist…",
            Action::QuickAdd => "Add the playing song to your quick-add playlist",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    /// Default shortcuts. `MouseBack` / `MouseForward` are the side buttons.
    pub fn defaults(self) -> &'static [&'static str] {
        match self {
            Action::PlayPause => &["Space"],
            Action::Next => &["Ctrl+Right"],
            Action::Prev => &["Ctrl+Left"],
            Action::SeekForward => &["Shift+Right"],
            Action::SeekBack => &["Shift+Left"],
            Action::VolumeUp => &["Ctrl+Up"],
            Action::VolumeDown => &["Ctrl+Down"],
            Action::Mute => &["Ctrl+M"],
            Action::ToggleShuffle => &["Ctrl+S"],
            Action::CycleRepeat => &["Ctrl+R"],
            Action::LikeCurrent => &["Alt+Shift+B"],
            Action::Search => &["Slash", "Ctrl+F", "Ctrl+L"],
            Action::Back => &["Backspace", "Alt+Left", "MouseBack"],
            Action::GoHome => &["Alt+Shift+H"],
            Action::GoLiked => &["Alt+Shift+S"],
            Action::GoPodcasts => &["Alt+Shift+P"],
            Action::GoQueue => &["Alt+Shift+Q"],
            Action::GoLyrics => &["Alt+Shift+L"],
            Action::GoSettings => &["Ctrl+Comma"],
            Action::AddToPlaylist => &["Ctrl+P"],
            Action::QuickAdd => &["Ctrl+Shift+P"],
        }
    }
}

/// Action id → shortcuts (e.g. `next = ["Ctrl+Right"]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Keymap(pub BTreeMap<String, Vec<String>>);

impl Default for Keymap {
    fn default() -> Self {
        Self(
            Action::ALL
                .into_iter()
                .map(|a| {
                    (
                        a.id().to_string(),
                        a.defaults().iter().map(|s| s.to_string()).collect(),
                    )
                })
                .collect(),
        )
    }
}

impl Keymap {
    pub fn get(&self, a: Action) -> &[String] {
        self.0.get(a.id()).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn get_mut(&mut self, a: Action) -> &mut Vec<String> {
        self.0.entry(a.id().to_string()).or_default()
    }

    /// Which action (other than `except`) already uses `binding`.
    pub fn owner(&self, binding: &str, except: Option<Action>) -> Option<Action> {
        Action::ALL
            .into_iter()
            .filter(|a| Some(*a) != except)
            .find(|a| self.get(*a).iter().any(|b| b.eq_ignore_ascii_case(binding)))
    }

    /// Add defaults for actions missing from the file; drop unknown ones.
    pub fn sanitized(mut self) -> Self {
        self.0.retain(|k, _| Action::from_id(k).is_some());
        for a in Action::ALL {
            self.0
                .entry(a.id().to_string())
                .or_insert_with(|| a.defaults().iter().map(|s| s.to_string()).collect());
        }
        self
    }
}

/// Optional buttons in the now-playing bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarButtons {
    pub shuffle: bool,
    pub repeat: bool,
    pub like: bool,
    pub lyrics: bool,
    pub queue: bool,
    pub devices: bool,
    /// Volume icon + slider.
    pub volume: bool,
    /// Elapsed / total time next to the seek bar.
    pub times: bool,
    /// "+" add-to-playlist button next to the song title.
    pub add: bool,
}

impl Default for BarButtons {
    fn default() -> Self {
        Self {
            shuffle: true,
            repeat: true,
            like: true,
            lyrics: true,
            queue: true,
            devices: true,
            volume: true,
            times: true,
            add: true,
        }
    }
}

/// Add-to-playlist preferences (`[playlists]`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaylistPrefs {
    /// Playlist id that "quick add" puts songs in with one click.
    pub quick_add: Option<String>,
    /// Recently added-to playlist ids, newest first (shown at the top of the picker).
    pub recent: Vec<String>,
}

impl PlaylistPrefs {
    pub const RECENT: usize = 5;

    pub fn used(&mut self, id: &str) {
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_string());
        self.recent.truncate(Self::RECENT);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeSection {
    Greeting,
    Playlists,
    Podcasts,
    RecentlyPlayed,
    LikedSongs,
}

impl HomeSection {
    pub const ALL: [HomeSection; 5] = [
        HomeSection::Greeting,
        HomeSection::Playlists,
        HomeSection::Podcasts,
        HomeSection::RecentlyPlayed,
        HomeSection::LikedSongs,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HomeSection::Greeting => "Greeting",
            HomeSection::Playlists => "Your playlists",
            HomeSection::Podcasts => "Your podcasts",
            HomeSection::RecentlyPlayed => "Recently played",
            HomeSection::LikedSongs => "Recently liked songs",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomeItem {
    pub section: HomeSection,
    pub show: bool,
}

/// What the Home page shows, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeConfig {
    pub sections: Vec<HomeItem>,
    /// Max cards in card sections (playlists, podcasts).
    pub card_limit: u32,
    /// Max songs in song sections.
    pub song_limit: u32,
}

impl Default for HomeConfig {
    fn default() -> Self {
        let on = |s| HomeItem {
            section: s,
            show: true,
        };
        let off = |s| HomeItem {
            section: s,
            show: false,
        };
        Self {
            sections: vec![
                on(HomeSection::Greeting),
                on(HomeSection::Playlists),
                off(HomeSection::Podcasts),
                on(HomeSection::RecentlyPlayed),
                off(HomeSection::LikedSongs),
            ],
            card_limit: 12,
            song_limit: 30,
        }
    }
}

impl HomeConfig {
    pub const CARDS: std::ops::RangeInclusive<u32> = 2..=60;
    pub const SONGS: std::ops::RangeInclusive<u32> = 5..=100;

    /// One entry per section (first wins), missing ones appended hidden.
    pub fn sanitized(mut self) -> Self {
        let mut seen = Vec::new();
        self.sections.retain(|i| {
            let new = !seen.contains(&i.section);
            seen.push(i.section);
            new
        });
        for s in HomeSection::ALL {
            if !self.sections.iter().any(|i| i.section == s) {
                self.sections.push(HomeItem {
                    section: s,
                    show: false,
                });
            }
        }
        self.card_limit = self
            .card_limit
            .clamp(*Self::CARDS.start(), *Self::CARDS.end());
        self.song_limit = self
            .song_limit
            .clamp(*Self::SONGS.start(), *Self::SONGS.end());
        self
    }

    pub fn shows(&self, s: HomeSection) -> bool {
        self.sections.iter().any(|i| i.section == s && i.show)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_fills_defaults_and_finds_owners() {
        let mut k = Keymap(BTreeMap::new());
        k.0.insert("next".into(), vec!["Ctrl+N".into()]);
        k.0.insert("bogus".into(), vec!["X".into()]);
        let k = k.sanitized();
        assert_eq!(k.get(Action::Next), ["Ctrl+N"]);
        assert_eq!(k.get(Action::PlayPause), ["Space"]);
        assert!(!k.0.contains_key("bogus"));
        assert_eq!(k.owner("ctrl+n", None), Some(Action::Next));
        assert_eq!(k.owner("Ctrl+N", Some(Action::Next)), None);
    }

    #[test]
    fn home_sanitize_dedupes_and_completes() {
        let h = HomeConfig {
            sections: vec![
                HomeItem {
                    section: HomeSection::RecentlyPlayed,
                    show: true,
                },
                HomeItem {
                    section: HomeSection::RecentlyPlayed,
                    show: false,
                },
            ],
            card_limit: 0,
            song_limit: 1000,
        }
        .sanitized();
        assert_eq!(h.sections.len(), HomeSection::ALL.len());
        assert_eq!(h.sections[0].section, HomeSection::RecentlyPlayed);
        assert!(h.shows(HomeSection::RecentlyPlayed));
        assert!(!h.shows(HomeSection::Greeting));
        assert_eq!(h.card_limit, 2);
        assert_eq!(h.song_limit, 100);
    }
}
