//! Playback actor built on librespot's Spotify Connect engine (`Spirc`).
//!
//! Nocturne is a real Connect device: it shows up in Spotify on your phone or
//! other computers, which can control it, and playback can move between
//! devices. Spirc owns the queue, shuffle, repeat and volume (synced with
//! Spotify's servers); this actor wraps it, turns player events into a
//! [`Snapshot`] on a `watch` channel, and forwards commands that need the Web
//! API (add to queue, controlling *another* device) to the backend.

mod mixer;
use mixer as curve_mixer;
pub use mixer::set_curve as set_volume_curve;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use librespot_connect::{
    ConnectConfig, LoadContextOptions, LoadRequest, LoadRequestOptions, Options, PlayingTrack,
    Spirc,
};
use librespot_core::{Session, SessionConfig, authentication::Credentials, config::DeviceType};
use librespot_metadata::audio::{AudioItem, UniqueFields};
use librespot_playback::{
    audio_backend,
    config::{AudioFormat, Bitrate as LsBitrate, PlayerConfig},
    mixer::Mixer,
    player::{Player, PlayerEvent},
};
use tokio::sync::{mpsc, oneshot, watch};

use crate::api::model::{Artist, Track, Tracks};
use crate::config::{AppConfig, Bitrate, Paths};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn cycle(self) -> Self {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

pub enum PlayerCommand {
    /// Play `tracks[start]` here. With `context_uri` (playlist/album/liked
    /// songs) Spotify plays the real context; otherwise `tracks` becomes the queue.
    PlayContext {
        tracks: Tracks,
        start: usize,
        context: Option<String>,
        context_uri: Option<String>,
    },
    Enqueue(Track),
    /// Replace what's playing with `tracks`, starting at `start`. With
    /// `keep_position` the current track continues where it is (used for
    /// queue edits).
    SetQueue {
        tracks: Vec<Track>,
        start: usize,
        keep_position: bool,
    },
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Prev,
    /// Absolute position in ms.
    Seek(u32),
    /// Relative seek in ms.
    SeekBy(i64),
    /// 0.0 – 1.0
    SetVolume(f32),
    SetShuffle(bool),
    ToggleShuffle,
    SetRepeat(Repeat),
    CycleRepeat,
    /// Playback state of another active device (from Web API polling).
    Remote(Option<RemoteState>),
    /// Logout: take the Connect device offline.
    Disconnect,
    /// Re-login: rebuild the engine with new credentials; replies with the
    /// new session.
    Reconnect(Credentials, oneshot::Sender<Result<Session, String>>),
}

/// What another Connect device is playing.
#[derive(Debug, Clone)]
pub struct RemoteState {
    pub device_name: String,
    pub device_id: String,
    pub track: Option<Track>,
    pub playing: bool,
    pub position_ms: u32,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub volume: Option<f32>,
}

/// Commands the actor can't do itself; executed by the backend via Web API.
#[derive(Debug)]
pub enum WebCommand {
    /// Add to the active device's queue.
    Enqueue(String),
    /// Control the remote active device.
    Remote(RemoteCommand),
}

#[derive(Debug, Clone, Copy)]
pub enum RemoteCommand {
    Play,
    Pause,
    Next,
    Prev,
    Seek(u32),
    Volume(f32),
    Shuffle(bool),
    Repeat(Repeat),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Stopped,
    Loading,
    Playing,
    Paused,
}

/// Everything the UI and MPRIS need to render playback state.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub track: Option<Track>,
    pub status: Status,
    /// Position at `updated`.
    pub position_ms: u32,
    pub updated: Instant,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub has_next: bool,
    pub has_prev: bool,
    pub context: Option<String>,
    /// Set when another Connect device is playing (its name).
    pub remote_device: Option<String>,
    pub error: Option<String>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            track: None,
            status: Status::Stopped,
            position_ms: 0,
            updated: Instant::now(),
            volume: 0.5,
            shuffle: false,
            repeat: Repeat::Off,
            has_next: false,
            has_prev: false,
            context: None,
            remote_device: None,
            error: None,
        }
    }
}

