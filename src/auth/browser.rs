//! Browser-based OAuth (authorization code + PKCE).
//!
//! We run our own loopback listener instead of librespot-oauth's, because that
//! one accepts exactly one TCP connection: browsers often open a speculative
//! pre-connect socket that never sends a request, which made the login hang
//! forever. Here we keep accepting until a request carrying `?code=` arrives,
//! with per-connection read timeouts, an overall timeout and cancellation.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use oauth2::url::Url;
use oauth2::{
    AuthUrl, ClientId, CsrfToken, PkceCodeChallenge, RedirectUrl, Scope, TokenUrl,
    basic::BasicClient,
};
use serde::Deserialize;

const AUTH_URL: &str = "https://accounts.spotify.com/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

pub struct BrowserToken {
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

/// Run the full flow. Blocking: call from `spawn_blocking`.
pub fn authorize(
    client_id: &str,
    redirect_uri: &str,
    scopes: &[&str],
    success_page: &str,
    ctl: &super::LoginCtl,
) -> Result<BrowserToken> {
    let redirect =
        Url::parse(redirect_uri).with_context(|| format!("bad redirect URI {redirect_uri}"))?;
    let port = redirect
        .port()
        .context("redirect URI needs an explicit port")?;
    let host = redirect.host_str().unwrap_or("127.0.0.1").to_string();
    let path = redirect.path().to_string();

    // Bind before opening the browser so the redirect can't race us.
    let listener = TcpListener::bind((host.as_str(), port)).with_context(|| {
        format!("could not listen on {host}:{port} (is another login running?)")
    })?;
    listener.set_nonblocking(true)?;

    let client = BasicClient::new(ClientId::new(client_id.to_string()))
        .set_auth_uri(AuthUrl::new(AUTH_URL.into())?)
        .set_token_uri(TokenUrl::new(TOKEN_URL.into())?)
        .set_redirect_uri(RedirectUrl::new(redirect_uri.to_string())?);
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let (auth_url, csrf) = client
        .authorize_url(CsrfToken::new_random)
        .add_scopes(scopes.iter().map(|s| Scope::new(s.to_string())))
        .set_pkce_challenge(challenge)
        .url();

    tracing::info!("opening browser for Spotify login (listening on {host}:{port})");
    if let Some(cb) = &ctl.on_url {
        cb(auth_url.to_string());
    } else {
        println!("If your browser didn't open, visit:\n{auth_url}");
    }
    if let Err(e) = std::process::Command::new("xdg-open")
        .arg(auth_url.as_str())
        .spawn()
    {
        tracing::warn!("xdg-open failed: {e}");
    }

    let code = wait_for_code(&listener, &path, csrf.secret(), success_page, &ctl.cancel)?;
    tracing::info!("received authorization code; exchanging for token");
    exchange(client_id, redirect_uri, &code, verifier.secret())
}

fn wait_for_code(
    listener: &TcpListener,
    path: &str,
    state: &str,
    success_page: &str,
    cancel: &AtomicBool,
) -> Result<String> {
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("login cancelled");
        }
        if start.elapsed() > LOGIN_TIMEOUT {
            bail!("timed out waiting for the browser login");
        }
        match listener.accept() {
            Ok((stream, _)) => match handle_conn(stream, path, state, success_page) {
                Ok(Some(code)) => return Ok(code),
                Ok(None) => continue, // pre-connect, favicon, etc.
                Err(e) => return Err(e),
            },
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => tracing::debug!("accept: {e}"),
        }
    }
}

/// `Ok(Some(code))` on success, `Ok(None)` for irrelevant connections,
/// `Err` if Spotify reported an error (e.g. the user denied access).
fn handle_conn(
    mut stream: TcpStream,
    path: &str,
    state: &str,
    success_page: &str,
) -> Result<Option<String>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut line = String::new();
    if BufReader::new(&stream).read_line(&mut line).is_err() || line.is_empty() {
        return Ok(None); // idle pre-connect socket
    }
    let target = line.split_whitespace().nth(1).unwrap_or("/");
    let url = Url::parse(&format!("http://localhost{target}"))?;
    let param = |k: &str| {
        url.query_pairs()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.into_owned())
    };

    if url.path() != path {
        respond(&mut stream, "404 Not Found", "");
        return Ok(None);
    }
    if let Some(err) = param("error") {
        respond(
            &mut stream,
            "200 OK",
            &format!("<p>Login failed: {err}. You can close this tab.</p>"),
        );
        bail!("Spotify returned an error: {err}");
    }
    let Some(code) = param("code") else {
        respond(&mut stream, "400 Bad Request", "");
        return Ok(None);
    };
    if param("state").as_deref() != Some(state) {
        respond(&mut stream, "400 Bad Request", "state mismatch");
        return Ok(None);
    }
    respond(&mut stream, "200 OK", success_page);
    Ok(Some(code))
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

fn exchange(
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
) -> Result<BrowserToken> {
    // Use a tiny current-thread runtime: we're on a blocking thread already.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let resp = reqwest::Client::new()
            .post(TOKEN_URL)
            .timeout(Duration::from_secs(20))
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect_uri),
                ("client_id", client_id),
                ("code_verifier", verifier),
            ])
            .send()
            .await
            .context("token request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!("token exchange failed ({status}): {body}"));
        }
        let t: TokenResponse = resp.json().await.context("bad token response")?;
        Ok(BrowserToken {
            access_token: t.access_token,
            refresh_token: t.refresh_token.unwrap_or_default(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// Regression: an idle browser pre-connect must not block the real redirect.
    #[test]
    fn survives_preconnect_and_favicon() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let _idle = TcpStream::connect(addr).unwrap(); // speculative pre-connect, sends nothing
            let mut fav = TcpStream::connect(addr).unwrap();
            fav.write_all(b"GET /favicon.ico HTTP/1.1\r\n\r\n").unwrap();
            let mut real = TcpStream::connect(addr).unwrap();
            real.write_all(b"GET /login?code=abc123&state=xyz HTTP/1.1\r\n\r\n")
                .unwrap();
            let mut body = String::new();
            real.read_to_string(&mut body).unwrap();
            body
        });
        let cancel = AtomicBool::new(false);
        let code = wait_for_code(&listener, "/login", "xyz", "ok-page", &cancel).unwrap();
        assert_eq!(code, "abc123");
        assert!(client.join().unwrap().contains("ok-page"));
    }

    #[test]
    fn reports_denied() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(b"GET /login?error=access_denied&state=xyz HTTP/1.1\r\n\r\n")
                .unwrap();
            let _ = s.read_to_string(&mut String::new());
        });
        let cancel = AtomicBool::new(false);
        let err = wait_for_code(&listener, "/login", "xyz", "", &cancel).unwrap_err();
        assert!(err.to_string().contains("access_denied"));
    }
}
