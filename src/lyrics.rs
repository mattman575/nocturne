//! Lyrics: Spotify's own (time-synced, via the playback session), falling back
//! to LRCLIB (lrclib.net, a free public lyrics database) when Spotify has none.

use anyhow::{Result, anyhow};
use librespot_core::{Session, SpotifyId};
use serde::Deserialize;

use crate::api::model::Track;

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Start time; `None` for unsynced lyrics.
    pub start_ms: Option<u32>,
    pub words: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<Line>,
    pub synced: bool,
    /// e.g. "Musixmatch", "LRCLIB".
    pub provider: String,
    /// Colours Spotify's own app uses for this song's lyrics.
    pub colors: Option<Colors>,
}

/// ARGB colours (`0xAARRGGBB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    pub background: u32,
    /// Upcoming lines.
    pub text: u32,
    /// The current line.
    pub highlight: u32,
}

impl Lyrics {
    /// Index of the line being sung at `pos_ms` (synced lyrics only).
    pub fn current_line(&self, pos_ms: u32) -> Option<usize> {
        if !self.synced {
            return None;
        }
        self.lines
            .iter()
            .rposition(|l| l.start_ms.is_some_and(|s| s <= pos_ms))
    }
}

pub async fn fetch(session: &Session, track: &Track) -> Result<Option<Lyrics>> {
    match spotify(session, &track.uri).await {
        Ok(Some(l)) => return Ok(Some(l)),
        Ok(None) => {}
        Err(e) => tracing::info!("spotify lyrics unavailable: {e:#}"),
    }
    lrclib(track).await
}

async fn spotify(session: &Session, uri: &str) -> Result<Option<Lyrics>> {
    let b62 = uri
        .strip_prefix("spotify:track:")
        .ok_or_else(|| anyhow!("not a track"))?;
    let id = SpotifyId::from_base62(b62).map_err(|e| anyhow!("{e}"))?;
    let full = match librespot_metadata::Lyrics::get(session, &id).await {
        Ok(l) => l,
        // 404 = no lyrics for this track.
        Err(e) if e.to_string().contains("404") || e.to_string().contains("not found") => {
            return Ok(None);
        }
        Err(e) => return Err(anyhow!("{e}")),
    };
    let colors = Colors {
        background: full.colors.background as u32,
        text: full.colors.text as u32,
        highlight: full.colors.highlight_text as u32,
    };
    // All-zero means Spotify sent no colours.
    let colors = (colors.background != 0).then_some(colors);
    let l = full.lyrics;
    let synced = matches!(
        l.sync_type,
        librespot_metadata::lyrics::SyncType::LineSynced
    );
    let lines: Vec<Line> = l
        .lines
        .into_iter()
        .map(|x| Line {
            start_ms: if synced {
                x.start_time_ms.parse().ok()
            } else {
                None
            },
            words: x.words.replace('♪', "").trim().to_string(),
        })
        .collect();
    if lines.iter().all(|l| l.words.is_empty()) {
        return Ok(None);
    }
    Ok(Some(Lyrics {
        lines,
        synced,
        provider: if l.provider_display_name.is_empty() {
            "Spotify".into()
        } else {
            l.provider_display_name
        },
        colors,
    }))
}

#[derive(Deserialize)]
struct LrcLib {
    #[serde(rename = "plainLyrics")]
    plain: Option<String>,
    #[serde(rename = "syncedLyrics")]
    synced: Option<String>,
    #[serde(default)]
    instrumental: bool,
}

async fn lrclib(track: &Track) -> Result<Option<Lyrics>> {
    let artist = track.artists.first().map(|a| a.name.as_str()).unwrap_or("");
    let client = reqwest::Client::builder()
        .user_agent(concat!("nocturne/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(10))
        .build()?;
    let mut query = vec![
        ("track_name", track.name.clone()),
        ("artist_name", artist.to_string()),
        ("album_name", track.album.clone()),
    ];
    if track.duration_ms > 0 && track.duration_ms != u32::MAX {
        query.push(("duration", (track.duration_ms / 1000).to_string()));
    }
    let resp = client
        .get("https://lrclib.net/api/get")
        .query(&query)
        .send()
        .await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let r: LrcLib = resp.error_for_status()?.json().await?;
    if r.instrumental {
        return Ok(Some(Lyrics {
            lines: vec![Line {
                start_ms: None,
                words: "♪ Instrumental ♪".into(),
            }],
            synced: false,
            provider: "LRCLIB".into(),
            colors: None,
        }));
    }
    if let Some(s) = r.synced.filter(|s| !s.trim().is_empty()) {
        let lines = parse_lrc(&s);
        if !lines.is_empty() {
            return Ok(Some(Lyrics {
                lines,
                synced: true,
                provider: "LRCLIB".into(),
                colors: None,
            }));
        }
    }
    Ok(r.plain.filter(|s| !s.trim().is_empty()).map(|p| Lyrics {
        lines: p
            .lines()
            .map(|l| Line {
                start_ms: None,
                words: l.trim().to_string(),
            })
            .collect(),
        synced: false,
        provider: "LRCLIB".into(),
        colors: None,
    }))
}

/// Parse `[mm:ss.xx] words` LRC lines.
pub fn parse_lrc(s: &str) -> Vec<Line> {
    let mut out = Vec::new();
    for raw in s.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else { break };
            let tag = &r[..end];
            rest = r[end + 1..].trim_start();
            let Some((m, sec)) = tag.split_once(':') else {
                continue;
            };
            if let (Ok(m), Ok(sec)) = (m.parse::<u32>(), sec.parse::<f64>()) {
                stamps.push(m * 60_000 + (sec * 1000.0).round() as u32);
            }
        }
        for t in stamps {
            out.push(Line {
                start_ms: Some(t),
                words: rest.to_string(),
            });
        }
    }
    out.sort_by_key(|l| l.start_ms);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_parsing_and_current_line() {
        let l =
            parse_lrc("[00:01.00] one\n[00:03.50]two\n[ar:Someone]\n[00:02.00][00:05.00] chorus");
        let words: Vec<_> = l.iter().map(|l| l.words.as_str()).collect();
        assert_eq!(words, ["one", "chorus", "two", "chorus"]);
        let lyr = Lyrics {
            lines: l,
            synced: true,
            provider: "x".into(),
            colors: None,
        };
        assert_eq!(lyr.current_line(500), None);
        assert_eq!(lyr.current_line(2500), Some(1));
        assert_eq!(lyr.current_line(9000), Some(3));
    }
}
