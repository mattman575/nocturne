//! Glue between the UI thread and async work. The UI sends [`Command`]s over
//! an unbounded tokio channel (never blocks) and drains [`Event`]s from a std
//! channel each frame; we wake the UI with `request_repaint` after sending.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use std::time::Duration;

use tokio::sync::{mpsc as tmpsc, watch};

use crate::api::{WebApi, model::*};
use crate::auth::{self, WebTokens};
use crate::config::{AppConfig, Paths};
use crate::player::{self, PlayerCommand, PlayerHandle, Status, WebCommand};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ListKey {
    Recent,
    Liked,
    Playlist(String),
    Album(String),
    Artist(String),
    Show(String),
}

#[derive(Debug)]
pub enum Command {
    Login,
    Logout,
    LoadHome,
    LoadList(ListKey, ListSource),
    Search(String),
    /// Log out and immediately start a fresh browser login.
    Relogin,
    /// Browser consent for the custom client ID only (playback untouched).
    AuthorizeClient,
    /// Run connection diagnostics (Settings → Diagnostics).
    Diagnose,
    TokenInfo,
    RefreshToken,
    /// Persist config.toml and use it for future logins.
    SaveConfig(AppConfig),
    /// config.toml was already written by the UI; just adopt it.
    ConfigChanged(AppConfig),
    CacheSizes,
    ClearArtCache,
    ClearAudioCache,
    /// List Spotify Connect devices.
    Devices,
    /// Move playback to a Connect device.
    Transfer {
        id: String,
        name: String,
    },
    CreatePlaylist {
        name: String,
        description: String,
        public: bool,
        /// Track URIs to add right away.
        add: Vec<String>,
    },
    AddToPlaylist {
        playlist_id: String,
        playlist_name: String,
        uris: Vec<String>,
    },
    Lyrics(Track),
    /// Look up which URIs are liked / saved.
    CheckLibrary(Vec<String>),
    /// Like/unlike a song, follow/unfollow a podcast, remove a playlist.
    SetInLibrary {
        uri: String,
        on: bool,
    },
    LoadQueue,
    RemoveFromPlaylist {
        playlist_id: String,
        uris: Vec<String>,
    },
    EditPlaylist {
        playlist_id: String,
        name: String,
        description: Option<String>,
        public: bool,
    },
    LoadShows,
}

/// Extra info needed to load some list kinds.
#[derive(Debug, Clone)]
pub enum ListSource {
    None,
    Album(AlbumSummary),
    ArtistName(String),
    Show(ShowSummary),
}

pub enum Event {
    /// Startup / login progress text.
    Status(String),
    NeedLogin(Option<String>),
    LoggedIn {
        user: String,
        /// Spotify user id (to tell which playlists are editable).
        user_id: String,
        player: PlayerHandle,
    },
    Devices(Vec<DeviceInfo>),
    PlaylistCreated(PlaylistSummary),
    /// Tracks were added to this playlist: drop its cached list.
    PlaylistChanged(String),
    /// Library membership (liked songs, saved shows).
    Library(Vec<(String, bool)>),
    Queue(QueueInfo),
    Shows(Vec<ShowSummary>),
    /// Playlist deleted / removed from the library.
    PlaylistRemoved(String),
    Lyrics {
        uri: String,
        result: Result<Option<crate::lyrics::Lyrics>, String>,
    },
    Playlists(Vec<PlaylistSummary>),
    Tracks {
        key: ListKey,
        tracks: Vec<Track>,
        append: bool,
        total: Option<u32>,
        done: bool,
    },
    Search(SearchResults),
    TokenInfo(auth::TokenInfo),
    CacheSizes {
        art: u64,
        audio: u64,
    },
    Info(String),
    Error(String),
    /// A browser authorization started (label for the UI).
    AuthStarted(String),
    /// The URL the browser was sent to (for "open again" / "copy link").
    LoginUrl(String),
    AuthFinished,
    /// Web API client changed: drop cached lists and reload.
    LibraryReset,
    Diagnostics(Vec<crate::doctor::Check>),
}

#[derive(Clone)]
pub struct Backend {
    tx: tmpsc::UnboundedSender<Command>,
    cancel_login: Arc<AtomicBool>,
}

impl Backend {
    /// Abort an in-progress browser login (works while the backend is busy).
    pub fn cancel_login(&self) {
        self.cancel_login.store(true, Ordering::Relaxed);
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }
}

