//! Spotify Web API (library, playlists, search) via rspotify, with tokens
//! supplied by [`crate::auth::WebTokens`].

pub mod model;

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use rspotify::{
    AuthCodeSpotify, ClientError, Token,
    model::{
        AdditionalType, AlbumId, EpisodeId, FullEpisode, FullTrack, Image, LibraryId, Market,
        PlayableId, PlayableItem, PlaylistId, RepeatState, SearchType, ShowId, SimplifiedAlbum,
        SimplifiedArtist, SimplifiedPlaylist, SimplifiedShow, SimplifiedTrack, TrackId, UserId,
    },
    prelude::*,
};

use crate::auth::WebTokens;
use model::*;

/// Max page sizes allowed by the Web API (search was cut to 10 in Feb 2026).
const PAGE: u32 = 50;
const SEARCH_PAGE: u32 = 10;

#[derive(Clone)]
pub struct WebApi {
    tokens: Arc<WebTokens>,
    client: AuthCodeSpotify,
}

impl WebApi {
    pub fn new(tokens: Arc<WebTokens>) -> Self {
        // Token lifetime is managed by `WebTokens`; stop rspotify from trying
        // (and failing) to refresh on its own, which wipes the token.
        let config = rspotify::Config {
            token_refreshing: false,
            ..Default::default()
        };
        let client = AuthCodeSpotify::from_token_with_config(
            Token::default(),
            rspotify::Credentials::default(),
            rspotify::OAuth::default(),
            config,
        );
        Self { tokens, client }
    }

    pub fn tokens(&self) -> &Arc<WebTokens> {
        &self.tokens
    }

    /// Install a fresh access token into the shared rspotify client.
    async fn ready(&self) -> Result<&AuthCodeSpotify> {
        let access = self.tokens.access_token().await?;
        let mut guard = self
            .client
            .token
            .lock()
            .await
            .map_err(|_| anyhow!("token lock"))?;
        let stale = guard.as_ref().is_none_or(|t| t.access_token != access);
        if stale {
            *guard = Some(Token {
                access_token: access,
                expires_in: chrono::Duration::hours(1),
                // rspotify treats `None` as already expired.
                expires_at: Some(chrono::Utc::now() + chrono::Duration::hours(1)),
                refresh_token: None,
                scopes: HashSet::new(),
            });
        }
        Ok(&self.client)
    }

    /// Run a request, retrying once with a new token on 401.
    async fn call<T, F, Fut>(&self, f: F) -> Result<T>
    where
        F: Fn(AuthCodeSpotify) -> Fut,
        Fut: Future<Output = Result<T, ClientError>>,
    {
        let c = self.ready().await?.clone();
        match f(c).await {
            Err(ClientError::Http(e)) if e.to_string().contains("401") => {
                self.tokens.invalidate().await;
                let c = self.ready().await?.clone();
                f(c).await.map_err(describe)
            }
            r => r.map_err(describe),
        }
    }

    pub async fn display_name(&self) -> Result<String> {
        let me = self.call(|c| async move { c.me().await }).await?;
        Ok(me.display_name.unwrap_or(me.id.to_string()))
    }

    /// Liked songs, delivered page by page through `on_page`.
    pub async fn liked_tracks(
        &self,
        mut on_page: impl FnMut(Vec<Track>, Option<u32>),
    ) -> Result<()> {
        let mut offset = 0;
        loop {
            let page = self
                .call(|c| async move {
                    c.current_user_saved_tracks_manual(
                        Some(Market::FromToken),
                        Some(PAGE),
                        Some(offset),
                    )
                    .await
                })
                .await?;
            let n = page.items.len() as u32;
            on_page(
                page.items
                    .into_iter()
                    .map(|s| full_track(s.track))
                    .collect(),
                Some(page.total),
            );
            offset += n;
            if page.next.is_none() || n == 0 {
                return Ok(());
            }
        }
    }