impl Snapshot {
    /// Interpolated current position.
    pub fn position_now(&self) -> u32 {
        let mut p = self.position_ms;
        if self.status == Status::Playing {
            p = p.saturating_add(self.updated.elapsed().as_millis() as u32);
        }
        match &self.track {
            Some(t) => p.min(t.duration_ms),
            None => p,
        }
    }
}

/// Cheap, clonable handle to the playback actor.
#[derive(Clone)]
pub struct PlayerHandle {
    tx: mpsc::UnboundedSender<PlayerCommand>,
    state: watch::Receiver<Snapshot>,
}

impl PlayerHandle {
    /// Non-blocking; safe to call from the UI thread.
    pub fn send(&self, cmd: PlayerCommand) {
        let _ = self.tx.send(cmd);
    }
    pub fn state(&self) -> watch::Receiver<Snapshot> {
        self.state.clone()
    }
    pub fn snapshot(&self) -> Snapshot {
        self.state.borrow().clone()
    }
    /// Rebuild the engine with new credentials (after re-login).
    pub async fn reconnect(&self, creds: Credentials) -> Result<Session> {
        let (tx, rx) = oneshot::channel();
        self.send(PlayerCommand::Reconnect(creds, tx));
        rx.await
            .map_err(|_| anyhow!("player stopped"))?
            .map_err(|e| anyhow!(e))
    }
}

pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Everything tied to one session: rebuilt on re-login / reconnect.
struct Engine {
    spirc: Spirc,
    player: Arc<Player>,
    session: Session,
    events: mpsc::UnboundedReceiver<PlayerEvent>,
    /// Fires when the Spirc task ends (session lost, logout, …).
    done: oneshot::Receiver<()>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.spirc.shutdown();
        self.player.stop();
    }
}

async fn build_engine(creds: Credentials, cfg: &AppConfig, paths: &Paths) -> Result<Engine> {
    let cache = crate::auth::librespot_cache(paths, cfg)?;
    let initial_volume = cache.volume().unwrap_or(u16::MAX / 2);
    let session = Session::new(SessionConfig::default(), Some(cache));

    curve_mixer::set_curve(cfg.volume_curve);
    let mixer: Arc<dyn Mixer> = Arc::new(curve_mixer::CurveMixer::new(initial_volume));

    let backend = audio_backend::find(cfg.audio_backend.clone())
        .ok_or_else(|| anyhow!("unknown audio backend {:?}", cfg.audio_backend))?;
    let pconf = PlayerConfig {
        bitrate: match cfg.bitrate {
            Bitrate::Low => LsBitrate::Bitrate96,
            Bitrate::Normal => LsBitrate::Bitrate160,
            Bitrate::High => LsBitrate::Bitrate320,
        },
        normalisation: cfg.normalisation,
        position_update_interval: Some(Duration::from_secs(5)),
        ..Default::default()
    };
    let player = Player::new(pconf, session.clone(), mixer.get_soft_volume(), move || {
        backend(None, AudioFormat::default())
    });
    let events = player.get_player_event_channel();

    let connect = ConnectConfig {
        name: cfg.device_name.clone(),
        device_type: DeviceType::Computer,
        initial_volume,
        ..Default::default()
    };
    // Connects the session (and stores reusable credentials in the cache).
    let (spirc, task) = tokio::time::timeout(
        Duration::from_secs(30),
        Spirc::new(connect, session.clone(), creds, player.clone(), mixer),
    )
    .await
    .map_err(|_| anyhow!("timed out connecting to Spotify"))?
    .map_err(|e| anyhow!("connecting to Spotify: {e}"))?;
    tracing::info!(
        "Spotify Connect device {:?} online as {}",
        cfg.device_name,
        session.username()
    );

    let (done_tx, done) = oneshot::channel();
    tokio::spawn(async move {
        task.await;
        let _ = done_tx.send(());
    });
    Ok(Engine {
        spirc,
        player,
        session,
        events,
        done,
    })
}