pub fn start(
    rt: &tokio::runtime::Handle,
    paths: Paths,
    cfg: AppConfig,
    ctx: egui::Context,
) -> (Backend, mpsc::Receiver<Event>) {
    let (tx, rx) = tmpsc::unbounded_channel();
    let (etx, erx) = mpsc::channel();
    let out = Out { tx: etx, ctx };
    let cancel_login = Arc::new(AtomicBool::new(false));
    rt.spawn(run(paths, cfg, rx, out, cancel_login.clone()));
    (Backend { tx, cancel_login }, erx)
}

#[derive(Clone)]
struct Out {
    tx: mpsc::Sender<Event>,
    ctx: egui::Context,
}

impl Out {
    /// Login controls wired to this UI: cancel flag + URL reporting.
    fn login_ctl(&self, cancel: &Arc<AtomicBool>) -> auth::LoginCtl {
        cancel.store(false, Ordering::Relaxed);
        let out = self.clone();
        auth::LoginCtl {
            cancel: cancel.clone(),
            on_url: Some(Arc::new(move |url| out.send(Event::LoginUrl(url)))),
        }
    }

    fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        self.ctx.request_repaint();
    }
    fn err(&self, what: &str, e: anyhow::Error) {
        tracing::warn!("{what}: {e:#}");
        self.send(Event::Error(format!("{what}: {e:#}")));
    }
}

struct LoggedIn {
    api: WebApi,
    session: librespot_core::Session,
}

impl LoggedIn {
    /// Rebuild the Web API client after token/config changes.
    fn rebuild_api(&mut self, paths: &Paths, cfg: &AppConfig, out: &Out, live: &LiveApi) {
        self.api = WebApi::new(Arc::new(WebTokens::new(self.session.clone(), paths, cfg)));
        live.send_replace(Some(self.api.clone()));
        out.send(Event::LibraryReset);
        tokio::spawn(handle(
            self.api.clone(),
            Command::LoadHome,
            out.clone(),
            Ctx::default(),
        ));
        let (tokens, out) = (self.api.tokens().clone(), out.clone());
        tokio::spawn(async move { out.send(Event::TokenInfo(tokens.info().await)) });
    }
}

/// The current Web API client, for background tasks (poller, web commands).
type LiveApi = watch::Sender<Option<WebApi>>;

/// Owns the player across logins.
struct Engine {
    player: Option<PlayerHandle>,
    web_tx: tmpsc::UnboundedSender<WebCommand>,
}

impl Engine {
    /// Connect the Connect device with `creds` (first time: spawn the player
    /// and MPRIS; afterwards: reconnect the existing player).
    async fn connect(
        &mut self,
        creds: librespot_core::authentication::Credentials,
        paths: &Paths,
        cfg: &AppConfig,
        out: &Out,
    ) -> anyhow::Result<librespot_core::Session> {
        if let Some(p) = &self.player {
            return p.reconnect(creds).await;
        }
        let ctx = out.ctx.clone();
        let wake: player::Waker = Arc::new(move || ctx.request_repaint());
        let (p, session) = player::spawn(creds, cfg, paths, wake, self.web_tx.clone()).await?;
        let ctx = out.ctx.clone();
        crate::mpris::spawn(p.clone(), move || {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        });
        self.player = Some(p);
        Ok(session)
    }
}