    pub async fn playlists(&self) -> Result<Vec<PlaylistSummary>> {
        let mut out = Vec::new();
        let mut offset = 0;
        loop {
            let page = self
                .call(|c| async move {
                    c.current_user_playlists_manual(Some(PAGE), Some(offset))
                        .await
                })
                .await?;
            let n = page.items.len() as u32;
            out.extend(page.items.into_iter().map(playlist));
            offset += n;
            if page.next.is_none() || n == 0 {
                return Ok(out);
            }
        }
    }

    pub async fn playlist_tracks(
        &self,
        id: &str,
        mut on_page: impl FnMut(Vec<Track>, Option<u32>),
    ) -> Result<()> {
        let pid = PlaylistId::from_id(id.to_string())?;
        let mut offset = 0;
        loop {
            let pid = pid.clone();
            let page = self
                .call(|c| {
                    let pid = pid.clone();
                    async move {
                        c.playlist_items_manual(
                            pid,
                            None,
                            Some(Market::FromToken),
                            Some(PAGE),
                            Some(offset),
                        )
                        .await
                    }
                })
                .await?;
            let n = page.items.len() as u32;
            let tracks = page
                .items
                .into_iter()
                .filter_map(|it| match it.item {
                    Some(PlayableItem::Track(t)) => Some(full_track(t)),
                    _ => None,
                })
                .collect();
            on_page(tracks, Some(page.total));
            offset += n;
            if page.next.is_none() || n == 0 {
                return Ok(());
            }
        }
    }

    pub async fn album_tracks(&self, album: &AlbumSummary) -> Result<Vec<Track>> {
        let aid = AlbumId::from_id(album.id.clone())?;
        let mut out = Vec::new();
        let mut offset = 0;
        loop {
            let page = self
                .call(|c| {
                    let aid = aid.clone();
                    async move {
                        c.album_track_manual(aid, Some(Market::FromToken), Some(PAGE), Some(offset))
                            .await
                    }
                })
                .await?;
            let n = page.items.len() as u32;
            out.extend(page.items.into_iter().map(|t| simple_track(t, album)));
            offset += n;
            if page.next.is_none() || n == 0 {
                return Ok(out);
            }
        }
    }

    /// Artist page: the artist's most relevant tracks, via search (the
    /// top-tracks endpoint was removed from the Web API).
    pub async fn artist_tracks(&self, name: &str) -> Result<Vec<Track>> {
        let q = format!("artist:\"{}\"", name.replace('"', ""));
        let mut out: Vec<Track> = Vec::new();
        for page in 0..3 {
            let q = q.clone();
            let res = self
                .call(|c| {
                    let q = q.clone();
                    async move {
                        c.search_multiple(
                            &q,
                            [SearchType::Track],
                            Some(Market::FromToken),
                            None,
                            Some(SEARCH_PAGE),
                            Some(page * SEARCH_PAGE),
                        )
                        .await
                    }
                })
                .await?;
            let Some(tracks) = res.tracks else { break };
            let done = tracks.next.is_none();
            out.extend(tracks.items.into_iter().map(full_track));
            if done {
                break;
            }
        }
        out.dedup_by(|a, b| a.uri == b.uri);
        Ok(out)
    }

    pub async fn recently_played(&self) -> Result<Vec<Track>> {
        let page = self
            .call(|c| async move { c.current_user_recently_played(Some(50), None).await })
            .await?;
        let mut seen = HashSet::new();
        Ok(page
            .items
            .into_iter()
            .map(|h| full_track(h.track))
            .filter(|t| seen.insert(t.uri.clone()))
            .collect())
    }

