//! MPRIS2 (`org.mpris.MediaPlayer2.nocturne`) so playerctl, waybar and
//! Hyprland keybinds can control playback.
//!
//! `mpris_server::Player` is `!Send`, so it lives on its own thread with a
//! single-threaded runtime + `LocalSet`.

use std::time::Duration;

use mpris_server::{LoopStatus, Metadata, PlaybackStatus, Player, Time, TrackId};

use crate::config::{APP_ID, APP_NAME};
use crate::player::{PlayerCommand, PlayerHandle, Repeat, Snapshot, Status};

/// Start the MPRIS server. `raise` is called when a client asks us to show
/// the window.
pub fn spawn(player: PlayerHandle, raise: impl Fn() + 'static + Send) {
    std::thread::Builder::new()
        .name("mpris".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => return tracing::error!("mpris runtime: {e}"),
            };
            let local = tokio::task::LocalSet::new();
            local.block_on(&rt, async move {
                if let Err(e) = run(player, raise).await {
                    tracing::error!("MPRIS unavailable: {e}");
                }
            });
        })
        .ok();
}

fn status(s: Status) -> PlaybackStatus {
    match s {
        Status::Playing | Status::Loading => PlaybackStatus::Playing,
        Status::Paused => PlaybackStatus::Paused,
        Status::Stopped => PlaybackStatus::Stopped,
    }
}

fn loop_status(r: Repeat) -> LoopStatus {
    match r {
        Repeat::Off => LoopStatus::None,
        Repeat::All => LoopStatus::Playlist,
        Repeat::One => LoopStatus::Track,
    }
}

fn metadata(s: &Snapshot) -> Metadata {
    let Some(t) = &s.track else {
        return Metadata::new();
    };
    // D-Bus object paths only allow [A-Za-z0-9_].
    let id_part: String = t
        .uri
        .rsplit(':')
        .next()
        .unwrap_or("none")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let mut b = Metadata::builder()
        .title(t.name.clone())
        .artist(t.artists.iter().map(|a| a.name.clone()))
        .album(t.album.clone())
        .length(Time::from_millis(t.duration_ms as i64));
    if let Ok(id) = TrackId::try_from(format!("/org/{APP_ID}/track/{id_part}")) {
        b = b.trackid(id);
    }
    if let Some(art) = &t.art_large {
        b = b.art_url(art.clone());
    }
    if let Some(id) = t.uri.strip_prefix("spotify:track:") {
        b = b.url(format!("https://open.spotify.com/track/{id}"));
    }
    b.build()
}

async fn run(handle: PlayerHandle, raise: impl Fn() + 'static) -> mpris_server::zbus::Result<()> {
    let snap = handle.snapshot();
    let player = Player::builder(APP_ID)
        .identity(APP_NAME)
        .desktop_entry(APP_ID)
        .can_play(true)
        .can_pause(true)
        .can_go_next(true)
        .can_go_previous(true)
        .can_seek(true)
        .can_control(true)
        .can_raise(true)
        .volume(snap.volume as f64)
        .build()
        .await?;

    macro_rules! on {
        ($connect:ident, $cmd:expr) => {{
            let h = handle.clone();
            player.$connect(move |_| h.send($cmd));
        }};
    }
    on!(connect_play_pause, PlayerCommand::PlayPause);
    on!(connect_play, PlayerCommand::Play);
    on!(connect_pause, PlayerCommand::Pause);
    on!(connect_stop, PlayerCommand::Stop);
    on!(connect_next, PlayerCommand::Next);
    on!(connect_previous, PlayerCommand::Prev);
    player.connect_raise(move |_| raise());
    {
        let h = handle.clone();
        player.connect_seek(move |_, off| h.send(PlayerCommand::SeekBy(off.as_millis())));
    }
    {
        let h = handle.clone();
        player.connect_set_position(move |_, _, pos| {
            h.send(PlayerCommand::Seek(pos.as_millis().max(0) as u32))
        });
    }
    {
        let h = handle.clone();
        player.connect_set_volume(move |_, v| h.send(PlayerCommand::SetVolume(v as f32)));
    }
    {
        let h = handle.clone();
        player.connect_set_shuffle(move |_, on| h.send(PlayerCommand::SetShuffle(on)));
    }
    {
        let h = handle.clone();
        player.connect_set_loop_status(move |_, l| {
            h.send(PlayerCommand::SetRepeat(match l {
                LoopStatus::None => Repeat::Off,
                LoopStatus::Track => Repeat::One,
                LoopStatus::Playlist => Repeat::All,
            }))
        });
    }

    tokio::task::spawn_local(player.run());

    let mut rx = handle.state();
    let mut last: Option<Snapshot> = None;
    let mut ticker = tokio::time::interval(Duration::from_millis(500));
    loop {
        tokio::select! {
            r = rx.changed() => { if r.is_err() { break; } }
            // Keep `Position` fresh for clients that poll it.
            _ = ticker.tick() => {
                let s = rx.borrow().clone();
                player.set_position(Time::from_millis(s.position_now() as i64));
                continue;
            }
        }
        let s = rx.borrow_and_update().clone();
        let prev = last.as_ref();
        let pos = s.position_now() as i64;
        player.set_position(Time::from_millis(pos));

        let track_changed = prev.map(|p| p.track.as_ref().map(|t| &t.uri))
            != Some(s.track.as_ref().map(|t| &t.uri));
        if track_changed {
            player.set_metadata(metadata(&s)).await?;
        }
        if prev.map(|p| p.status) != Some(s.status) {
            player.set_playback_status(status(s.status)).await?;
        }
        if prev.map(|p| p.shuffle) != Some(s.shuffle) {
            player.set_shuffle(s.shuffle).await?;
        }
        if prev.map(|p| p.repeat) != Some(s.repeat) {
            player.set_loop_status(loop_status(s.repeat)).await?;
        }
        if prev.map(|p| p.volume) != Some(s.volume) {
            player.set_volume(s.volume as f64).await?;
        }
        if prev.map(|p| p.has_next) != Some(s.has_next) {
            player.set_can_go_next(s.has_next).await?;
        }
        // A jump in position (seek) that isn't explained by elapsed time.
        if let Some(p) = prev
            && !track_changed
            && (pos - p.position_now() as i64).abs() > 1500
        {
            player.seeked(Time::from_millis(pos)).await?;
        }
        last = Some(s);
    }
    Ok(())
}