/// Connect to Spotify and start the actor. Returns the handle and the session.
pub async fn spawn(
    creds: Credentials,
    cfg: &AppConfig,
    paths: &Paths,
    wake: Waker,
    web: mpsc::UnboundedSender<WebCommand>,
) -> Result<(PlayerHandle, Session)> {
    let engine = build_engine(creds, cfg, paths).await?;
    let session = engine.session.clone();
    let volume = engine.player_volume_hint(paths, cfg);

    let (tx, rx) = mpsc::unbounded_channel();
    let (state_tx, state_rx) = watch::channel(Snapshot {
        volume,
        ..Default::default()
    });
    let actor = Actor {
        engine: Some(engine),
        cfg: cfg.clone(),
        paths: paths.clone(),
        state: state_tx,
        wake,
        web,
        known: HashMap::new(),
        local_active: false,
    };
    tokio::spawn(actor.run(rx));
    Ok((
        PlayerHandle {
            tx,
            state: state_rx,
        },
        session,
    ))
}

impl Engine {
    fn player_volume_hint(&self, paths: &Paths, cfg: &AppConfig) -> f32 {
        crate::auth::librespot_cache(paths, cfg)
            .ok()
            .and_then(|c| c.volume())
            .map_or(0.5, |v| v as f32 / u16::MAX as f32)
    }
}

struct Actor {
    engine: Option<Engine>,
    cfg: AppConfig,
    paths: Paths,
    state: watch::Sender<Snapshot>,
    wake: Waker,
    web: mpsc::UnboundedSender<WebCommand>,
    /// Rich metadata (album id, art) for tracks we started, by URI.
    known: HashMap<String, Track>,
    /// This device is the active Connect device.
    local_active: bool,
}

impl Actor {
    async fn run(mut self, mut cmds: mpsc::UnboundedReceiver<PlayerCommand>) {
        loop {
            // Borrow the engine's channels for this iteration only.
            let next = match self.engine.as_mut() {
                Some(e) => tokio::select! {
                    c = cmds.recv() => Next::Cmd(c),
                    Some(ev) = e.events.recv() => Next::Event(ev),
                    _ = &mut e.done => Next::EngineDone,
                },
                None => Next::Cmd(cmds.recv().await),
            };
            match next {
                Next::Cmd(Some(c)) => self.handle_cmd(c).await,
                Next::Cmd(None) => break,
                Next::Event(ev) => self.handle_event(ev),
                Next::EngineDone => self.engine_lost().await,
            }
        }
        tracing::info!("player actor stopped");
    }

    fn update(&self, f: impl FnOnce(&mut Snapshot)) {
        self.state.send_modify(|s| {
            f(s);
            s.has_next = s.track.is_some();
            s.has_prev = s.track.is_some();
        });
        (self.wake)();
    }

    fn spirc(&self) -> Option<&Spirc> {
        self.engine.as_ref().map(|e| &e.spirc)
    }

    /// The Spirc task ended: the session dropped. Reconnect with cached creds.
    async fn engine_lost(&mut self) {
        tracing::warn!("Spotify Connect session ended; reconnecting");
        self.engine = None;
        self.local_active = false;
        self.update(|s| s.status = Status::Stopped);
        for attempt in 1..=5u32 {
            tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
            let creds = crate::auth::librespot_cache(&self.paths, &self.cfg)
                .ok()
                .and_then(|c| c.credentials());
            let Some(creds) = creds else { break };
            match build_engine(creds, &self.cfg, &self.paths).await {
                Ok(e) => {
                    self.engine = Some(e);
                    self.update(|s| s.error = None);
                    return;
                }
                Err(e) => tracing::warn!("reconnect attempt {attempt} failed: {e:#}"),
            }
        }
        self.update(|s| {
            s.error = Some("Lost connection to Spotify — log in again in Settings".into())
        });
    }

