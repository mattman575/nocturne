# Nocturne

A minimal, translucent native Spotify client for Linux/Wayland, written in Rust
(eframe/egui on wgpu, librespot for playback, rspotify for the Web API, MPRIS
for desktop integration). It's built for riced Hyprland setups: the app draws
translucent surfaces and Hyprland does the blur.

**Requires Spotify Premium.** librespot can't stream on free accounts.

## Features

- OAuth login in the browser, once. Credentials are cached after that.
- Playback: play/pause, next/prev, seek, volume, shuffle, repeat (off/all/one), "add to queue"
- Sidebar: Home, Search, Liked Songs, your playlists
- Virtualised track lists (title, artist, album, duration). Double-click plays
  the playlist/album as a real Spotify context. Right-click a song to queue it,
  add it to a playlist, share it, or go to its album or artist.
- **Spotify Connect**: Nocturne shows up as a speaker ("Nocturne", rename it under
  Settings → Playback) in Spotify on your phone and other computers. The devices
  button in the now-playing bar lists your devices and moves playback between
  them. When another device is playing, the bar follows it and its controls
  drive that device. Pressing play with nothing playing resumes your last session.
- **Playlists**: create one with the **+** next to "Playlists" in the sidebar,
  or from a song's "Add to playlist → New playlist…". The **+** in a list header
  adds the whole list to a playlist.
- **Liked Songs**: the heart on a song row (shown on hover, filled when liked),
  in its right-click menu, and next to the title in the now-playing bar.
- **Queue**: the queue button in the now-playing bar shows what's playing and
  what's up next. While Nocturne is the device playing, hover a song to move it
  up or down or remove it, double-click to play from there, or Clear. Spotify has
  no API for editing a queue in place, so an edit restarts playback from the
  edited list at the same position. You may hear a tiny skip, and the list you
  see becomes the whole queue. On other devices the queue is view-only.
- **Playlist editing**: in a playlist you own, right-click a song for "Remove
  from this playlist". The **⋯** button in the header has "Edit details…"
  (name, description, public) and "Delete playlist…". On playlists you follow
  it has "Remove from your library" instead.
- **Podcasts**: a sidebar section with the shows you follow. Open one for its
  episodes, which play like songs. The heart in a show's header follows or
  unfollows it, and Search lists podcasts too.
- **Share**: "Share" in a song's right-click menu (also on the now-playing bar)
  copies its open.spotify.com link. The share button in a playlist/album/artist
  header copies that page's link.
- **Lyrics**: the microphone button in the now-playing bar opens a Spotify-style
  lyrics page. It uses the song's own colours (Spotify's, or ones taken from the
  cover) and big bold lines: the current line lights up, sung lines dim, and the
  page scrolls smoothly with the song. Animated dots fill intros and
  instrumental breaks. Click a line to jump there. Scroll by hand to look ahead;
  "Back to current line" (or 6 seconds of no scrolling) resumes following.
  Spotify's lyrics are used when available, with [LRCLIB](https://lrclib.net) as
  a fallback (that sends the song title, artist, album and length to lrclib.net).
- Search across tracks, artists, albums and playlists
- Now-playing bar with album art, a smooth seek bar and controls
- MPRIS (`org.mpris.MediaPlayer2.nocturne`) for playerctl, waybar and keybinds
- Album art cached on disk in `~/.cache/nocturne/art/` and decoded off the UI thread
- Live-reloaded `theme.toml`, with an optional accent colour taken from the album art

## Install

```sh
# Arch / CachyOS build deps
sudo pacman -S --needed rust alsa-lib pkgconf fontconfig
sudo pacman -S ttf-inter   # optional, nicer default font

./install.sh   # builds, installs ~/.local/bin/nocturne + a launcher entry
```

Then launch **Nocturne** from your app launcher. Everything below happens in
the app; no terminal needed.

Audio goes through rodio → ALSA, which reaches PipeWire through `pipewire-alsa`.
To talk to PulseAudio/pipewire-pulse directly, build with `--features pulse` and
choose `pulseaudio` under Settings → Playback.

## Login

Click **Log in with Spotify**. Your browser opens on Spotify's consent page.
Once you approve, the app connects by itself. If the browser didn't open, the
login screen has **Open again** and **Copy link**.