    pub async fn search(&self, query: &str) -> Result<SearchResults> {
        let q = query.to_string();
        let res = self
            .call(|c| {
                let q = q.clone();
                async move {
                    c.search_multiple(
                        &q,
                        [
                            SearchType::Track,
                            SearchType::Album,
                            SearchType::Artist,
                            SearchType::Playlist,
                            SearchType::Show,
                        ],
                        Some(Market::FromToken),
                        None,
                        Some(SEARCH_PAGE),
                        None,
                    )
                    .await
                }
            })
            .await?;
        Ok(SearchResults {
            query: query.to_string(),
            tracks: res
                .tracks
                .map(|p| p.items.into_iter().map(full_track).collect())
                .unwrap_or_default(),
            albums: res
                .albums
                .map(|p| p.items.into_iter().filter_map(album).collect())
                .unwrap_or_default(),
            artists: res
                .artists
                .map(|p| {
                    p.items
                        .into_iter()
                        .map(|a| ArtistSummary {
                            id: a.id.id().to_string(),
                            name: a.name,
                            image: pick_image(&a.images, 300),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            playlists: res
                .playlists
                .map(|p| p.items.into_iter().map(playlist).collect())
                .unwrap_or_default(),
            shows: res
                .shows
                .map(|p| p.items.into_iter().map(show).collect())
                .unwrap_or_default(),
        })
    }
}

impl WebApi {
    /// The current user's Spotify id.
    pub async fn user_id(&self) -> Result<String> {
        let me = self.call(|c| async move { c.me().await }).await?;
        Ok(me.id.id().to_string())
    }

    pub async fn create_playlist(
        &self,
        name: &str,
        description: &str,
        public: bool,
    ) -> Result<PlaylistSummary> {
        let (name, desc) = (name.to_string(), description.to_string());
        let p = self
            .call(|c| {
                let (name, desc) = (name.clone(), desc.clone());
                async move {
                    // The user id is ignored by the current API (POST /me/playlists).
                    let uid = UserId::from_id("me").expect("static id");
                    let d = (!desc.is_empty()).then_some(desc.as_str());
                    c.user_playlist_create(uid, &name, Some(public), Some(false), d)
                        .await
                }
            })
            .await?;
        Ok(PlaylistSummary {
            id: p.id.id().to_string(),
            name: p.name,
            owner: p
                .owner
                .display_name
                .unwrap_or_else(|| p.owner.id.to_string()),
            owner_id: p.owner.id.id().to_string(),
            collaborative: p.collaborative,
            public: Some(public),
            image: pick_image(&p.images, 300),
            track_count: Some(0),
        })
    }

    pub async fn add_to_playlist(&self, playlist_id: &str, uris: &[String]) -> Result<()> {
        let pid = PlaylistId::from_id(playlist_id.to_string()).map_err(|e| anyhow!("{e}"))?;
        let ids: Vec<TrackId<'static>> = uris
            .iter()
            .filter_map(|u| TrackId::from_uri(u).ok().map(|t| t.into_static()))
            .collect();
        if ids.is_empty() {
            return Err(anyhow!("nothing to add"));
        }
        // The endpoint takes at most 100 items per request.
        for chunk in ids.chunks(100) {
            let (pid, chunk) = (pid.clone(), chunk.to_vec());
            self.call(|c| {
                let (pid, items) = (pid.clone(), chunk.clone());
                async move {
                    c.playlist_add_items(pid, items.into_iter().map(PlayableId::Track), None)
                        .await
                }
            })
            .await?;
        }
        Ok(())
    }

    /// Connect devices. `self_ids` identifies Nocturne (device id, device name).
    pub async fn devices(&self, self_id: &str, self_name: &str) -> Result<Vec<DeviceInfo>> {
        let list = self.call(|c| async move { c.device().await }).await?;
        Ok(list
            .into_iter()
            .filter_map(|d| {
                let id = d.id?;
                Some(DeviceInfo {
                    is_self: id == self_id || d.name == self_name,
                    id,
                    kind: format!("{:?}", d._type),
                    name: d.name,
                    active: d.is_active,
                    restricted: d.is_restricted,
                    volume: d.volume_percent,
                })
            })
            .collect())
    }

    pub async fn transfer(&self, device_id: &str) -> Result<()> {
        let id = device_id.to_string();
        self.call(|c| {
            let id = id.clone();
            async move { c.transfer_playback(&id, Some(true)).await }
        })
        .await
    }

    /// What the active device is playing, if anything.
    pub async fn playback(&self) -> Result<Option<crate::player::RemoteState>> {
        let ctx = self
            .call(|c| async move {
                c.current_playback(
                    None,
                    Some(&[AdditionalType::Track, AdditionalType::Episode]),
                )
                .await
            })
            .await?;
        Ok(ctx.map(|p| crate::player::RemoteState {
            device_name: p.device.name,
            device_id: p.device.id.unwrap_or_default(),
            track: p.item.and_then(playable),
            playing: p.is_playing,
            position_ms: p.progress.map_or(0, |d| d.num_milliseconds().max(0) as u32),
            shuffle: p.shuffle_state,
            repeat: match p.repeat_state {
                RepeatState::Off => crate::player::Repeat::Off,
                RepeatState::Context => crate::player::Repeat::All,
                RepeatState::Track => crate::player::Repeat::One,
            },
            volume: p.device.volume_percent.map(|v| v as f32 / 100.0),
        }))
    }

    pub async fn add_to_queue(&self, uri: &str) -> Result<()> {
        let id = playable_id(uri)?;
        self.call(|c| {
            let id = id.clone();
            async move { c.add_item_to_queue(id, None).await }
        })
        .await
    }

    // ---- library (likes, saved shows, followed playlists) ----------------

    /// Which of `uris` are in the user's library (Liked Songs for tracks).
    pub async fn library_contains(&self, uris: &[String]) -> Result<Vec<(String, bool)>> {
        let ids: Vec<(String, LibraryId<'static>)> = uris
            .iter()
            .filter_map(|u| library_id(u).map(|i| (u.clone(), i)))
            .collect();
        let mut out = Vec::new();
        for chunk in ids.chunks(40) {
            let batch: Vec<_> = chunk.iter().map(|(_, i)| i.clone()).collect();
            let res = self
                .call(|c| {
                    let b = batch.clone();
                    async move { c.library_contains(b).await }
                })
                .await?;
            out.extend(chunk.iter().map(|(u, _)| u.clone()).zip(res));
        }
        Ok(out)
    }

    /// Save to / remove from the library (like a song, follow a podcast,
    /// remove a playlist).
    pub async fn set_in_library(&self, uri: &str, on: bool) -> Result<()> {
        let id = library_id(uri).ok_or_else(|| anyhow!("can't save {uri}"))?;
        self.call(|c| {
            let id = id.clone();
            async move {
                if on {
                    c.library_add([id]).await
                } else {
                    c.library_remove([id]).await
                }
            }
        })
        .await
    }

    // ---- queue -------------------------------------------------------------

    pub async fn queue(&self) -> Result<QueueInfo> {
        let q = self
            .call(|c| async move { c.current_user_queue().await })
            .await?;
        Ok(QueueInfo {
            current: q.currently_playing.and_then(playable),
            next: q.queue.into_iter().filter_map(playable).collect(),
        })
    }

    // ---- playlist editing --------------------------------------------------

    pub async fn remove_from_playlist(&self, playlist_id: &str, uris: &[String]) -> Result<()> {
        let pid = PlaylistId::from_id(playlist_id.to_string()).map_err(|e| anyhow!("{e}"))?;
        let ids: Vec<PlayableId<'static>> =
            uris.iter().filter_map(|u| playable_id(u).ok()).collect();
        for chunk in ids.chunks(100) {
            let (pid, chunk) = (pid.clone(), chunk.to_vec());
            self.call(|c| {
                let (pid, items) = (pid.clone(), chunk.clone());
                async move {
                    c.playlist_remove_all_occurrences_of_items(pid, items, None)
                        .await
                }
            })
            .await?;
        }
        Ok(())
    }

    /// Change name / description / visibility (`None` keeps the current value).
    pub async fn edit_playlist(
        &self,
        playlist_id: &str,
        name: Option<String>,
        description: Option<String>,
        public: Option<bool>,
    ) -> Result<()> {
        let pid = PlaylistId::from_id(playlist_id.to_string()).map_err(|e| anyhow!("{e}"))?;
        self.call(|c| {
            let (pid, name, description) = (pid.clone(), name.clone(), description.clone());
            async move {
                c.playlist_change_detail(pid, name.as_deref(), public, description.as_deref(), None)
                    .await
            }
        })
        .await
        .map(|_| ())
    }

    // ---- podcasts ----------------------------------------------------------

    pub async fn saved_shows(&self) -> Result<Vec<ShowSummary>> {
        let mut out = Vec::new();
        let mut offset = 0;
        loop {
            let page = self
                .call(|c| async move { c.get_saved_show_manual(Some(PAGE), Some(offset)).await })
                .await?;
            let n = page.items.len() as u32;
            out.extend(page.items.into_iter().map(|s| show(s.show)));
            offset += n;
            if page.next.is_none() || n == 0 {
                return Ok(out);
            }
        }
    }

    /// Episodes of a show, newest first, page by page. Uses a direct request
    /// with a lenient model: rspotify's episode type still requires fields
    /// Spotify removed in 2026.
    pub async fn show_episodes(
        &self,
        s: &ShowSummary,
        mut on_page: impl FnMut(Vec<Track>, Option<u32>),
    ) -> Result<()> {
        let mut offset = 0u32;
        // Big back catalogues: stop after 500 episodes.
        while offset < 500 {
            let path = format!("shows/{}/episodes", s.id);
            let query = [
                ("limit", PAGE.to_string()),
                ("offset", offset.to_string()),
                ("market", "from_token".to_string()),
            ];
            let page: RawPage<RawEpisode> = self.raw_get(&path, &query).await?;
            let n = page.items.len() as u32;
            let tracks = page
                .items
                .into_iter()
                .flatten()
                .map(|e| e.into_track(Some(s)))
                .collect();
            on_page(tracks, Some(page.total.min(500)));
            offset += n;
            if page.next.is_none() || n == 0 {
                break;
            }
        }
        Ok(())
    }

    /// GET a Web API path with the current token (retrying once on 401).
    async fn raw_get<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T> {
        let http = reqwest::Client::new();
        for attempt in 0..2 {
            let token = self.tokens.access_token().await?;
            let resp = http
                .get(format!("https://api.spotify.com/v1/{path}"))
                .bearer_auth(token)
                .query(query)
                .send()
                .await?;
            match resp.status().as_u16() {
                401 if attempt == 0 => self.tokens.invalidate().await,
                429 => {
                    return Err(anyhow!(
                        "Spotify is rate limiting requests (429). Wait a bit."
                    ));
                }
                _ => return Ok(resp.error_for_status()?.json().await?),
            }
        }
        Err(anyhow!("unauthorized"))
    }

    /// Control whichever device is active (used when that isn't Nocturne).
    pub async fn remote(&self, cmd: crate::player::RemoteCommand) -> Result<()> {
        use crate::player::{RemoteCommand as R, Repeat};
        self.call(|c| async move {
            match cmd {
                R::Play => c.resume_playback(None, None).await,
                R::Pause => c.pause_playback(None).await,
                R::Next => c.next_track(None).await,
                R::Prev => c.previous_track(None).await,
                R::Seek(ms) => {
                    c.seek_track(chrono::Duration::milliseconds(ms as i64), None)
                        .await
                }
                R::Volume(v) => c.volume((v * 100.0).round() as u8, None).await,
                R::Shuffle(on) => c.shuffle(on, None).await,
                R::Repeat(r) => {
                    let s = match r {
                        Repeat::Off => RepeatState::Off,
                        Repeat::All => RepeatState::Context,
                        Repeat::One => RepeatState::Track,
                    };
                    c.repeat(s, None).await
                }
            }
        })
        .await
    }
}

fn playable_id(uri: &str) -> Result<PlayableId<'static>> {
    if uri.starts_with("spotify:episode:") {
        Ok(PlayableId::Episode(
            EpisodeId::from_uri(uri)
                .map_err(|e| anyhow!("{e}"))?
                .into_static(),
        ))
    } else {
        Ok(PlayableId::Track(
            TrackId::from_uri(uri)
                .map_err(|e| anyhow!("{e}"))?
                .into_static(),
        ))
    }
}

fn describe(e: ClientError) -> anyhow::Error {
    let s = e.to_string();
    if s.contains("429") {
        anyhow!(
            "Spotify is rate limiting requests (429). Wait a bit, or set your own client_id in config.toml."
        )
    } else {
        anyhow!(s)
    }
}

/// Smallest image at least `min` px wide, else the largest available.
fn pick_image(images: &[Image], min: u32) -> Option<String> {
    let mut v: Vec<&Image> = images.iter().collect();
    v.sort_by_key(|i| i.width.unwrap_or(0));
    v.iter()
        .find(|i| i.width.unwrap_or(0) >= min)
        .or(v.last())
        .map(|i| i.url.clone())
}

fn artists(a: Vec<SimplifiedArtist>) -> Vec<Artist> {
    a.into_iter()
        .map(|a| Artist {
            id: a.id.map(|i| i.id().to_string()),
            name: a.name,
        })
        .collect()
}

fn full_track(t: FullTrack) -> Track {
    Track {
        uri: t.id.as_ref().map(|i| i.uri()).unwrap_or_default(),
        playable: t.id.is_some() && t.is_playable.unwrap_or(true) && !t.is_local,
        name: t.name,
        artists: artists(t.artists),
        album: t.album.name,
        album_id: t.album.id.map(|i| i.id().to_string()),
        duration_ms: t.duration.num_milliseconds().max(0) as u32,
        art_small: pick_image(&t.album.images, 64),
        art_large: pick_image(&t.album.images, 300),
    }
}

fn simple_track(t: SimplifiedTrack, album: &AlbumSummary) -> Track {
    Track {
        uri: t.id.as_ref().map(|i| i.uri()).unwrap_or_default(),
        playable: t.id.is_some() && t.is_playable.unwrap_or(true) && !t.is_local,
        name: t.name,
        artists: artists(t.artists),
        album: album.name.clone(),
        album_id: Some(album.id.clone()),
        duration_ms: t.duration.num_milliseconds().max(0) as u32,
        art_small: album.image_small.clone(),
        art_large: album.image.clone(),
    }
}

fn album(a: SimplifiedAlbum) -> Option<AlbumSummary> {
    Some(AlbumSummary {
        id: a.id?.id().to_string(),
        name: a.name,
        artists: a
            .artists
            .into_iter()
            .map(|a| a.name)
            .collect::<Vec<_>>()
            .join(", "),
        image_small: pick_image(&a.images, 64),
        image: pick_image(&a.images, 300),
    })
}

fn playlist(p: SimplifiedPlaylist) -> PlaylistSummary {
    PlaylistSummary {
        id: p.id.id().to_string(),
        name: p.name,
        owner: p
            .owner
            .display_name
            .unwrap_or_else(|| p.owner.id.to_string()),
        owner_id: p.owner.id.id().to_string(),
        collaborative: p.collaborative,
        public: p.public,
        image: pick_image(&p.images, 300),
        track_count: None,
    }
}

fn show(s: SimplifiedShow) -> ShowSummary {
    ShowSummary {
        id: s.id.id().to_string(),
        name: s.name,
        // Spotify removed `publisher` from the API (2026).
        publisher: String::new(),
        image_small: pick_image(&s.images, 64),
        image: pick_image(&s.images, 300),
    }
}

fn full_episode(e: FullEpisode) -> Track {
    let s = show(e.show);
    Track {
        uri: e.id.uri(),
        playable: e.is_playable,
        name: e.name,
        artists: vec![Artist {
            id: None,
            name: s.name.clone(),
        }],
        album: s.name.clone(),
        album_id: None,
        duration_ms: e.duration.num_milliseconds().max(0) as u32,
        art_small: pick_image(&e.images, 64).or(s.image_small),
        art_large: pick_image(&e.images, 300).or(s.image),
    }
}

fn playable(item: PlayableItem) -> Option<Track> {
    match item {
        PlayableItem::Track(t) => Some(full_track(t)),
        PlayableItem::Episode(e) => Some(full_episode(e)),
        // Episodes usually land here: rspotify's model is stricter than
        // what Spotify now returns.
        PlayableItem::Unknown(v) => serde_json::from_value::<RawEpisode>(v)
            .ok()
            .filter(|e| e.kind == "episode")
            .map(|e| e.into_track(None)),
    }
}

#[derive(serde::Deserialize)]
struct RawPage<T> {
    /// Unavailable items come back as `null`.
    items: Vec<Option<T>>,
    total: u32,
    next: Option<String>,
}

#[derive(serde::Deserialize)]
struct RawImage {
    url: String,
    width: Option<u32>,
}

#[derive(serde::Deserialize)]
struct RawShow {
    name: String,
    #[serde(default)]
    images: Vec<RawImage>,
}

/// Just the episode fields we use; tolerant of missing ones.
#[derive(serde::Deserialize)]
struct RawEpisode {
    #[serde(rename = "type", default)]
    kind: String,
    uri: String,
    name: String,
    #[serde(default)]
    duration_ms: u32,
    #[serde(default)]
    images: Vec<RawImage>,
    is_playable: Option<bool>,
    show: Option<RawShow>,
}

fn raw_image(images: &[RawImage], min: u32) -> Option<String> {
    let mut v: Vec<&RawImage> = images.iter().collect();
    v.sort_by_key(|i| i.width.unwrap_or(0));
    v.iter()
        .find(|i| i.width.unwrap_or(0) >= min)
        .or(v.last())
        .map(|i| i.url.clone())
}

impl RawEpisode {
    fn into_track(self, show: Option<&ShowSummary>) -> Track {
        let show_name = show
            .map(|s| s.name.clone())
            .or_else(|| self.show.as_ref().map(|s| s.name.clone()))
            .unwrap_or_default();
        let show_images = self
            .show
            .as_ref()
            .map(|s| s.images.as_slice())
            .unwrap_or(&[]);
        Track {
            playable: self.is_playable.unwrap_or(true),
            name: self.name,
            artists: vec![Artist {
                id: None,
                name: show_name.clone(),
            }],
            album: show_name,
            album_id: None,
            duration_ms: self.duration_ms,
            art_small: raw_image(&self.images, 64)
                .or_else(|| show.and_then(|s| s.image_small.clone()))
                .or_else(|| raw_image(show_images, 64)),
            art_large: raw_image(&self.images, 300)
                .or_else(|| show.and_then(|s| s.image.clone()))
                .or_else(|| raw_image(show_images, 300)),
            uri: self.uri,
        }
    }
}

/// Library id for a track/episode/show/playlist URI.
fn library_id(uri: &str) -> Option<LibraryId<'static>> {
    let mut it = uri.splitn(3, ':');
    let (_, kind, id) = (it.next()?, it.next()?, it.next()?);
    let id = id.to_string();
    Some(match kind {
        "track" => LibraryId::Track(TrackId::from_id(id).ok()?),
        "episode" => LibraryId::Episode(EpisodeId::from_id(id).ok()?),
        "show" => LibraryId::Show(ShowId::from_id(id).ok()?),
        "playlist" => LibraryId::Playlist(PlaylistId::from_id(id).ok()?),
        "album" => LibraryId::Album(AlbumId::from_id(id).ok()?),
        _ => return None,
    })
}