    fn is_remote(&self) -> bool {
        !self.local_active && self.state.borrow().remote_device.is_some()
    }

    fn remote(&self, c: RemoteCommand) {
        let _ = self.web.send(WebCommand::Remote(c));
    }

    async fn handle_cmd(&mut self, cmd: PlayerCommand) {
        let snap = self.state.borrow().clone();
        let remote = self.is_remote();
        match cmd {
            PlayerCommand::PlayContext {
                tracks,
                start,
                context,
                context_uri,
            } => {
                let Some(first) = tracks.get(start).cloned() else {
                    return;
                };
                for t in tracks.iter() {
                    self.known.insert(t.uri.clone(), t.clone());
                }
                let Some(spirc) = self.spirc() else { return };
                // Take over as the active device, then load.
                let _ = spirc.activate();
                let options = LoadRequestOptions {
                    start_playing: true,
                    seek_to: 0,
                    context_options: Some(LoadContextOptions::Options(Options {
                        shuffle: snap.shuffle,
                        repeat: snap.repeat == Repeat::All,
                        repeat_track: snap.repeat == Repeat::One,
                    })),
                    playing_track: None,
                };
                let username = self
                    .engine
                    .as_ref()
                    .map(|e| e.session.username())
                    .unwrap_or_default();
                let req = match context_uri {
                    Some(uri) => {
                        let uri = if uri == LIKED_SONGS {
                            format!("spotify:user:{username}:collection")
                        } else {
                            uri
                        };
                        LoadRequest::from_context_uri(
                            uri,
                            LoadRequestOptions {
                                playing_track: Some(PlayingTrack::Uri(first.uri.clone())),
                                ..options
                            },
                        )
                    }
                    None => {
                        let uris: Vec<String> = tracks
                            .iter()
                            .filter(|t| t.playable)
                            .map(|t| t.uri.clone())
                            .collect();
                        let idx = uris.iter().position(|u| *u == first.uri).unwrap_or(0) as u32;
                        LoadRequest::from_tracks(
                            uris,
                            LoadRequestOptions {
                                playing_track: Some(PlayingTrack::Index(idx)),
                                ..options
                            },
                        )
                    }
                };
                if let Some(spirc) = self.spirc() {
                    let _ = spirc.load(req);
                }
                self.update(|s| {
                    s.track = Some(first);
                    s.status = Status::Loading;
                    s.position_ms = 0;
                    s.updated = Instant::now();
                    s.context = context;
                    s.remote_device = None;
                    s.error = None;
                });
            }
            PlayerCommand::SetQueue {
                tracks,
                start,
                keep_position,
            } => {
                if !self.local_active {
                    self.update(|s| {
                        s.error =
                            Some("Queue editing works while Nocturne is the device playing".into())
                    });
                    return;
                }
                let tracks: Vec<Track> = tracks.into_iter().filter(|t| t.playable).collect();
                let Some(first) = tracks.get(start).cloned() else {
                    return;
                };
                for t in &tracks {
                    self.known.insert(t.uri.clone(), t.clone());
                }
                let seek_to = if keep_position {
                    snap.position_now()
                } else {
                    0
                };
                let req = LoadRequest::from_tracks(
                    tracks.iter().map(|t| t.uri.clone()).collect(),
                    LoadRequestOptions {
                        start_playing: !(keep_position && snap.status == Status::Paused),
                        seek_to,
                        context_options: Some(LoadContextOptions::Options(Options {
                            shuffle: false,
                            repeat: snap.repeat == Repeat::All,
                            repeat_track: snap.repeat == Repeat::One,
                        })),
                        playing_track: Some(PlayingTrack::Index(start as u32)),
                    },
                );
                if let Some(s) = self.spirc() {
                    let _ = s.load(req);
                }
                self.update(|s| {
                    s.track = Some(first);
                    s.shuffle = false;
                    s.position_ms = seek_to;
                    s.updated = Instant::now();
                });
            }
            PlayerCommand::Enqueue(t) => {
                self.known.insert(t.uri.clone(), t.clone());
                let _ = self.web.send(WebCommand::Enqueue(t.uri));
            }
            PlayerCommand::PlayPause if remote => self.remote(if snap.status == Status::Playing {
                RemoteCommand::Pause
            } else {
                RemoteCommand::Play
            }),
            PlayerCommand::Play if remote => self.remote(RemoteCommand::Play),
            PlayerCommand::Pause | PlayerCommand::Stop if remote => {
                self.remote(RemoteCommand::Pause)
            }
            PlayerCommand::Next if remote => self.remote(RemoteCommand::Next),
            PlayerCommand::Prev if remote => self.remote(RemoteCommand::Prev),
            PlayerCommand::Seek(ms) if remote => {
                self.remote(RemoteCommand::Seek(ms));
                self.set_pos(ms);
            }
            PlayerCommand::SeekBy(d) if remote => {
                let ms = self.seek_target(&snap, d);
                self.remote(RemoteCommand::Seek(ms));
                self.set_pos(ms);
            }
            PlayerCommand::SetVolume(v) if remote => {
                let v = v.clamp(0.0, 1.0);
                self.remote(RemoteCommand::Volume(v));
                self.update(|s| s.volume = v);
            }
            PlayerCommand::SetShuffle(on) if remote => self.remote(RemoteCommand::Shuffle(on)),
            PlayerCommand::ToggleShuffle if remote => {
                self.remote(RemoteCommand::Shuffle(!snap.shuffle))
            }
            PlayerCommand::SetRepeat(r) if remote => self.remote(RemoteCommand::Repeat(r)),
            PlayerCommand::CycleRepeat if remote => {
                self.remote(RemoteCommand::Repeat(snap.repeat.cycle()))
            }

            // Nothing playing anywhere: resume your last Spotify session here.
            PlayerCommand::PlayPause | PlayerCommand::Play if !self.local_active => {
                if let Some(s) = self.spirc() {
                    let _ = s.transfer(None);
                }
                self.update(|s| s.status = Status::Loading);
            }
            PlayerCommand::PlayPause => {
                if let Some(s) = self.spirc() {
                    let _ = if snap.status == Status::Playing {
                        s.pause()
                    } else {
                        s.play()
                    };
                }
            }
            PlayerCommand::Play => {
                if let Some(s) = self.spirc() {
                    let _ = s.play();
                }
            }
            PlayerCommand::Pause | PlayerCommand::Stop => {
                if let Some(s) = self.spirc() {
                    let _ = s.pause();
                }
            }
            PlayerCommand::Next => {
                if let Some(s) = self.spirc() {
                    let _ = s.next();
                }
            }
            PlayerCommand::Prev => {
                if let Some(s) = self.spirc() {
                    let _ = s.prev();
                }
            }
            PlayerCommand::Seek(ms) => {
                if let Some(s) = self.spirc() {
                    let _ = s.set_position_ms(ms);
                }
                self.set_pos(ms);
            }
            PlayerCommand::SeekBy(d) => {
                let ms = self.seek_target(&snap, d);
                if let Some(s) = self.spirc() {
                    let _ = s.set_position_ms(ms);
                }
                self.set_pos(ms);
            }
            PlayerCommand::SetVolume(v) => {
                let v = v.clamp(0.0, 1.0);
                if let Some(s) = self.spirc() {
                    let _ = s.set_volume((v * u16::MAX as f32).round() as u16);
                }
                self.update(|s| s.volume = v);
            }
            PlayerCommand::SetShuffle(on) => self.set_shuffle(on),
            PlayerCommand::ToggleShuffle => self.set_shuffle(!snap.shuffle),
            PlayerCommand::SetRepeat(r) => self.set_repeat(r),
            PlayerCommand::CycleRepeat => self.set_repeat(snap.repeat.cycle()),
            PlayerCommand::Remote(r) => self.apply_remote(r),
            PlayerCommand::Disconnect => {
                self.engine = None;
                self.local_active = false;
                self.update(|s| {
                    *s = Snapshot {
                        volume: s.volume,
                        ..Default::default()
                    }
                });
            }
            PlayerCommand::Reconnect(creds, reply) => {
                self.engine = None; // drop → shuts down the old Spirc
                self.local_active = false;
                match build_engine(creds, &self.cfg, &self.paths).await {
                    Ok(e) => {
                        let _ = reply.send(Ok(e.session.clone()));
                        self.engine = Some(e);
                        self.update(|s| {
                            s.status = Status::Stopped;
                            s.error = None;
                        });
                    }
                    Err(e) => {
                        let _ = reply.send(Err(format!("{e:#}")));
                    }
                }
            }
        }
    }

