//! Plain data types shared by the API layer, the player and the UI.
//! Deliberately decoupled from rspotify's models.

use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// `spotify:track:…`
    pub uri: String,
    pub name: String,
    pub artists: Vec<Artist>,
    pub album: String,
    pub album_id: Option<String>,
    pub duration_ms: u32,
    /// ~64px cover, for list rows.
    pub art_small: Option<String>,
    /// ~300–640px cover, for the now-playing bar.
    pub art_large: Option<String>,
    pub playable: bool,
}

impl Track {
    pub fn artist_line(&self) -> String {
        self.artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Artist {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArtistSummary {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlbumSummary {
    pub id: String,
    pub name: String,
    pub artists: String,
    pub image_small: Option<String>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistSummary {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub owner_id: String,
    pub collaborative: bool,
    pub public: Option<bool>,
    pub image: Option<String>,
    pub track_count: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchResults {
    pub query: String,
    pub tracks: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub artists: Vec<ArtistSummary>,
    pub playlists: Vec<PlaylistSummary>,
    pub shows: Vec<ShowSummary>,
}

/// A podcast.
#[derive(Debug, Clone, PartialEq)]
pub struct ShowSummary {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub image_small: Option<String>,
    pub image: Option<String>,
}

/// Up-next as Spotify reports it.
#[derive(Debug, Clone, Default)]
pub struct QueueInfo {
    pub current: Option<Track>,
    pub next: Vec<Track>,
}

/// A Spotify Connect device (from the Web API).
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub active: bool,
    pub restricted: bool,
    pub volume: Option<u32>,
    /// This is Nocturne itself.
    pub is_self: bool,
}

/// Public link for a `spotify:<kind>:<id>` URI.
pub fn share_url(uri: &str) -> Option<String> {
    let mut it = uri.split(':');
    match (it.next(), it.next(), it.next()) {
        (Some("spotify"), Some(kind), Some(id)) if !id.is_empty() => {
            Some(format!("https://open.spotify.com/{kind}/{id}"))
        }
        _ => None,
    }
}

/// Shared, cheaply clonable track list.
pub type Tracks = Arc<Vec<Track>>;

pub fn fmt_duration(ms: u32) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn share_urls() {
        assert_eq!(
            super::share_url("spotify:track:4uLU6hMCjMI75M1A2tKUQC").as_deref(),
            Some("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC")
        );
        assert_eq!(
            super::share_url("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M").as_deref(),
            Some("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M")
        );
        assert_eq!(super::share_url("nocturne:liked"), None);
    }
}
