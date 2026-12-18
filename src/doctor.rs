//! Connection diagnostics, shared by `nocturne --doctor` and Settings →
//! Diagnostics. Runs the same calls the UI makes and reports each result.

use std::time::Duration;

use librespot_core::Session;

use crate::api::WebApi;
use crate::auth::TokenSource;

#[derive(Debug, Clone)]
pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

fn check<T>(name: &'static str, r: anyhow::Result<T>, ok: impl FnOnce(T) -> String) -> Check {
    match r {
        Ok(v) => Check {
            name,
            ok: true,
            detail: ok(v),
        },
        Err(e) => Check {
            name,
            ok: false,
            detail: format!("{e:#}"),
        },
    }
}

/// Run all checks. `session` is the Connect engine's session.
pub async fn run(session: &Session, device_name: &str, api: &WebApi) -> Vec<Check> {
    let mut out = vec![Check {
        name: "Playback session",
        ok: true,
        detail: format!("connected as {}", session.username()),
    }];

    let tokens = api.tokens();
    let tok = tokens.access_token().await;
    let info = tokens.info().await;
    let src = match info.source {
        Some(TokenSource::CustomClient) => "your client ID",
        Some(TokenSource::DesktopClient) => "shared desktop client",
        Some(TokenSource::Keymaster) => "keymaster fallback",
        None => "none",
    };
    out.push(check("Web API token", tok, |_| format!("from {src}")));
    if let Some(id) = &info.configured_client {
        out.push(Check {
            name: "Your client ID",
            ok: info.custom_authorized,
            detail: if info.custom_authorized {
                format!("{}… authorized", &id[..id.len().min(8)])
            } else {
                "not authorized yet — click Authorize".into()
            },
        });
    }
    if let Some(e) = info.last_error {
        out.push(Check {
            name: "Token refresh",
            ok: false,
            detail: e,
        });
    }

    out.push(check("Profile", api.display_name().await, |n| n));
    out.push(check("Playlists", api.playlists().await, |p| {
        format!("{} found", p.len())
    }));
    let recent = api.recently_played().await;
    let samples: Vec<_> = recent
        .as_ref()
        .map(|t| t.iter().take(5).cloned().collect())
        .unwrap_or_default();
    let recent_uris: Option<Vec<String>> = recent
        .as_ref()
        .ok()
        .map(|t| t.iter().map(|t| t.uri.clone()).collect());
    out.push(check("Recently played", recent, |t| {
        format!("{} tracks", t.len())
    }));
    if let Some(t) = &recent_uris {
        out.push(check("Liked status", api.library_contains(t).await, |v| {
            let n = v.iter().filter(|(_, l)| *l).count();
            format!("{n} of {} recent songs are liked", v.len())
        }));
    }
    let shows = api.saved_shows().await;
    let first_show = shows.as_ref().ok().and_then(|s| s.first().cloned());
    out.push(check("Podcasts", shows, |s| {
        format!("{} followed", s.len())
    }));
    if let Some(sh) = first_show {
        let mut n = 0;
        let r = api.show_episodes(&sh, |e, _| n += e.len()).await;
        out.push(check("Podcast episodes", r, |_| {
            format!("{n} episodes of “{}”", sh.name)
        }));
    }
    out.push(check("Queue", api.queue().await, |q| match q.current {
        Some(c) => format!("“{}” playing, {} up next", c.name, q.next.len()),
        None => "nothing playing".into(),
    }));
    out.push(check("Search", api.search("daft punk").await, |r| {
        format!(
            "{} tracks, {} albums, {} artists",
            r.tracks.len(),
            r.albums.len(),
            r.artists.len()
        )
    }));

    // Connect registration can take a moment after the engine starts.
    let mut devices = api.devices(session.device_id(), device_name).await;
    for _ in 0..3 {
        if matches!(&devices, Ok(d) if d.iter().any(|d| d.is_self)) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        devices = api.devices(session.device_id(), device_name).await;
    }
    out.push(match devices {
        Ok(d) => {
            let me = d.iter().any(|d| d.is_self);
            Check {
                name: "Spotify Connect",
                ok: me,
                detail: if me {
                    format!("visible as “{device_name}” ({} device(s) online)", d.len())
                } else {
                    format!(
                        "“{device_name}” not listed yet ({} other device(s))",
                        d.len()
                    )
                },
            }
        }
        Err(e) => Check {
            name: "Spotify Connect",
            ok: false,
            detail: format!("{e:#}"),
        },
    });

    // First of the recent songs that has lyrics (else the last one tried).
    let mut found = None;
    for t in samples {
        let r = crate::lyrics::fetch(session, &t).await;
        let has = matches!(r, Ok(Some(_)));
        found = Some((t, r));
        if has {
            break;
        }
    }
    if let Some((t, r)) = found {
        out.push(check("Lyrics", r, |l| match l {
            Some(l) => format!(
                "{} lines{} from {} (“{}”)",
                l.lines.len(),
                match (l.synced, l.colors.is_some()) {
                    (true, true) => ", synced, with Spotify colours",
                    (true, false) => ", synced",
                    _ => "",
                },
                l.provider,
                t.name
            ),
            None => format!("none for “{}” (lookup works)", t.name),
        }));
    }
    out
}