    fn seek_target(&self, snap: &Snapshot, delta: i64) -> u32 {
        let dur = snap.track.as_ref().map_or(0, |t| t.duration_ms) as i64;
        (snap.position_now() as i64 + delta).clamp(0, dur.max(0)) as u32
    }

    fn set_shuffle(&self, on: bool) {
        if let Some(s) = self.spirc() {
            let _ = s.shuffle(on);
        }
        self.update(|s| s.shuffle = on);
    }

    fn set_repeat(&self, r: Repeat) {
        if let Some(s) = self.spirc() {
            let _ = s.repeat(r == Repeat::All);
            let _ = s.repeat_track(r == Repeat::One);
        }
        self.update(|s| s.repeat = r);
    }

    fn set_pos(&self, ms: u32) {
        self.update(|s| {
            s.position_ms = ms;
            s.updated = Instant::now();
        });
    }

    fn apply_remote(&mut self, r: Option<RemoteState>) {
        if self.local_active {
            return; // we're the one playing
        }
        let own_id = self
            .engine
            .as_ref()
            .map(|e| e.session.device_id().to_string());
        let r = r.filter(|r| {
            own_id.as_deref() != Some(r.device_id.as_str()) && r.device_name != self.cfg.device_name
        });
        match r {
            Some(r) => self.update(|s| {
                s.remote_device = Some(r.device_name);
                s.track = r.track;
                s.status = if r.playing {
                    Status::Playing
                } else {
                    Status::Paused
                };
                s.position_ms = r.position_ms;
                s.updated = Instant::now();
                s.shuffle = r.shuffle;
                s.repeat = r.repeat;
                if let Some(v) = r.volume {
                    s.volume = v;
                }
            }),
            None => {
                if self.state.borrow().remote_device.is_some() {
                    self.update(|s| {
                        s.remote_device = None;
                        s.status = Status::Stopped;
                    });
                }
            }
        }
    }

