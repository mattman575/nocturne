//! Authentication.
//!
//! * **Playback session**: OAuth (PKCE) against Spotify's desktop client ID,
//!   which is what librespot supports. After the first login librespot stores
//!   reusable credentials in `~/.cache/nocturne/librespot/credentials.json`,
//!   so later starts need no browser.
//! * **Web API**: OAuth refresh tokens stored in `~/.cache/nocturne/web_token.json`:
//!   one from the playback login (desktop client) and, if `client_id` is set in
//!   config.toml, one from a separate one-time consent for that app. Tokens are
//!   tried custom → desktop → librespot keymaster, so one failing source never
//!   leaves the app without a library.

mod browser;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use librespot_core::{Session, authentication::Credentials, cache::Cache};
use librespot_oauth::{OAuthClient, OAuthClientBuilder};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::config::{AppConfig, Paths};

/// Spotify desktop client ID (the one librespot uses for OAuth).
pub const SPOTIFY_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";
/// The redirect URI registered for that client ID.
pub const SPOTIFY_REDIRECT_URI: &str = "http://127.0.0.1:8898/login";

/// Scopes for Web API use (library, playlists, search, history).
pub const SCOPES: &[&str] = &[
    "streaming",
    "user-read-private",
    "user-read-email",
    "user-library-read",
    "user-library-modify",
    "user-read-recently-played",
    "user-top-read",
    "playlist-read-private",
    "playlist-read-collaborative",
    "user-read-playback-state",
    "user-modify-playback-state",
];