Credentials and Web API refresh tokens are cached in `~/.cache/nocturne/`, so you
only log in once.

If something doesn't load, open Settings → **Diagnostics → Run checks**. It
tests the login, the token and each library call and tells you which one fails.
**Open log file** shows `~/.cache/nocturne/nocturne.log`.

### Optional: your own Spotify developer client ID

By default the Web API (library, playlists, search) reuses the token from the
playback login. Spotify sometimes rate-limits that shared client, which shows
up as "429" toasts. If that happens, register your own app:

1. Go to <https://developer.spotify.com/dashboard> and click **Create app**.
2. Use any name and description. For the **Redirect URI**, enter `http://127.0.0.1:8898/login` exactly.
3. Tick **Web API** and save.
4. Under **User Management**, add the email of the Spotify account you log in with.
   Apps in development mode only work for listed users.
5. In Nocturne, open Settings → **Web API token**, paste the **Client ID** and
   click **Save & authorize**, then approve in the browser. Playback isn't
   interrupted, and the library reloads on its own. A banner at the top of the
   app reminds you if a configured client ID still needs authorizing.

## Settings page

Open it with the gear icon at the bottom of the sidebar. It has these sections:

- **Account**: log in again (re-runs the browser login) or log out.
- **Web API token**: which client the token belongs to and whether it comes
  from your refresh token or the keymaster fallback. It also shows whether a
  refresh token is stored, a live expiry countdown, the last refresh error and
  the granted scopes. The access token is hidden until you click Show, and Copy
  puts it on the clipboard for `curl`. **Refresh now** forces a new access token.
  You can also set your own developer **client ID / redirect URI** here.
  **Save & authorize** saves them and asks for consent in the browser.
- **Playback**: quality, volume curve, normalisation, audio backend, Connect device name and
  audio cache size. These apply after a restart, and **Restart now** does it for you.
- **Appearance**: every `theme.toml` value, applied live. Defaults restores the
  built-in theme.

- **Layout**: sidebar width, now-playing bar height (the album art grows with
  it), song row height, card size, the spacing between panels, the Album
  column, Podcasts in the sidebar, lyrics size and centring, how long
  notifications stay, and which page opens at startup. **Reset layout** undoes
  it all. You can also resize the sidebar by dragging its right edge, and the
  bar by dragging its top edge. These live in the `[layout]` table of `theme.toml`.

- **Now-playing bar**: show or hide shuffle, repeat, the heart, song times,
  lyrics, queue, devices and volume. The bar re-lays itself out for whatever's left.
- **Home page**: pick which sections Home shows (greeting, your playlists, your
  podcasts, recently played, recently liked songs), their order, and how many
  cards and songs each shows.