    fn track_from_item(&self, item: &AudioItem) -> Track {
        let mut covers: Vec<_> = item.covers.iter().collect();
        covers.sort_by_key(|c| c.width);
        let pick = |min: i32| {
            covers
                .iter()
                .find(|c| c.width >= min)
                .or(covers.last())
                .map(|c| c.url.clone())
        };
        let (artists, album) = match &item.unique_fields {
            UniqueFields::Track { artists, album, .. } => (
                artists
                    .0
                    .iter()
                    .map(|a| Artist {
                        id: a.id.to_id().ok(),
                        name: a.name.clone(),
                    })
                    .collect(),
                album.clone(),
            ),
            UniqueFields::Episode { show_name, .. } => (
                vec![Artist {
                    id: None,
                    name: show_name.clone(),
                }],
                String::new(),
            ),
            UniqueFields::Local { artists, album, .. } => (
                artists
                    .iter()
                    .map(|a| Artist {
                        id: None,
                        name: a.clone(),
                    })
                    .collect(),
                album.clone().unwrap_or_default(),
            ),
        };
        let fresh = Track {
            uri: item.uri.clone(),
            name: item.name.clone(),
            artists,
            album,
            album_id: None,
            duration_ms: item.duration_ms,
            art_small: pick(64),
            art_large: pick(300),
            playable: true,
        };
        // Prefer the richer Web API metadata (album id) when we have it.
        match self.known.get(&item.uri) {
            Some(k) => Track {
                duration_ms: fresh.duration_ms,
                ..k.clone()
            },
            None => fresh,
        }
    }