const BROWSER_PAGE: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>Nocturne</title>
<style>body{background:#0c0c10;color:#e8e8ee;font-family:Inter,system-ui,sans-serif;
display:flex;align-items:center;justify-content:center;height:100vh;margin:0}
div{text-align:center}h1{font-weight:600;letter-spacing:-.02em}p{color:#8a8a99}</style></head>
<body><div><h1>You're logged in</h1><p>You can close this tab and return to Nocturne.</p></div></body></html>"#;

pub fn librespot_cache(paths: &Paths, cfg: &AppConfig) -> Result<Cache> {
    let audio = (cfg.audio_cache_mb > 0).then(|| paths.audio_dir());
    let limit = (cfg.audio_cache_mb > 0).then(|| cfg.audio_cache_mb * 1024 * 1024);
    Cache::new(
        Some(paths.librespot_dir()),
        Some(paths.librespot_dir()),
        audio,
        limit,
    )
    .map_err(|e| anyhow!("librespot cache: {e}"))
}

/// librespot-oauth client, used only for refreshing tokens.
fn oauth_client(client_id: &str, redirect: &str) -> Result<OAuthClient> {
    OAuthClientBuilder::new(client_id, redirect, SCOPES.to_vec())
        .build()
        .map_err(|e| anyhow!("oauth: {e}"))
}

/// Controls for an interactive browser login: cancellation, and a callback
/// that receives the authorization URL (so the UI can offer "open again" /
/// "copy link" when the browser didn't open).
#[derive(Clone, Default)]
pub struct LoginCtl {
    pub cancel: Arc<AtomicBool>,
    pub on_url: Option<Arc<dyn Fn(String) + Send + Sync>>,
}

/// Run the browser OAuth flow on a blocking thread.
async fn browser_login(
    client_id: String,
    redirect: String,
    ctl: LoginCtl,
) -> Result<browser::BrowserToken> {
    tokio::task::spawn_blocking(move || {
        browser::authorize(&client_id, &redirect, SCOPES, BROWSER_PAGE, &ctl)
    })
    .await?
}

/// Full interactive login: opens the browser and stores the desktop client's
/// Web API refresh token. Returns credentials for the playback engine, which
/// connects the session itself (and caches reusable credentials). If a custom
/// `client_id` is configured a second consent is requested for it; failing
/// that step does **not** fail the login (we fall back to the desktop token).
///
/// Returns the credentials and, if the custom-client step failed, a warning.
pub async fn login_interactive(
    paths: &Paths,
    cfg: &AppConfig,
    ctl: LoginCtl,
) -> Result<(Credentials, Option<String>)> {
    let token = browser_login(
        SPOTIFY_CLIENT_ID.into(),
        SPOTIFY_REDIRECT_URI.into(),
        ctl.clone(),
    )
    .await?;
    tracing::info!("got access token");

    // Save progress before anything else can fail.
    let mut store = TokenStore::load(&paths.web_token_file());
    store.desktop_refresh = Some(token.refresh_token);
    store.save(&paths.web_token_file())?;
    tracing::info!("saved desktop-client web token");

    let warning = match authorize_custom_client(paths, cfg, ctl).await {
        Ok(_) => None,
        Err(e) => {
            tracing::warn!("custom client authorization failed: {e:#}");
            Some(format!(
                "Your client ID couldn't be authorized ({e:#}). Using the shared client for now."
            ))
        }
    };
    Ok((Credentials::with_access_token(&token.access_token), warning))
}

/// Reusable credentials from a previous login, if any.
pub fn cached_credentials(paths: &Paths, cfg: &AppConfig) -> Result<Option<Credentials>> {
    Ok(librespot_cache(paths, cfg)?.credentials())
}

/// One-time browser consent for the custom `client_id` in config (if any).
/// Returns `Ok(false)` when no custom client is configured.
pub async fn authorize_custom_client(
    paths: &Paths,
    cfg: &AppConfig,
    ctl: LoginCtl,
) -> Result<bool> {
    let Some(id) = cfg.client_id.clone() else {
        return Ok(false);
    };
    tracing::info!(
        "requesting Web API consent for custom client {}…",
        &id[..id.len().min(8)]
    );
    let t = browser_login(id.clone(), cfg.redirect_uri.clone(), ctl).await?;
    if t.refresh_token.is_empty() {
        bail!("Spotify returned no refresh token");
    }
    let mut store = TokenStore::load(&paths.web_token_file());
    store.custom = Some(CustomToken {
        client_id: id,
        refresh_token: t.refresh_token,
    });
    store.save(&paths.web_token_file())?;
    tracing::info!("saved custom-client web token");
    Ok(true)
}

/// Remove all cached credentials.
pub fn logout(paths: &Paths) {
    let _ = std::fs::remove_file(paths.librespot_dir().join("credentials.json"));
    let _ = std::fs::remove_file(paths.web_token_file());
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CustomToken {
    client_id: String,
    refresh_token: String,
}

/// `web_token.json` (TOML): refresh tokens for the Web API.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TokenStore {
    /// From the playback login (Spotify desktop client).
    desktop_refresh: Option<String>,
    /// From the optional custom developer client.
    custom: Option<CustomToken>,
}

/// The pre-0.2 single-token format.
#[derive(Deserialize)]
struct LegacyToken {
    client_id: String,
    refresh_token: String,
}

impl TokenStore {
    fn load(path: &PathBuf) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        if let Ok(s) = toml::from_str::<TokenStore>(&text)
            && (s.desktop_refresh.is_some() || s.custom.is_some())
        {
            return s;
        }
        match toml::from_str::<LegacyToken>(&text) {
            Ok(l) if l.client_id == SPOTIFY_CLIENT_ID => Self {
                desktop_refresh: Some(l.refresh_token),
                custom: None,
            },
            Ok(l) => Self {
                desktop_refresh: None,
                custom: Some(CustomToken {
                    client_id: l.client_id,
                    refresh_token: l.refresh_token,
                }),
            },
            Err(_) => Self::default(),
        }
    }
    fn save(&self, path: &PathBuf) -> Result<()> {
        let body = toml::to_string(self)?;
        std::fs::write(path, body).with_context(|| format!("writing {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
}

struct CachedAccess {
    token: String,
    expires: Instant,
    source: TokenSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    /// Refreshed with the custom developer client's refresh token.
    CustomClient,
    /// Refreshed with the desktop client's refresh token (from the playback login).
    DesktopClient,
    /// librespot keymaster token (last-resort fallback).
    Keymaster,
}

/// Snapshot of the Web API token state, for the settings page.
#[derive(Debug, Clone)]
pub struct TokenInfo {
    /// Custom client ID from config, if any.
    pub configured_client: Option<String>,
    /// Whether we hold a refresh token for that custom client.
    pub custom_authorized: bool,
    pub has_desktop_refresh: bool,
    pub source: Option<TokenSource>,
    pub access_token: Option<String>,
    pub expires_at: Option<Instant>,
    pub scopes: Vec<&'static str>,
    pub last_error: Option<String>,
}

/// Hands out valid Web API access tokens, trying in order: the custom client
/// (if configured and authorized), the desktop client, then keymaster.
pub struct WebTokens {
    session: Session,
    store: Mutex<TokenStore>,
    /// (client_id, redirect_uri) from config.
    custom: Option<(String, String)>,
    file: PathBuf,
    current: Mutex<Option<CachedAccess>>,
    last_error: Mutex<Option<String>>,
}

impl WebTokens {
    pub fn new(session: Session, paths: &Paths, cfg: &AppConfig) -> Self {
        let file = paths.web_token_file();
        Self {
            session,
            store: Mutex::new(TokenStore::load(&file)),
            custom: cfg
                .client_id
                .clone()
                .map(|id| (id, cfg.redirect_uri.clone())),
            file,
            current: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }

    pub async fn info(&self) -> TokenInfo {
        let store = self.store.lock().await.clone();
        let current = self.current.lock().await;
        TokenInfo {
            configured_client: self.custom.as_ref().map(|(id, _)| id.clone()),
            custom_authorized: self.custom_authorized(&store),
            has_desktop_refresh: store.desktop_refresh.is_some(),
            source: current.as_ref().map(|c| c.source),
            access_token: current.as_ref().map(|c| c.token.clone()),
            expires_at: current.as_ref().map(|c| c.expires),
            scopes: SCOPES.to_vec(),
            last_error: self.last_error.lock().await.clone(),
        }
    }

    fn custom_authorized(&self, store: &TokenStore) -> bool {
        match (&self.custom, &store.custom) {
            (Some((want, _)), Some(have)) => *want == have.client_id,
            _ => false,
        }
    }

    /// Whether any refresh token is stored. Without one the library can't load
    /// (Spotify rejects the keymaster fallback), so the user must log in again.
    pub async fn has_any_refresh(&self) -> bool {
        let s = self.store.lock().await;
        s.desktop_refresh.is_some() || s.custom.is_some()
    }

    /// Configured custom client lacks a refresh token (needs consent).
    pub async fn custom_needs_authorization(&self) -> bool {
        self.custom.is_some() && !self.custom_authorized(&*self.store.lock().await)
    }

    /// Discard the cached access token and fetch a fresh one.
    pub async fn force_refresh(&self) -> Result<TokenInfo> {
        self.invalidate().await;
        self.access_token().await?;
        Ok(self.info().await)
    }

    /// A valid access token. Refreshes if needed.
    pub async fn access_token(&self) -> Result<String> {
        let mut current = self.current.lock().await;
        if let Some(c) = current.as_ref()
            && c.expires > Instant::now() + Duration::from_secs(30)
        {
            return Ok(c.token.clone());
        }

        let mut errors = Vec::new();
        let mut got = None;
        for source in [TokenSource::CustomClient, TokenSource::DesktopClient] {
            match self.refresh(source).await {
                Ok(Some((t, ttl))) => {
                    got = Some((t, ttl, source));
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!("{source:?} token refresh failed: {e:#}");
                    errors.push(format!("{source:?}: {e:#}"));
                }
            }
        }
        let (token, ttl, source) = match got {
            Some(v) => v,
            None => {
                tracing::warn!("no refresh token worked; using keymaster fallback");
                let t = self
                    .session
                    .token_provider()
                    .get_token(&SCOPES.join(","))
                    .await
                    .map_err(|e| {
                        tracing::debug!("keymaster: {e}");
                        anyhow!(
                            "no Web API token: no stored refresh token worked and Spotify rejected the \
                             keymaster fallback. Log in again (Settings → Account) to restore library access."
                        )
                    })?;
                (t.access_token, t.expires_in, TokenSource::Keymaster)
            }
        };
        *self.last_error.lock().await = (!errors.is_empty()).then(|| errors.join("; "));
        tracing::info!("web token from {source:?}, valid {}s", ttl.as_secs());
        *current = Some(CachedAccess {
            token: token.clone(),
            expires: Instant::now() + ttl,
            source,
        });
        Ok(token)
    }

    /// Drop the cached access token (e.g. after a 401).
    pub async fn invalidate(&self) {
        *self.current.lock().await = None;
    }

    /// `Ok(None)` if there's no refresh token for this source.
    async fn refresh(&self, source: TokenSource) -> Result<Option<(String, Duration)>> {
        let mut store = self.store.lock().await;
        let (client_id, redirect, refresh) = match source {
            TokenSource::CustomClient => {
                if !self.custom_authorized(&store) {
                    return Ok(None);
                }
                let (id, redirect) = self.custom.clone().expect("authorized implies configured");
                let rt = store
                    .custom
                    .as_ref()
                    .map(|c| c.refresh_token.clone())
                    .unwrap_or_default();
                (id, redirect, rt)
            }
            TokenSource::DesktopClient => match &store.desktop_refresh {
                Some(rt) => (
                    SPOTIFY_CLIENT_ID.to_string(),
                    SPOTIFY_REDIRECT_URI.to_string(),
                    rt.clone(),
                ),
                None => return Ok(None),
            },
            TokenSource::Keymaster => return Ok(None),
        };
        let client = oauth_client(&client_id, &redirect)?;
        let t = client
            .refresh_token_async(&refresh)
            .await
            .map_err(|e| anyhow!("{e}"))?;
        if !t.refresh_token.is_empty() && t.refresh_token != refresh {
            match source {
                TokenSource::CustomClient => {
                    if let Some(c) = store.custom.as_mut() {
                        c.refresh_token = t.refresh_token.clone();
                    }
                }
                _ => store.desktop_refresh = Some(t.refresh_token.clone()),
            }
            store.save(&self.file)?;
        }
        Ok(Some((
            t.access_token,
            t.expires_at.saturating_duration_since(Instant::now()),
        )))
    }
}
