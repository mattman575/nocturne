//! Nocturne — a minimal, translucent Spotify client for Linux/Wayland.

mod api;
mod auth;
mod backend;
mod config;
mod doctor;
mod lyrics;
mod mpris;
mod player;
mod ui;

use std::sync::Arc;

use anyhow::{Result, anyhow, bail};

use crate::api::model::Track;
use crate::config::{APP_ID, APP_NAME, AppConfig, Paths};
use crate::player::{PlayerCommand, Status};

const USAGE: &str = "\
usage: nocturne              start the app
       nocturne --login      log in via browser (headless) and exit
       nocturne --logout     forget cached credentials
       nocturne --play URI   headless: play one track (spotify:track:…) and exit
       nocturne --authorize  browser consent for your own client_id only
       nocturne --doctor     test login, Web API token and library access

Logs: ~/.cache/nocturne/nocturne.log (overwritten each run)";

fn init_logging(paths: &Paths) {
    use tracing_subscriber::fmt::writer::MakeWriterExt;
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "nocturne=info,librespot=warn".into());
    let log = paths.cache_dir.join("nocturne.log");
    match std::fs::File::create(&log) {
        Ok(file) => tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(std::io::stderr.and(std::sync::Mutex::new(file)))
            .init(),
        Err(_) => tracing_subscriber::fmt().with_env_filter(filter).init(),
    }
}

fn main() -> Result<()> {
    let paths = Paths::resolve()?;
    init_logging(&paths);

    // Both `ring` (librespot) and `aws-lc-rs` (reqwest) end up enabled in
    // rustls, so it can't pick a default provider on its own. Choose one.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let cfg = AppConfig::load(&paths.config_file())?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("nocturne-rt")
        .build()?;

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => run_gui(rt, paths, cfg),
        Some("--login") => rt.block_on(async {
            let (_, warning) =
                auth::login_interactive(&paths, &cfg, auth::LoginCtl::default()).await?;
            if let Some(w) = warning {
                eprintln!("warning: {w}");
            }
            println!(
                "Logged in. Credentials cached in {}",
                paths.cache_dir.display()
            );
            Ok(())
        }),
        Some("--logout") => {
            auth::logout(&paths);
            println!("Cached credentials removed.");
            Ok(())
        }
        Some("--play") => {
            let Some(uri) = args.get(1) else { bail!(USAGE) };
            rt.block_on(play_one(&paths, &cfg, uri))
        }
        Some("--authorize") => rt.block_on(async {
            if auth::authorize_custom_client(&paths, &cfg, auth::LoginCtl::default()).await? {
                println!("Client authorized. Run `nocturne --doctor` to check.");
            } else {
                println!("No client_id set in {}", paths.config_file().display());
            }
            Ok(())
        }),
        Some("--doctor") => rt.block_on(doctor(&paths, &cfg)),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => bail!("unknown argument {other:?}\n{USAGE}"),
    }
}

fn run_gui(rt: tokio::runtime::Runtime, paths: Paths, cfg: AppConfig) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_app_id(APP_ID)
            .with_transparent(true)
            .with_decorations(false)
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };
    let handle = rt.handle().clone();
    let res = eframe::run_native(
        APP_ID,
        options,
        Box::new(move |cc| Ok(Box::new(ui::NocturneApp::new(cc, handle, paths, cfg)))),
    );
    // Don't wait for in-flight network tasks on exit.
    rt.shutdown_background();
    res.map_err(|e| anyhow!("{e}"))
}

/// Log in (cached or browser) and play a single track without the UI.
async fn play_one(paths: &Paths, cfg: &AppConfig, uri: &str) -> Result<()> {
    let creds = match auth::cached_credentials(paths, cfg)? {
        Some(c) => c,
        None => {
            auth::login_interactive(paths, cfg, auth::LoginCtl::default())
                .await?
                .0
        }
    };
    let (web_tx, _web_rx) = tokio::sync::mpsc::unbounded_channel();
    let (player, _session) = player::spawn(creds, cfg, paths, Arc::new(|| {}), web_tx).await?;
    mpris::spawn(player.clone(), || {});
    let track = Track {
        uri: uri.to_string(),
        name: uri.to_string(),
        artists: vec![],
        album: String::new(),
        album_id: None,
        duration_ms: u32::MAX,
        art_small: None,
        art_large: None,
        playable: true,
    };
    player.send(PlayerCommand::PlayContext {
        tracks: Arc::new(vec![track]),
        start: 0,
        context: None,
        context_uri: None,
    });
    let mut state = player.state();
    let mut started = false;
    while state.changed().await.is_ok() {
        let s = state.borrow().clone();
        if let Some(e) = &s.error {
            bail!("{e}");
        }
        match s.status {
            Status::Playing if !started => {
                started = true;
                println!(
                    "▶ playing {uri}  (Ctrl+C to stop; try `playerctl -p {APP_ID} play-pause`)"
                );
            }
            Status::Stopped if started => break,
            _ => {}
        }
    }
    Ok(())
}

/// Headless diagnostics: the same checks as Settings → Diagnostics.
async fn doctor(paths: &Paths, cfg: &AppConfig) -> Result<()> {
    let Some(creds) = auth::cached_credentials(paths, cfg)? else {
        bail!("not logged in — start Nocturne and log in");
    };
    // Bring up the real Connect engine (no playback) so the Connect check is meaningful.
    let (web_tx, _web_rx) = tokio::sync::mpsc::unbounded_channel();
    let (_player, session) = player::spawn(creds, cfg, paths, Arc::new(|| {}), web_tx)
        .await
        .map_err(|e| anyhow!("playback session failed: {e:#}"))?;
    let api = api::WebApi::new(Arc::new(auth::WebTokens::new(session.clone(), paths, cfg)));
    for c in doctor::run(&session, &cfg.device_name, &api).await {
        println!(
            "  {} {}: {}",
            if c.ok { "✓" } else { "✗" },
            c.name,
            c.detail
        );
    }
    Ok(())
}