    fn handle_event(&mut self, ev: PlayerEvent) {
        match ev {
            PlayerEvent::TrackChanged { audio_item } => {
                let t = self.track_from_item(&audio_item);
                self.update(|s| {
                    s.track = Some(t);
                    s.remote_device = None;
                });
            }
            PlayerEvent::Loading { position_ms, .. } => {
                self.local_active = true;
                self.update(|s| {
                    s.status = Status::Loading;
                    s.position_ms = position_ms;
                    s.updated = Instant::now();
                    s.remote_device = None;
                });
            }
            PlayerEvent::Playing { position_ms, .. } => {
                self.local_active = true;
                self.update(|s| {
                    s.status = Status::Playing;
                    s.position_ms = position_ms;
                    s.updated = Instant::now();
                    s.remote_device = None;
                });
            }
            PlayerEvent::Paused { position_ms, .. } => {
                self.local_active = true;
                self.update(|s| {
                    s.status = Status::Paused;
                    s.position_ms = position_ms;
                    s.updated = Instant::now();
                });
            }
            PlayerEvent::Stopped { .. } => {
                self.local_active = false;
                self.update(|s| s.status = Status::Stopped);
            }
            PlayerEvent::Seeked { position_ms, .. }
            | PlayerEvent::PositionCorrection { position_ms, .. }
            | PlayerEvent::PositionChanged { position_ms, .. } => self.set_pos(position_ms),
            PlayerEvent::VolumeChanged { volume } => {
                if let Some(c) = self.engine.as_ref().and_then(|e| e.session.cache()) {
                    c.save_volume(volume);
                }
                self.update(|s| s.volume = volume as f32 / u16::MAX as f32);
            }
            PlayerEvent::ShuffleChanged { shuffle } => self.update(|s| s.shuffle = shuffle),
            PlayerEvent::RepeatChanged { context, track } => self.update(|s| {
                s.repeat = if track {
                    Repeat::One
                } else if context {
                    Repeat::All
                } else {
                    Repeat::Off
                }
            }),
            PlayerEvent::Unavailable { track_id, .. } => {
                tracing::warn!("track unavailable: {:?}", track_id.to_uri());
                self.update(|s| s.error = Some("Track unavailable — skipping".into()));
            }
            _ => {}
        }
    }
}

enum Next {
    Cmd(Option<PlayerCommand>),
    Event(PlayerEvent),
    EngineDone,
}

/// Marker `context_uri` for Liked Songs; the actor fills in the username.
pub const LIKED_SONGS: &str = "nocturne:liked";

/// Spotify context URI for a library list, if it has one.
pub fn context_uri_for(key: &crate::backend::ListKey) -> Option<String> {
    use crate::backend::ListKey;
    match key {
        ListKey::Playlist(id) => Some(format!("spotify:playlist:{id}")),
        ListKey::Album(id) => Some(format!("spotify:album:{id}")),
        ListKey::Liked => Some(LIKED_SONGS.into()),
        ListKey::Recent | ListKey::Artist(_) | ListKey::Show(_) => None,
    }
}