async fn run(
    paths: Paths,
    mut cfg: AppConfig,
    mut rx: tmpsc::UnboundedReceiver<Command>,
    out: Out,
    cancel_login: Arc<AtomicBool>,
) {
    let (web_tx, mut web_rx) = tmpsc::unbounded_channel();
    let mut engine = Engine {
        player: None,
        web_tx,
    };
    let (live, live_rx) = watch::channel::<Option<WebApi>>(None);
    let (player_tx, player_rx) = watch::channel::<Option<PlayerHandle>>(None);
    tokio::spawn(poll_remote(live_rx, player_rx));

    out.send(Event::Status("Connecting…".into()));
    let mut state: Option<LoggedIn> = match auth::cached_credentials(&paths, &cfg) {
        Ok(Some(creds)) => match engine.connect(creds, &paths, &cfg, &out).await {
            Ok(session) => {
                player_tx.send_replace(engine.player.clone());
                let tokens = WebTokens::new(session.clone(), &paths, &cfg);
                if !tokens.has_any_refresh().await {
                    tracing::warn!("no Web API refresh token stored; asking for login");
                    out.send(Event::NeedLogin(Some(
                        "Library access needs a fresh login (no Web API token stored).".into(),
                    )));
                    None
                } else {
                    if tokens.custom_needs_authorization().await {
                        out.send(Event::Error(
                            "Your client ID isn't authorized yet — using the shared client. \
                             Settings → Web API token → Authorize."
                                .into(),
                        ));
                    }
                    finish_login(session, tokens, &cfg, &out, &engine, &live).await
                }
            }
            Err(e) => {
                out.send(Event::NeedLogin(Some(format!("{e:#}"))));
                None
            }
        },
        Ok(None) => {
            out.send(Event::NeedLogin(None));
            None
        }
        Err(e) => {
            out.send(Event::NeedLogin(Some(format!("{e:#}"))));
            None
        }
    };

    loop {
        let cmd = tokio::select! {
            c = rx.recv() => match c { Some(c) => c, None => break },
            Some(w) = web_rx.recv() => {
                if let Some(api) = live.borrow().clone() {
                    tokio::spawn(web_command(api, w, engine.player.clone(), out.clone()));
                }
                continue;
            }
        };
        match cmd {
            Command::Login | Command::Relogin => {
                if matches!(cmd, Command::Relogin) {
                    auth::logout(&paths);
                }
                out.send(Event::Status("Waiting for browser login…".into()));
                out.send(Event::AuthStarted("Log in to Spotify".into()));
                let res = auth::login_interactive(&paths, &cfg, out.login_ctl(&cancel_login)).await;
                out.send(Event::AuthFinished);
                let res = match res {
                    Ok((creds, warning)) => {
                        out.send(Event::Status("Connecting…".into()));
                        engine
                            .connect(creds, &paths, &cfg, &out)
                            .await
                            .map(|s| (s, warning))
                    }
                    Err(e) => Err(e),
                };
                match res {
                    Ok((session, warning)) => {
                        player_tx.send_replace(engine.player.clone());
                        if let Some(w) = warning {
                            out.send(Event::Error(w));
                        }
                        let tokens = WebTokens::new(session.clone(), &paths, &cfg);
                        state = finish_login(session, tokens, &cfg, &out, &engine, &live).await;
                    }
                    Err(e) => {
                        tracing::warn!("login failed: {e:#}");
                        out.send(Event::NeedLogin(Some(format!("Login failed: {e:#}"))));
                    }
                }
            }
            Command::Logout => {
                auth::logout(&paths);
                if let Some(p) = &engine.player {
                    p.send(PlayerCommand::Disconnect);
                }
                live.send_replace(None);
                state = None;
                out.send(Event::NeedLogin(Some("Logged out.".into())));
            }
            Command::SaveConfig(new) => match new.save(&paths.config_file()) {
                Ok(()) => {
                    let client_changed =
                        new.client_id != cfg.client_id || new.redirect_uri != cfg.redirect_uri;
                    cfg = new;
                    if client_changed && let Some(s) = state.as_mut() {
                        s.rebuild_api(&paths, &cfg, &out, &live);
                    }
                    out.send(Event::Info("Settings saved".into()));
                }
                Err(e) => out.err("Saving settings", e),
            },
            Command::ConfigChanged(new) => cfg = new,
            Command::AuthorizeClient => {
                out.send(Event::AuthStarted("Authorize your client ID".into()));
                let res =
                    auth::authorize_custom_client(&paths, &cfg, out.login_ctl(&cancel_login)).await;
                out.send(Event::AuthFinished);
                match res {
                    Ok(true) => {
                        out.send(Event::Info(
                            "Client authorized — reloading your library".into(),
                        ));
                        if let Some(s) = state.as_mut() {
                            s.rebuild_api(&paths, &cfg, &out, &live);
                        }
                    }
                    Ok(false) => out.send(Event::Error("No client ID configured".into())),
                    Err(e) => out.err("Authorizing client", e),
                }
                if let Some(s) = &state {
                    out.send(Event::TokenInfo(s.api.tokens().info().await));
                }
            }
            Command::CacheSizes => send_cache_sizes(&paths, &out).await,
            Command::ClearArtCache | Command::ClearAudioCache => {
                let dir = if matches!(cmd, Command::ClearArtCache) {
                    paths.art_dir()
                } else {
                    paths.audio_dir()
                };
                let res = tokio::task::spawn_blocking(move || clear_dir(&dir)).await;
                if let Ok(Err(e)) = res {
                    out.err("Clearing cache", e.into());
                }
                send_cache_sizes(&paths, &out).await;
            }
            _ if state.is_none() => {}
            Command::Diagnose => {
                let s = state.as_ref().expect("checked");
                let (api, session, out) = (s.api.clone(), s.session.clone(), out.clone());
                let name = cfg.device_name.clone();
                tokio::spawn(async move {
                    let checks = crate::doctor::run(&session, &name, &api).await;
                    out.send(Event::Diagnostics(checks));
                });
            }
            Command::TokenInfo => {
                let tokens = state.as_ref().expect("checked").api.tokens().clone();
                let out = out.clone();
                tokio::spawn(async move { out.send(Event::TokenInfo(tokens.info().await)) });
            }
            Command::RefreshToken => {
                let tokens = state.as_ref().expect("checked").api.tokens().clone();
                let out = out.clone();
                tokio::spawn(async move {
                    match tokens.force_refresh().await {
                        Ok(info) => {
                            out.send(Event::TokenInfo(info));
                            out.send(Event::Info("Access token refreshed".into()));
                        }
                        Err(e) => {
                            out.send(Event::TokenInfo(tokens.info().await));
                            out.err("Refreshing token", e);
                        }
                    }
                });
            }
            Command::Devices => {
                let s = state.as_ref().expect("checked");
                let (api, out) = (s.api.clone(), out.clone());
                let (id, name) = (s.session.device_id().to_string(), cfg.device_name.clone());
                tokio::spawn(async move {
                    match api.devices(&id, &name).await {
                        Ok(d) => out.send(Event::Devices(d)),
                        Err(e) => out.err("Loading devices", e),
                    }
                });
            }
            Command::Lyrics(track) => {
                let session = state.as_ref().expect("checked").session.clone();
                let out = out.clone();
                tokio::spawn(async move {
                    let result = crate::lyrics::fetch(&session, &track)
                        .await
                        .map_err(|e| format!("{e:#}"));
                    out.send(Event::Lyrics {
                        uri: track.uri,
                        result,
                    });
                });
            }
            cmd => {
                let s = state.as_ref().expect("checked");
                let ctx = Ctx {
                    device_id: s.session.device_id().to_string(),
                    device_name: cfg.device_name.clone(),
                    player: engine.player.clone(),
                };
                tokio::spawn(handle(s.api.clone(), cmd, out.clone(), ctx));
            }
        }
    }
}

