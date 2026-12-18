//! egui front-end. Everything here runs on the UI thread and never blocks:
//! work goes to the backend/player over channels, results come back as events.

mod art;
mod keys;
mod settings;
mod theme;
mod views;
mod widgets;

use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use egui::Color32;
use tokio::sync::watch;

use crate::api::model::*;
use crate::backend::{self, Backend, Command, Event, ListKey, ListSource};
use crate::config::{AppConfig, Paths, Theme, ThemeWatcher};
use crate::player::{PlayerCommand, PlayerHandle, Snapshot, Status};
use art::ArtCache;
use theme::Palette;

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Home,
    Search,
    Settings,
    Lyrics,
    Queue,
    Podcasts,
    List {
        key: ListKey,
        title: String,
        subtitle: String,
        image: Option<String>,
    },
}

enum Phase {
    Starting(String),
    Login {
        message: Option<String>,
        waiting: bool,
    },
    Ready,
}

#[derive(Default)]
struct TrackList {
    tracks: Arc<Vec<Track>>,
    total: Option<u32>,
    loading: bool,
}

struct Toast {
    text: String,
    at: Instant,
}

pub struct NocturneApp {
    backend: Backend,
    events: mpsc::Receiver<Event>,

    theme: Theme,
    pal: Palette,
    accent_anim: Color32,
    watcher: Option<ThemeWatcher>,
    paths: Paths,

    art: ArtCache,
    phase: Phase,
    user: String,

    player: Option<PlayerHandle>,
    state_rx: Option<watch::Receiver<Snapshot>>,
    snap: Snapshot,

    view: View,
    history: Vec<View>,
    playlists: Vec<PlaylistSummary>,
    lists: HashMap<ListKey, TrackList>,
    selected: Option<(ListKey, usize)>,

    search_text: String,
    search_edited: Option<Instant>,
    search_sent: String,
    search_results: Option<SearchResults>,
    search_loading: bool,
    focus_search: bool,

    seek_drag: Option<f32>,
    toasts: Vec<Toast>,
    settings: settings::SettingsState,

    /// In-progress browser authorization (login or client-ID consent).
    auth_flow: Option<AuthFlow>,
    /// Spotify answered 429 since the last library reload.
    rate_limited: bool,
    diagnostics: Option<Vec<crate::doctor::Check>>,
    diag_running: bool,

    /// Spotify user id: playlists owned by it are editable.
    user_id: String,
    devices: Option<Vec<DeviceInfo>>,
    /// Open "new playlist" dialog.
    new_playlist: Option<NewPlaylist>,
    /// Lyrics for the track with this URI.
    lyrics: Option<(String, LyricsState)>,
    /// Lyrics view: last line we scrolled to.
    lyrics_scroll: LyricsScroll,

    /// Known library state per URI (liked songs).
    liked: HashMap<String, bool>,
    /// Track URI whose like state we last asked about.
    like_checked: Option<String>,
    queue: Option<QueueInfo>,
    /// Track URI the queue was loaded for.
    queue_for: Option<String>,
    shows: Option<Vec<ShowSummary>>,
    /// Saved shows were requested (so Home doesn't ask every frame).
    shows_requested: bool,
    /// Playlist awaiting delete confirmation.
    confirm_delete: Option<PlaylistSummary>,
    /// Open "Add to playlist" picker.
    add_to: Option<AddTo>,
    /// Volume the user just chose; shown instead of the player's (which lags
    /// behind) until it settles.
    vol_target: Option<(f32, Instant)>,
    /// Latest volume not yet sent to the player (sends are rate-limited).
    vol_pending: Option<f32>,
    vol_sent: Instant,
    /// Volume to go back to when unmuting.
    vol_unmute: f32,
}

/// State of the "Add to playlist" picker.
pub(crate) struct AddTo {
    /// Song URIs to add.
    pub uris: Vec<String>,
    /// What's being added, for the heading ("“Song”" or "12 songs").
    pub what: String,
    /// Suggested name if a new playlist is made from here.
    pub new_name: String,
    pub filter: String,
    pub focus: bool,
}

#[derive(Default)]
pub(crate) struct NewPlaylist {
    pub name: String,
    pub description: String,
    pub public: bool,
    /// Track URIs to add once created.
    pub add: Vec<String>,
    pub focus: bool,
    /// Editing this existing playlist instead of creating one.
    pub editing: Option<String>,
}