- **Playlists**: choose a quick-add playlist that songs go into with one
  click (right-click a song → Add to “…”, right-click the bar's +, or Ctrl+Shift+P).
- **Keyboard shortcuts**: see below.

Playback, Appearance, Layout and the sections above save by themselves about half a second after
you stop changing them, and on quit. There's no Save button to forget.
- **Storage**: art and audio cache sizes with Clear buttons, plus buttons to
  open the config and cache folders.

Settings writes `config.toml` from scratch, so any comments in it are lost.

## Configuration

Both files are created with commented defaults on first run.

`~/.config/nocturne/config.toml`: `client_id`, `redirect_uri`, `bitrate`
(`"96"`/`"160"`/`"320"`), `normalisation`, `volume_curve` (`"natural"`/`"linear"`/`"steep"`), `audio_backend`, `audio_cache_mb`,
`device_name`.

`~/.config/nocturne/theme.toml` (changes apply live):

| key | meaning |
|---|---|
| `background`, `background_alpha` | window colour and opacity (≈0.6–0.75 looks good blurred) |
| `surface`, `surface_alpha` | raised panels and cards, layered over the background |
| `accent` | the single accent colour |
| `accent_from_art` | follow the current album art's dominant vivid colour |
| `text`, `text_muted` | primary and secondary text |
| `border`, `border_alpha` | 1px hairlines |
| `corner_radius` | panels and cards (points) |
| `font`, `font_size` | any family fontconfig resolves (`fc-match "<font>"`) |
| `scale` | UI zoom |

## Hyprland

The app sets a stable Wayland `app_id`, `nocturne`, which Hyprland calls
`class`. It has no decorations and a fully transparent clear colour. It draws
its own window background (unrounded) and lets Hyprland round and blur the
window. Add this to `~/.config/hypr/hyprland.lua` (Lua config, Hyprland 0.57+):

```lua
hl.window_rule({
    name    = "nocturne",
    match   = { class = "^nocturne$" },
    -- Keep the app's own alpha. Don't let inactive_opacity dim it further.
    opacity = "1.0 override 1.0 override 1.0 override",
    -- Match theme.toml corner_radius
    rounding = 12,
})

-- Optional: open it floating at a nice size
hl.window_rule({
    name  = "nocturne-float",
    match = { class = "^nocturne$" },
    float = true,
    size  = { 1180, 760 },
})
```

Blur comes from your global `decoration.blur` settings. Nocturne only needs blur
left enabled (no `no_blur` for its class). For a frostier look, raise
`blur.size` and `blur.passes`.

### Keybinds via MPRIS

```lua
hl.bind("XF86AudioPlay", hl.dsp.exec_cmd("playerctl -p nocturne play-pause"))
hl.bind("XF86AudioNext", hl.dsp.exec_cmd("playerctl -p nocturne next"))
hl.bind("XF86AudioPrev", hl.dsp.exec_cmd("playerctl -p nocturne previous"))
```

(Check the exact bind syntax against your existing `hl.bind` lines.) For
waybar, the `mpris` module picks up `nocturne` automatically. Add
`"player": "nocturne"` to pin it.

## Keyboard shortcuts

All of these can be changed in Settings → Keyboard shortcuts. Each action can
have several shortcuts, including the mouse side buttons. They're stored in the
`[keys]` table of `theme.toml`.

| default | action |
|---|---|
| Space | play / pause |
| Ctrl+← / Ctrl+→ | previous / next |
| Shift+← / Shift+→ | skip back / forward 10 s |
| Ctrl+↑ / Ctrl+↓ | volume |
| Ctrl+M | mute |
| Ctrl+S / Ctrl+R | shuffle / repeat |
| Alt+Shift+B | like the playing song |
| `/`, Ctrl+F, Ctrl+L | search |
| Backspace, Alt+←, mouse back | go back |
| Alt+Shift+H / S / P / Q / L | Home / Liked Songs / Podcasts / queue / lyrics |
| Ctrl+, | Settings |
| Ctrl+P | add the playing song to a playlist… |
| Ctrl+Shift+P | add the playing song to your quick-add playlist |

Plain-key shortcuts (like Space) are ignored while you're typing in a text field.

## Command line (optional)

`nocturne --doctor` runs the diagnostics headlessly. `--login`, `--authorize`,
`--logout` and `--play spotify:track:…` exist for scripting. The app itself
never needs them.

## Layout

```
src/
  main.rs        CLI entry, eframe setup (transparent, undecorated, app_id)
  auth/          OAuth login, cached session, Web API token refresh/fallback
  player/        librespot playback actor + queue (shuffle/repeat/up-next)
  api/           rspotify wrapper and plain data model
  backend.rs     UI ↔ async glue (commands in, events out)
  mpris/         MPRIS2 server on its own thread
  config/        paths, config.toml, theme.toml + hot reload
  ui/            app state, views, custom widgets, theme→egui, album art cache
```

The UI thread never blocks. It sends commands over unbounded channels, drains
events once per frame, and reads playback state from a `watch` channel. The
seek bar interpolates position locally so it moves smoothly.

## Notes / limits

- Spotify's February 2026 Web API changes cap search at 10 results per type and
  removed artist top tracks. Artist pages are built from an `artist:"…"` search instead.
- Nocturne is its own playback device. It doesn't remote-control other Spotify Connect devices.
- Logs: `RUST_LOG=nocturne=debug,librespot=info nocturne`.

## License

MIT, see [LICENSE](LICENSE). Nocturne uses [librespot](https://github.com/librespot-org/librespot) (MIT). It is not affiliated with or endorsed by Spotify.