fn dir_size(dir: &std::path::Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

fn clear_dir(dir: &std::path::Path) -> std::io::Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir)
}

async fn send_cache_sizes(paths: &Paths, out: &Out) {
    let (art, audio) = (paths.art_dir(), paths.audio_dir());
    if let Ok((art, audio)) =
        tokio::task::spawn_blocking(move || (dir_size(&art), dir_size(&audio))).await
    {
        out.send(Event::CacheSizes { art, audio });
    }
}

async fn finish_login(
    session: librespot_core::Session,
    tokens: WebTokens,
    cfg: &AppConfig,
    out: &Out,
    engine: &Engine,
    live: &LiveApi,
) -> Option<LoggedIn> {
    let player = engine.player.clone()?;
    let _ = cfg;
    let api = WebApi::new(Arc::new(tokens));
    live.send_replace(Some(api.clone()));
    let (user, user_id) = tokio::join!(api.display_name(), api.user_id());
    let user = user.unwrap_or_else(|e| {
        tracing::warn!("profile: {e:#}");
        session.username()
    });
    out.send(Event::LoggedIn {
        user,
        user_id: user_id.unwrap_or_else(|_| session.username()),
        player,
    });

    // Prefetch sidebar + home.
    tokio::spawn(handle(
        api.clone(),
        Command::LoadHome,
        out.clone(),
        Ctx::default(),
    ));
    {
        // So the UI can show the "authorize your client ID" banner.
        let (tokens, out) = (api.tokens().clone(), out.clone());
        tokio::spawn(async move {
            let _ = tokens.access_token().await;
            out.send(Event::TokenInfo(tokens.info().await));
        });
    }
    Some(LoggedIn { api, session })
}