/// Auto-scroll state of the lyrics view.
#[derive(Default)]
pub(crate) struct LyricsScroll {
    /// Animated scroll offset.
    pub offset: f32,
    /// The user scrolled by hand: don't follow the song until then.
    pub paused_until: Option<Instant>,
    /// (top, height) of each line in content coordinates, from the last frame.
    pub lines: Vec<(f32, f32)>,
    /// Line under the pointer last frame.
    pub hovered: Option<usize>,
}

pub(crate) enum LyricsState {
    Loading,
    Ready(Option<crate::lyrics::Lyrics>),
    Failed(String),
}

pub(crate) struct AuthFlow {
    pub label: String,
    pub url: Option<String>,
}

impl NocturneApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        rt: tokio::runtime::Handle,
        paths: Paths,
        cfg: AppConfig,
    ) -> Self {
        let ctx = cc.egui_ctx.clone();
        let (theme, theme_err) = Theme::load(&paths.theme_file());
        let pal = Palette::from_theme(&theme);
        theme::load_fonts(&ctx, &theme.font);
        theme::apply_style(&ctx, &theme, &pal);

        let wake = ctx.clone();
        let watcher = ThemeWatcher::new(paths.theme_file(), move || wake.request_repaint())
            .map_err(|e| tracing::warn!("theme hot-reload disabled: {e}"))
            .ok();

        let settings = settings::SettingsState::new(cfg.clone(), theme.clone());
        let (backend, events) = backend::start(&rt, paths.clone(), cfg, ctx.clone());
        let mut toasts = Vec::new();
        if let Some(e) = theme_err {
            toasts.push(Toast {
                text: e,
                at: Instant::now(),
            });
        }

        Self {
            backend,
            events,
            accent_anim: pal.accent,
            pal,
            theme,
            watcher,
            art: ArtCache::new(rt, paths.art_dir(), ctx),
            paths,
            phase: Phase::Starting("Starting…".into()),
            user: String::new(),
            player: None,
            state_rx: None,
            snap: Snapshot::default(),
            view: View::Home,
            history: Vec::new(),
            playlists: Vec::new(),
            lists: HashMap::new(),
            selected: None,
            search_text: String::new(),
            search_edited: None,
            search_sent: String::new(),
            search_results: None,
            search_loading: false,
            focus_search: false,
            seek_drag: None,
            toasts,
            settings,
            auth_flow: None,
            rate_limited: false,
            diagnostics: None,
            diag_running: false,
            user_id: String::new(),
            devices: None,
            new_playlist: None,
            lyrics: None,
            lyrics_scroll: LyricsScroll::default(),
            liked: HashMap::new(),
            like_checked: None,
            queue: None,
            queue_for: None,
            shows: None,
            shows_requested: false,
            confirm_delete: None,
            add_to: None,
            vol_target: None,
            vol_pending: None,
            vol_sent: Instant::now(),
            vol_unmute: 0.5,
        }
    }

    // ---- actions -------------------------------------------------------

    fn cmd(&self, c: PlayerCommand) {
        if let Some(p) = &self.player {
            p.send(c);
        }
    }

    fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast {
            text: text.into(),
            at: Instant::now(),
        });
    }

    fn navigate(&mut self, view: View) {
        if view == self.view {
            return;
        }
        // Leaving Settings mid-recording would otherwise swallow all shortcuts.
        self.settings.capturing = None;
        if let View::List { key, .. } = &view {
            let src = match key {
                ListKey::Artist(_) => match &view {
                    View::List { title, .. } => ListSource::ArtistName(title.clone()),
                    _ => ListSource::None,
                },
                _ => ListSource::None,
            };
            self.load_list(key.clone(), src, false);
        }
        if view == View::Search {
            self.focus_search = true;
        }
        if view == View::Settings {
            settings::refresh(self);
        }
        if view == View::Queue {
            self.queue_for = None; // refresh on open
        }
        if view == View::Podcasts && self.shows.is_none() {
            self.backend.send(Command::LoadShows);
        }
        let old = std::mem::replace(&mut self.view, view);
        self.history.push(old);
        if self.history.len() > 50 {
            self.history.remove(0);
        }
    }

    fn back(&mut self) {
        self.settings.capturing = None;
        if let Some(v) = self.history.pop() {
            self.view = v;
        }
    }

    /// Drop all cached library data and reload what's on screen.
    fn reset_library(&mut self) {
        self.rate_limited = false;
        self.lists.clear();
        self.playlists.clear();
        self.search_results = None;
        self.search_sent.clear();
        self.selected = None;
        if let View::List {
            key,
            title,
            subtitle,
            image,
        } = self.view.clone()
        {
            let src = match &key {
                ListKey::Artist(_) => ListSource::ArtistName(title),
                ListKey::Album(id) => ListSource::Album(AlbumSummary {
                    id: id.clone(),
                    name: title,
                    artists: subtitle,
                    image_small: image.clone(),
                    image,
                }),
                ListKey::Show(id) => ListSource::Show(ShowSummary {
                    id: id.clone(),
                    name: title,
                    publisher: subtitle
                        .strip_prefix("Podcast · ")
                        .unwrap_or("")
                        .to_string(),
                    image_small: image.clone(),
                    image,
                }),
                _ => ListSource::None,
            };
            self.load_list(key, src, true);
        }
        if self.view == View::Search && !self.search_text.trim().is_empty() {
            self.search_edited = Some(Instant::now() - Duration::from_secs(1));
        }
    }

    /// Retry after rate limiting.
    fn retry_library(&mut self) {
        self.reset_library();
        self.backend.send(Command::LoadHome);
    }

    fn load_list(&mut self, key: ListKey, src: ListSource, force: bool) {
        let entry = self.lists.entry(key.clone()).or_default();
        if entry.loading || (!force && !entry.tracks.is_empty()) {
            return;
        }
        entry.loading = true;
        self.backend.send(Command::LoadList(key, src));
    }

    fn open_album(&mut self, a: &AlbumSummary) {
        let key = ListKey::Album(a.id.clone());
        self.load_list(key.clone(), ListSource::Album(a.clone()), false);
        self.navigate(View::List {
            key,
            title: a.name.clone(),
            subtitle: a.artists.clone(),
            image: a.image.clone(),
        });
    }

    fn open_album_of(&mut self, t: &Track) {
        if let Some(id) = &t.album_id {
            let a = AlbumSummary {
                id: id.clone(),
                name: t.album.clone(),
                artists: t.artist_line(),
                image_small: t.art_small.clone(),
                image: t.art_large.clone(),
            };
            self.open_album(&a);
        }
    }

    fn open_artist(&mut self, id: &str, name: &str, image: Option<String>) {
        self.navigate(View::List {
            key: ListKey::Artist(id.to_string()),
            title: name.to_string(),
            subtitle: "Artist".into(),
            image,
        });
    }

    fn open_show(&mut self, sh: &ShowSummary) {
        let key = ListKey::Show(sh.id.clone());
        self.load_list(key.clone(), ListSource::Show(sh.clone()), false);
        self.navigate(View::List {
            key,
            title: sh.name.clone(),
            subtitle: if sh.publisher.is_empty() {
                "Podcast".into()
            } else {
                format!("Podcast · {}", sh.publisher)
            },
            image: sh.image.clone(),
        });
    }

    /// Go to the page chosen in Settings → Layout → Start on.
    fn open_start_view(&mut self) {
        use crate::config::StartView;
        let v = match self.theme.layout.start_view {
            StartView::Home => View::Home,
            StartView::Search => View::Search,
            StartView::Podcasts => View::Podcasts,
            StartView::Liked => View::List {
                key: ListKey::Liked,
                title: "Liked Songs".into(),
                subtitle: "Collection".into(),
                image: None,
            },
        };
        if v != self.view {
            self.navigate(v);
            self.history.clear();
        }
    }

    fn is_liked(&self, uri: &str) -> bool {
        self.liked.get(uri).copied().unwrap_or(false)
    }

    /// Like / unlike a song (optimistic; the backend undoes it on failure).
    fn toggle_like(&mut self, t: &Track) {
        let on = !self.is_liked(&t.uri);
        self.liked.insert(t.uri.clone(), on);
        self.backend.send(Command::SetInLibrary {
            uri: t.uri.clone(),
            on,
        });
        // Keep Liked Songs fresh, without yanking rows out while it's on screen.
        let viewing_liked = matches!(
            &self.view,
            View::List {
                key: ListKey::Liked,
                ..
            }
        );
        if !viewing_liked {
            self.lists.remove(&ListKey::Liked);
        }
        self.toast(if on {
            "Added to Liked Songs"
        } else {
            "Removed from Liked Songs"
        });
    }

    fn show_saved(&self, id: &str) -> bool {
        self.shows
            .as_ref()
            .is_some_and(|v| v.iter().any(|s| s.id == id))
    }

    /// Replace the queue: `[current] + next`, keeping the current track playing.
    fn set_queue(&mut self, next: Vec<Track>) {
        let Some(q) = self.queue.as_mut() else { return };
        let Some(cur) = q.current.clone() else { return };
        q.next = next.clone();
        let mut tracks = vec![cur];
        tracks.extend(next);
        self.cmd(PlayerCommand::SetQueue {
            tracks,
            start: 0,
            keep_position: true,
        });
    }

    /// Per-frame: keep like state of the playing track and the queue fresh.
    fn library_tick(&mut self) {
        let uri = self.snap.track.as_ref().map(|t| t.uri.clone());
        if let Some(u) = &uri
            && self.like_checked.as_ref() != Some(u)
        {
            self.like_checked = Some(u.clone());
            if !self.liked.contains_key(u) {
                self.backend.send(Command::CheckLibrary(vec![u.clone()]));
            }
        }
        if self.view == View::Queue && self.queue_for != uri.clone().or(Some(String::new())) {
            self.queue_for = uri.or(Some(String::new()));
            self.backend.send(Command::LoadQueue);
        }
    }

    fn open_playlist(&mut self, p: &PlaylistSummary) {
        self.navigate(View::List {
            key: ListKey::Playlist(p.id.clone()),
            title: p.name.clone(),
            subtitle: format!("Playlist · {}", p.owner),
            image: p.image.clone(),
        });
    }

    /// Play `tracks[start]`. With a `key` that maps to a Spotify context
    /// (playlist, album, liked songs) the real context plays, so Spotify's
    /// queue, autoplay and other devices see it.
    fn play_list(
        &self,
        tracks: Arc<Vec<Track>>,
        start: usize,
        context: &str,
        key: Option<&ListKey>,
    ) {
        self.cmd(PlayerCommand::PlayContext {
            tracks,
            start,
            context: Some(context.to_string()),
            context_uri: key.and_then(crate::player::context_uri_for),
        });
    }

    /// Copy a public open.spotify.com link for `uri` to the clipboard.
    fn share(&mut self, ctx: &egui::Context, uri: &str, what: &str) {
        match share_url(uri) {
            Some(url) => {
                ctx.copy_text(url);
                self.toast(format!("Link to {what} copied"));
            }
            None => self.toast("This can't be shared"),
        }
    }

    /// Volume to show: what the user last chose, or the player's.
    fn volume(&self) -> f32 {
        match self.vol_target {
            // Hold briefly; longer while a remote device hasn't caught up yet.
            Some((v, at))
                if at.elapsed() < Duration::from_millis(1500)
                    || ((self.snap.volume - v).abs() > 0.01
                        && at.elapsed() < Duration::from_secs(6)) =>
            {
                v
            }
            _ => self.snap.volume,
        }
    }

    fn set_volume(&mut self, v: f32) {
        let v = v.clamp(0.0, 1.0);
        if (v - self.volume()).abs() < 1e-4 && self.vol_pending.is_none() {
            return;
        }
        self.vol_target = Some((v, Instant::now()));
        self.vol_pending = Some(v);
        self.flush_volume();
    }

    /// Change volume by `delta` (in slider units).
    fn nudge_volume(&mut self, delta: f32) {
        self.set_volume(self.volume() + delta);
    }

    fn toggle_mute(&mut self) {
        let v = self.volume();
        if v > 0.001 {
            self.vol_unmute = v;
            self.set_volume(0.0);
        } else {
            self.set_volume(self.vol_unmute.max(0.05));
        }
    }

    /// Send the pending volume, at most ~30 times a second, so dragging
    /// doesn't flood Spotify Connect with updates.
    fn flush_volume(&mut self) {
        if let Some(v) = self.vol_pending
            && self.vol_sent.elapsed() >= Duration::from_millis(33)
        {
            self.vol_pending = None;
            self.vol_sent = Instant::now();
            self.cmd(PlayerCommand::SetVolume(v));
        }
    }

    /// Open the playlist picker for these songs.
    fn open_add_to(&mut self, uris: Vec<String>, what: String, new_name: String) {
        if uris.is_empty() {
            return;
        }
        self.add_to = Some(AddTo {
            uris,
            what,
            new_name,
            filter: String::new(),
            focus: true,
        });
    }

    /// Add songs to a playlist and remember it as recently used.
    fn add_to_playlist(&mut self, p: &PlaylistSummary, uris: Vec<String>) {
        self.theme.playlists.used(&p.id);
        settings::mark_edited(self);
        self.backend.send(Command::AddToPlaylist {
            playlist_id: p.id.clone(),
            playlist_name: p.name.clone(),
            uris,
        });
    }

    /// The quick-add playlist, if one is set and still editable.
    fn quick_add_playlist(&self) -> Option<PlaylistSummary> {
        let id = self.theme.playlists.quick_add.as_ref()?;
        self.editable_playlists().into_iter().find(|p| p.id == *id)
    }

    /// One-click add to the quick-add playlist (or open the picker if none set).
    fn quick_add(&mut self, uris: Vec<String>, what: String) {
        match self.quick_add_playlist() {
            Some(p) => self.add_to_playlist(&p, uris),
            None => {
                self.toast("No quick-add playlist yet: pick one with ☆ in this list");
                self.open_add_to(uris, what, String::new());
            }
        }
    }

    /// Whether a cached copy of the playlist already has this song.
    fn playlist_has(&self, playlist_id: &str, uri: &str) -> bool {
        self.lists
            .get(&ListKey::Playlist(playlist_id.to_string()))
            .is_some_and(|l| l.tracks.iter().any(|t| t.uri == uri))
    }

    /// Playlists the user can add tracks to.
    fn editable_playlists(&self) -> Vec<PlaylistSummary> {
        self.playlists
            .iter()
            .filter(|p| p.collaborative || (!self.user_id.is_empty() && p.owner_id == self.user_id))
            .cloned()
            .collect()
    }

    /// Fetch lyrics for the current track if the lyrics view needs them.
    fn lyrics_tick(&mut self) {
        if self.view != View::Lyrics {
            return;
        }
        let Some(t) = self.snap.track.clone() else {
            return;
        };
        if self.lyrics.as_ref().is_some_and(|(u, _)| *u == t.uri) {
            return;
        }
        self.lyrics = Some((t.uri.clone(), LyricsState::Loading));
        self.lyrics_scroll = LyricsScroll::default();
        self.backend.send(Command::Lyrics(t));
    }

    // ---- per-frame plumbing --------------------------------------------

    fn drain_events(&mut self) {
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                Event::Status(s) => match &mut self.phase {
                    // Keep the login screen (and its Cancel button) while waiting.
                    Phase::Login {
                        message,
                        waiting: true,
                    } => *message = Some(s),
                    Phase::Ready => {}
                    _ => self.phase = Phase::Starting(s),
                },
                Event::NeedLogin(message) => {
                    self.phase = Phase::Login {
                        message,
                        waiting: false,
                    };
                    self.player = None;
                    self.state_rx = None;
                }
                Event::LoggedIn {
                    user,
                    user_id,
                    player,
                } => {
                    self.user = user;
                    self.user_id = user_id;
                    self.state_rx = Some(player.state());
                    self.snap = player.snapshot();
                    self.player = Some(player);
                    let first_login = !matches!(self.phase, Phase::Ready);
                    self.phase = Phase::Ready;
                    if first_login {
                        self.open_start_view();
                    }
                }
                Event::Playlists(p) => self.playlists = p,
                Event::Devices(d) => self.devices = Some(d),
                Event::Library(v) => self.liked.extend(v),
                Event::Queue(q) => self.queue = Some(q),
                Event::Shows(v) => self.shows = Some(v),
                Event::PlaylistRemoved(id) => {
                    self.playlists.retain(|p| p.id != id);
                    let key = ListKey::Playlist(id);
                    self.lists.remove(&key);
                    self.history
                        .retain(|v| !matches!(v, View::List { key: k, .. } if *k == key));
                    if matches!(&self.view, View::List { key: k, .. } if *k == key) {
                        self.view = View::Home;
                    }
                }
                Event::PlaylistCreated(p) => {
                    if !self.playlists.iter().any(|x| x.id == p.id) {
                        self.playlists.insert(0, p);
                    }
                }
                Event::PlaylistChanged(id) => {
                    let key = ListKey::Playlist(id);
                    self.lists.remove(&key);
                    if matches!(&self.view, View::List { key: k, .. } if *k == key) {
                        self.load_list(key, ListSource::None, true);
                    }
                }
                Event::Lyrics { uri, result } => {
                    if self.lyrics.as_ref().is_some_and(|(u, _)| *u == uri) {
                        let st = match result {
                            Ok(l) => LyricsState::Ready(l),
                            Err(e) => LyricsState::Failed(e),
                        };
                        self.lyrics = Some((uri, st));
                    }
                }
                Event::Tracks {
                    key,
                    tracks,
                    append,
                    total,
                    done,
                } => {
                    if key == ListKey::Liked {
                        self.liked
                            .extend(tracks.iter().map(|t| (t.uri.clone(), true)));
                    }
                    let e = self.lists.entry(key).or_default();
                    if append {
                        if !tracks.is_empty() {
                            Arc::make_mut(&mut e.tracks).extend(tracks);
                        }
                    } else {
                        e.tracks = Arc::new(tracks);
                    }
                    if total.is_some() {
                        e.total = total;
                    }
                    e.loading = !done;
                }
                Event::Search(r) => {
                    if r.query == self.search_sent {
                        self.search_loading = false;
                        self.search_results = Some(r);
                    }
                }
                Event::TokenInfo(info) => {
                    self.settings.token = Some(info);
                    self.settings.token_loading = false;
                }
                Event::CacheSizes { art, audio } => self.settings.cache = Some((art, audio)),
                Event::Info(msg) => self.toast(msg),
                Event::AuthStarted(label) => self.auth_flow = Some(AuthFlow { label, url: None }),
                Event::LoginUrl(url) => {
                    if let Some(f) = &mut self.auth_flow {
                        f.url = Some(url);
                    }
                }
                Event::AuthFinished => self.auth_flow = None,
                Event::LibraryReset => self.reset_library(),
                Event::Diagnostics(checks) => {
                    self.diag_running = false;
                    self.diagnostics = Some(checks);
                }
                Event::Error(e) if e.contains("429") => {
                    self.search_loading = false;
                    if !self.rate_limited {
                        self.toast(e);
                    }
                    self.rate_limited = true;
                }
                Event::Error(e) => {
                    self.search_loading = false;
                    self.settings.token_loading = false;
                    self.toast(e);
                }
            }
        }
        if let Some(rx) = &mut self.state_rx
            && rx.has_changed().unwrap_or(false)
        {
            let s = rx.borrow_and_update().clone();
            if let Some(e) = &s.error
                && self.snap.error.as_ref() != Some(e)
            {
                self.toasts.push(Toast {
                    text: e.clone(),
                    at: Instant::now(),
                });
            }
            self.snap = s;
        }
    }

    fn update_theme(&mut self, ctx: &egui::Context) {
        if let Some(w) = &self.watcher
            && w.changed()
        {
            let (theme, err) = Theme::load(&self.paths.theme_file());
            if let Some(e) = err {
                self.toast(e);
            }
            // Our own autosave: don't clobber edits made since.
            if theme == self.settings.theme_saved {
                return self.update_accent(ctx);
            }
            if theme.font != self.theme.font {
                theme::load_fonts(ctx, &theme.font);
            }
            self.settings.theme_reloaded(&theme);
            self.theme = theme;
            self.pal = Palette::from_theme(&self.theme);
            self.accent_anim = self.pal.accent;
            theme::apply_style(ctx, &self.theme, &self.pal);
        }
        self.update_accent(ctx);
    }

    fn update_accent(&mut self, ctx: &egui::Context) {
        // Accent: optionally follow the album art, with a smooth crossfade.
        let base = Palette::from_theme(&self.theme).accent;
        let mut target = base;
        if self.theme.accent_from_art
            && let Some(url) = self.snap.track.as_ref().and_then(|t| t.art_large.clone())
            && let Some(a) = self.art.get(&url)
            && a.accent != Color32::TRANSPARENT
        {
            target = a.accent;
        }
        if target != self.accent_anim {
            let dt = ctx.input(|i| i.stable_dt).min(0.1);
            let next = theme::lerp_color(self.accent_anim, target, (dt * 6.0).max(0.04));
            self.accent_anim = if next == self.accent_anim {
                target
            } else {
                next
            };
            self.pal.accent = self.accent_anim;
            theme::apply_style(ctx, &self.theme, &self.pal);
            ctx.request_repaint();
        }
    }

    fn search_tick(&mut self, ctx: &egui::Context) {
        if let Some(t) = self.search_edited {
            let q = self.search_text.trim().to_string();
            if t.elapsed() >= Duration::from_millis(300) {
                self.search_edited = None;
                if !q.is_empty() && q != self.search_sent {
                    self.search_sent = q.clone();
                    self.search_loading = true;
                    self.backend.send(Command::Search(q));
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(300) - t.elapsed());
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // Settings is recording a new shortcut: it gets the keys.
        if self.settings.capturing.is_some() {
            return;
        }
        let typing = ctx.egui_wants_keyboard_input();
        let keys = self.theme.keys.clone();
        let actions = ctx.input_mut(|i| keys::triggered(&keys, i, typing));
        for a in actions {
            self.run_action(a);
        }
    }

    fn run_action(&mut self, a: crate::config::Action) {
        use crate::config::Action as A;
        let liked = |title: &str| View::List {
            key: ListKey::Liked,
            title: title.into(),
            subtitle: "Collection".into(),
            image: None,
        };
        match a {
            A::PlayPause => self.cmd(PlayerCommand::PlayPause),
            A::Next => self.cmd(PlayerCommand::Next),
            A::Prev => self.cmd(PlayerCommand::Prev),
            A::SeekForward => self.cmd(PlayerCommand::SeekBy(10_000)),
            A::SeekBack => self.cmd(PlayerCommand::SeekBy(-10_000)),
            A::VolumeUp => self.nudge_volume(0.05),
            A::VolumeDown => self.nudge_volume(-0.05),
            A::Mute => self.toggle_mute(),
            A::ToggleShuffle => self.cmd(PlayerCommand::ToggleShuffle),
            A::CycleRepeat => self.cmd(PlayerCommand::CycleRepeat),
            A::LikeCurrent => {
                if let Some(t) = self.snap.track.clone()
                    && t.uri.starts_with("spotify:track:")
                {
                    self.toggle_like(&t);
                }
            }
            A::Search => {
                if self.view != View::Search {
                    self.navigate(View::Search);
                }
                self.focus_search = true;
            }
            A::Back => self.back(),
            A::GoHome => self.navigate(View::Home),
            A::GoLiked => self.navigate(liked("Liked Songs")),
            A::GoPodcasts => self.navigate(View::Podcasts),
            A::GoQueue => self.navigate(View::Queue),
            A::GoLyrics => self.navigate(View::Lyrics),
            A::GoSettings => self.navigate(View::Settings),
            A::AddToPlaylist | A::QuickAdd => {
                let Some(t) = self.snap.track.clone() else {
                    return;
                };
                let what = format!("“{}”", t.name);
                if a == A::QuickAdd {
                    self.quick_add(vec![t.uri], what);
                } else {
                    self.open_add_to(vec![t.uri], what, String::new());
                }
            }
        }
    }
}

impl eframe::App for NocturneApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Fully transparent; we paint our own translucent background.
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self) {
        settings::flush(self);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain_events();
        self.update_theme(&ctx);
        self.art.poll(&ctx);
        settings::autosave(self, &ctx);
        self.toasts
            .retain(|t| t.at.elapsed() < Duration::from_secs_f32(self.theme.layout.toast_seconds));

        match self.phase {
            Phase::Ready => {
                self.shortcuts(&ctx);
                self.search_tick(&ctx);
                self.flush_volume();
                if self.vol_pending.is_some() {
                    ctx.request_repaint_after(Duration::from_millis(35));
                }
                self.lyrics_tick();
                self.library_tick();
                views::main_layout(self, ui);
                if self.snap.status == Status::Playing {
                    // Smooth progress without spinning at full frame rate.
                    ctx.request_repaint_after(Duration::from_millis(33));
                }
            }
            _ => views::login_screen(self, ui),
        }
        views::toasts(self, ui);
    }
}