/// Execute a player request that needs the Web API.
async fn web_command(api: WebApi, cmd: WebCommand, player: Option<PlayerHandle>, out: Out) {
    match cmd {
        WebCommand::Enqueue(uri) => {
            if let Err(e) = api.add_to_queue(&uri).await {
                out.err("Adding to queue", e);
            }
        }
        WebCommand::Remote(c) => {
            if let Err(e) = api.remote(c).await {
                out.err("Controlling device", e);
            }
            // Pick up the new state quickly.
            tokio::time::sleep(Duration::from_millis(600)).await;
            if let (Some(p), Ok(r)) = (player, api.playback().await) {
                p.send(PlayerCommand::Remote(r));
            }
        }
    }
}

/// Follow playback on other Connect devices (so the now-playing bar and
/// controls work when your phone is playing). Polls only while Nocturne
/// itself isn't the active player.
async fn poll_remote(
    mut api: watch::Receiver<Option<WebApi>>,
    player: watch::Receiver<Option<PlayerHandle>>,
) {
    loop {
        let (Some(a), Some(p)) = (api.borrow().clone(), player.borrow().clone()) else {
            if api.changed().await.is_err() {
                return;
            }
            continue;
        };
        let snap = p.snapshot();
        let local = snap.remote_device.is_none() && snap.status != Status::Stopped;
        let delay = if local {
            Duration::from_secs(5)
        } else {
            match a.playback().await {
                Ok(r) => {
                    let active = r.is_some();
                    p.send(PlayerCommand::Remote(r));
                    Duration::from_secs(if active { 4 } else { 15 })
                }
                Err(e) => {
                    tracing::debug!("playback poll: {e:#}");
                    Duration::from_secs(30)
                }
            }
        };
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = api.changed() => {}
        }
    }
}

async fn check_library(api: &WebApi, uris: &[String], out: &Out) {
    match api.library_contains(uris).await {
        Ok(v) => out.send(Event::Library(v)),
        Err(e) => tracing::debug!("library check: {e:#}"),
    }
}

/// Extra context some commands need.
#[derive(Default)]
struct Ctx {
    device_id: String,
    device_name: String,
    player: Option<PlayerHandle>,
}

async fn handle(api: WebApi, cmd: Command, out: Out, ctx: Ctx) {
    match cmd {
        Command::LoadHome => {
            let (pl, recent) = tokio::join!(api.playlists(), api.recently_played());
            match pl {
                Ok(p) => out.send(Event::Playlists(p)),
                Err(e) => out.err("Loading playlists", e),
            }
            match recent {
                Ok(t) => out.send(Event::Tracks {
                    key: ListKey::Recent,
                    total: Some(t.len() as u32),
                    tracks: t,
                    append: false,
                    done: true,
                }),
                Err(e) => out.err("Loading recently played", e),
            }
        }
        Command::LoadList(key, src) => {
            let mut first = true;
            let mut uris: Vec<String> = Vec::new();
            let mut page = |tracks: Vec<Track>, total: Option<u32>| {
                uris.extend(tracks.iter().map(|t| t.uri.clone()));
                out.send(Event::Tracks {
                    key: key.clone(),
                    tracks,
                    append: !first,
                    total,
                    done: false,
                });
                first = false;
            };
            let res = match (&key, src) {
                (ListKey::Liked, _) => api.liked_tracks(&mut page).await,
                (ListKey::Playlist(id), _) => api.playlist_tracks(id, &mut page).await,
                (ListKey::Album(_), ListSource::Album(a)) => {
                    api.album_tracks(&a).await.map(|t| page(t, None))
                }
                (ListKey::Artist(_), ListSource::ArtistName(n)) => {
                    api.artist_tracks(&n).await.map(|t| page(t, None))
                }
                (ListKey::Recent, _) => api.recently_played().await.map(|t| page(t, None)),
                (ListKey::Show(_), ListSource::Show(s)) => api.show_episodes(&s, &mut page).await,
                _ => Ok(()),
            };
            if first {
                // Nothing delivered: send an empty first page so the view resets.
                out.send(Event::Tracks {
                    key: key.clone(),
                    tracks: vec![],
                    append: false,
                    total: Some(0),
                    done: false,
                });
            }
            out.send(Event::Tracks {
                key: key.clone(),
                tracks: vec![],
                append: true,
                total: None,
                done: true,
            });
            if let Err(e) = res {
                out.err("Loading tracks", e);
            }
            // Heart state for the rows (Liked Songs are liked by definition).
            if key != ListKey::Liked && !uris.is_empty() {
                check_library(&api, &uris, &out).await;
            }
        }
        Command::Search(q) => match api.search(&q).await {
            Ok(r) => {
                let uris: Vec<String> = r.tracks.iter().map(|t| t.uri.clone()).collect();
                out.send(Event::Search(r));
                check_library(&api, &uris, &out).await;
            }
            Err(e) => out.err("Search", e),
        },
        Command::CheckLibrary(uris) => check_library(&api, &uris, &out).await,
        Command::SetInLibrary { uri, on } => match api.set_in_library(&uri, on).await {
            Ok(()) => {
                if uri.starts_with("spotify:show:") {
                    if let Ok(s) = api.saved_shows().await {
                        out.send(Event::Shows(s));
                    }
                } else if let Some(id) = uri.strip_prefix("spotify:playlist:") {
                    out.send(Event::PlaylistRemoved(id.to_string()));
                    out.send(Event::Info("Playlist removed".into()));
                }
            }
            Err(e) => {
                // Undo the UI's optimistic change.
                out.send(Event::Library(vec![(uri, !on)]));
                out.err("Updating your library", e);
            }
        },
        Command::LoadQueue => match api.queue().await {
            Ok(q) => out.send(Event::Queue(q)),
            Err(e) => out.err("Loading queue", e),
        },
        Command::LoadShows => match api.saved_shows().await {
            Ok(s) => out.send(Event::Shows(s)),
            Err(e) => out.err("Loading podcasts", e),
        },
        Command::RemoveFromPlaylist { playlist_id, uris } => {
            match api.remove_from_playlist(&playlist_id, &uris).await {
                Ok(()) => {
                    out.send(Event::PlaylistChanged(playlist_id));
                    out.send(Event::Info("Removed from playlist".into()));
                }
                Err(e) => {
                    out.send(Event::PlaylistChanged(playlist_id));
                    out.err("Removing from playlist", e);
                }
            }
        }
        Command::EditPlaylist {
            playlist_id,
            name,
            description,
            public,
        } => {
            match api
                .edit_playlist(&playlist_id, Some(name), description, Some(public))
                .await
            {
                Ok(()) => {
                    out.send(Event::Info("Playlist updated".into()));
                    if let Ok(pl) = api.playlists().await {
                        out.send(Event::Playlists(pl));
                    }
                }
                Err(e) => out.err("Editing playlist", e),
            }
        }
        Command::Transfer { id, name } => match api.transfer(&id).await {
            Ok(()) => {
                out.send(Event::Info(format!("Playing on {name}")));
                tokio::time::sleep(Duration::from_millis(1200)).await;
                if let Some(p) = &ctx.player {
                    let r = api.playback().await.ok().flatten();
                    p.send(PlayerCommand::Remote(r));
                }
                if let Ok(d) = api.devices(&ctx.device_id, &ctx.device_name).await {
                    out.send(Event::Devices(d));
                }
            }
            Err(e) => out.err(&format!("Switching to {name}"), e),
        },
        Command::CreatePlaylist {
            name,
            description,
            public,
            add,
        } => match api.create_playlist(&name, &description, public).await {
            Ok(p) => {
                let mut msg = format!("Created “{}”", p.name);
                if !add.is_empty() {
                    match api.add_to_playlist(&p.id, &add).await {
                        Ok(()) => msg = format!("Created “{}” with {} song(s)", p.name, add.len()),
                        Err(e) => out.err("Adding songs", e),
                    }
                }
                out.send(Event::PlaylistCreated(p));
                out.send(Event::Info(msg));
                if let Ok(pl) = api.playlists().await {
                    out.send(Event::Playlists(pl));
                }
            }
            Err(e) => out.err("Creating playlist", e),
        },
        Command::AddToPlaylist {
            playlist_id,
            playlist_name,
            uris,
        } => match api.add_to_playlist(&playlist_id, &uris).await {
            Ok(()) => {
                out.send(Event::PlaylistChanged(playlist_id));
                out.send(Event::Info(if uris.len() == 1 {
                    format!("Added to “{playlist_name}”")
                } else {
                    format!("Added {} songs to “{playlist_name}”", uris.len())
                }));
            }
            Err(e) => out.err("Adding to playlist", e),
        },
        _ => {}
    }
}
