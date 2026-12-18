//! Settings page: account, Web API token, playback, appearance, storage.

use std::time::{Duration, Instant};

use egui::{Align, Color32, FontId, Layout, Margin, RichText, Ui, vec2};

use super::theme::{self, Palette};
use super::widgets as w;
use super::{NocturneApp, Toast};
use crate::auth::{SPOTIFY_CLIENT_ID, TokenInfo, TokenSource};
use crate::backend::Command;
use crate::config::{
    Action, AppConfig, Bitrate, HomeConfig, Keymap, Layout as Sizes, Rgb, StartView, Theme,
    VolumeCurve,
};

const DASHBOARD: &str = "https://developer.spotify.com/dashboard";

pub struct SettingsState {
    /// Last config written to disk.
    pub saved: AppConfig,
    /// Config being edited.
    pub draft: AppConfig,
    /// Client ID text box (empty = shared desktop client).
    pub client_id: String,
    /// Config differs from what the running player was started with.
    pub restart_needed: bool,
    /// The config the player was started with.
    started_with: AppConfig,
    pub token: Option<TokenInfo>,
    pub show_token: bool,
    pub token_loading: bool,
    pub cache: Option<(u64, u64)>,
    /// Theme on disk, to detect unsaved edits.
    pub theme_saved: Theme,
    font_text: String,
    /// Last edit time; settings save automatically shortly after edits stop.
    edited: Option<Instant>,
    /// Recording a new shortcut for this action.
    pub capturing: Option<crate::config::Action>,
}

impl SettingsState {
    pub fn new(cfg: AppConfig, theme: Theme) -> Self {
        Self {
            client_id: cfg.client_id.clone().unwrap_or_default(),
            saved: cfg.clone(),
            draft: cfg.clone(),
            started_with: cfg,
            restart_needed: false,
            token: None,
            show_token: false,
            token_loading: false,
            cache: None,
            font_text: theme.font.clone(),
            theme_saved: theme,
            edited: None,
            capturing: None,
        }
    }

    /// Called whenever theme.toml is reloaded from disk.
    pub fn theme_reloaded(&mut self, theme: &Theme) {
        self.theme_saved = theme.clone();
        self.font_text = theme.font.clone();
    }
}

/// How long after the last edit settings are written to disk.
const AUTOSAVE_DELAY: Duration = Duration::from_millis(600);

/// Called every frame: write changed playback settings / theme to disk once
/// edits have settled (sliders and text fields change on every frame).
pub fn autosave(app: &mut NocturneApp, ctx: &egui::Context) {
    let Some(at) = app.settings.edited else {
        return;
    };
    let wait = AUTOSAVE_DELAY.saturating_sub(at.elapsed());
    if !wait.is_zero() {
        ctx.request_repaint_after(wait);
        return;
    }
    flush(app);
}

/// Write any unsaved settings now (also called on exit).
pub fn flush(app: &mut NocturneApp) {
    app.settings.edited = None;

    let mut cfg = app.settings.draft.clone();
    cfg.client_id = app.settings.saved.client_id.clone();
    cfg.redirect_uri = app.settings.saved.redirect_uri.clone();
    if cfg != app.settings.saved {
        app.settings.saved = cfg.clone();
        app.settings.restart_needed = cfg.needs_restart(&app.settings.started_with);
        // Saved synchronously too, so nothing is lost if the app exits now.
        if let Err(e) = cfg.save(&app.paths.config_file()) {
            app.toast(format!("Saving settings: {e:#}"));
        }
        app.backend.send(Command::ConfigChanged(cfg));
    }

    if app.theme != app.settings.theme_saved {
        match app.theme.save(&app.paths.theme_file()) {
            Ok(()) => app.settings.theme_saved = app.theme.clone(),
            Err(e) => app.toast(format!("Saving theme: {e:#}")),
        }
    }
}

/// Something changed outside the settings page (e.g. a panel was resized by
/// dragging): save it with the next autosave.
pub fn mark_edited(app: &mut NocturneApp) {
    app.settings.edited = Some(Instant::now());
}

/// Ask the backend for fresh token + cache info (on opening the page).
pub fn refresh(app: &mut NocturneApp) {
    app.settings.token_loading = true;
    app.backend.send(Command::TokenInfo);
    app.backend.send(Command::CacheSizes);
}

pub fn view(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    // Live token countdown.
    ui.ctx().request_repaint_after(Duration::from_secs(1));

    egui::ScrollArea::vertical()
        .id_salt("settings")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = ui.available_width().min(760.0);
            ui.set_max_width(width);
            ui.add_space(10.0);
            w::heading(ui, &pal, "Settings", 28.0);
            ui.add_space(16.0);

            section(ui, &pal, "Account", |ui| account(app, ui));
            section(ui, &pal, "Web API token", |ui| token(app, ui));
            section(ui, &pal, "Playback", |ui| playback(app, ui));
            section(ui, &pal, "Appearance", |ui| appearance(app, ui));
            section(ui, &pal, "Layout", |ui| layout(app, ui));
            section(ui, &pal, "Now-playing bar", |ui| bar_buttons(app, ui));
            section(ui, &pal, "Playlists", |ui| playlists(app, ui));
            section(ui, &pal, "Home page", |ui| home_page(app, ui));
            section(ui, &pal, "Keyboard shortcuts", |ui| shortcuts(app, ui));
            section(ui, &pal, "Storage", |ui| storage(app, ui));
            section(ui, &pal, "Diagnostics", |ui| diagnostics(app, ui));
            section(ui, &pal, "About", |ui| about(app, ui));
            ui.add_space(20.0);
        });
}

// ---------------------------------------------------------------------------
// Layout helpers

fn section(ui: &mut Ui, pal: &Palette, title: &str, add: impl FnOnce(&mut Ui)) {
    w::heading(ui, pal, title, 16.0);
    ui.add_space(6.0);
    w::surface_frame(pal)
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui);
        });
    ui.add_space(22.0);
}

/// Label (+ optional description) on the left, control on the right.
fn row(ui: &mut Ui, pal: &Palette, label: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(38.0);
        ui.vertical(|ui| {
            ui.add_space(3.0);
            ui.label(RichText::new(label).color(pal.text));
            if !desc.is_empty() {
                ui.label(RichText::new(desc).color(pal.muted).size(12.0));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

fn divider(ui: &mut Ui, pal: &Palette) {
    ui.add_space(2.0);
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), pal.border);
    ui.add_space(4.0);
}

fn accent_button(ui: &mut Ui, pal: &Palette, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(pal.on_accent()))
            .fill(pal.accent)
            .corner_radius(pal.r_small()),
    )
}

fn plain_button(ui: &mut Ui, pal: &Palette, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(pal.text))
            .stroke(pal.border)
            .corner_radius(pal.r_small()),
    )
}

fn human_bytes(b: u64) -> String {
    const U: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

fn open_path(p: &std::path::Path) {
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

// ---------------------------------------------------------------------------
// Sections

fn account(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    row(
        ui,
        &pal,
        &app.user.clone(),
        "Signed in with Spotify (Premium required for playback)",
        |ui| {
            if plain_button(ui, &pal, "Log out").clicked() {
                app.backend.send(Command::Logout);
            }
            if plain_button(ui, &pal, "Log in again")
                .on_hover_text("Re-run the browser login")
                .clicked()
            {
                app.backend.send(Command::Relogin);
            }
        },
    );
    ui.label(
        RichText::new(format!(
            "Credentials: {}",
            app.paths.librespot_dir().join("credentials.json").display()
        ))
        .color(pal.faint)
        .size(11.5),
    );
}

fn token(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let info = app.settings.token.clone();

    match &info {
        None => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0).color(pal.muted));
                ui.label(RichText::new("Loading token info…").color(pal.muted));
            });
        }
        Some(t) => {
            let (source, desc) = match t.source {
                Some(TokenSource::CustomClient) => {
                    ("Your client ID", "Refreshed with your app's refresh token")
                }
                Some(TokenSource::DesktopClient) => (
                    "Shared desktop client",
                    "Refreshed with the playback login's token",
                ),
                Some(TokenSource::Keymaster) => (
                    "Keymaster fallback",
                    "No refresh token worked — try “Log in again”",
                ),
                None => ("Not fetched yet", "Fetched on the first library request"),
            };
            row(ui, &pal, "Token in use", desc, |ui| {
                let col = if t.source == Some(TokenSource::Keymaster) {
                    pal.accent
                } else {
                    pal.muted
                };
                ui.label(RichText::new(source).color(col));
            });
            row(
                ui,
                &pal,
                "Desktop refresh token",
                "From the playback login",
                |ui| {
                    ui.label(
                        RichText::new(if t.has_desktop_refresh {
                            "Stored"
                        } else {
                            "Missing"
                        })
                        .color(pal.muted),
                    );
                },
            );
            if let Some(id) = &t.configured_client {
                let short = format!("{}…", &id[..id.len().min(8)]);
                row(
                    ui,
                    &pal,
                    &format!("Your client ({short})"),
                    "Needs a one-time browser consent",
                    |ui| {
                        if !t.custom_authorized && accent_button(ui, &pal, "Authorize").clicked() {
                            app.backend.send(Command::AuthorizeClient);
                        }
                        let (txt, col) = if t.custom_authorized {
                            ("Authorized", pal.muted)
                        } else {
                            ("Not authorized", pal.accent)
                        };
                        ui.label(RichText::new(txt).color(col));
                    },
                );
            }
            let expiry = match t.expires_at {
                Some(at) if at > Instant::now() => {
                    let s = (at - Instant::now()).as_secs();
                    format!("in {}:{:02}", s / 60, s % 60)
                }
                Some(_) => "expired (renews on next request)".into(),
                None => "—".into(),
            };
            row(
                ui,
                &pal,
                "Access token expires",
                "Renewed automatically",
                |ui| {
                    ui.label(RichText::new(expiry).color(pal.muted));
                },
            );
            if let Some(tok) = &t.access_token {
                row(
                    ui,
                    &pal,
                    "Access token",
                    "Bearer token for api.spotify.com — keep it private",
                    |ui| {
                        if plain_button(ui, &pal, "Copy").clicked() {
                            ui.ctx().copy_text(tok.clone());
                            app.toasts.push(Toast {
                                text: "Access token copied".into(),
                                at: Instant::now(),
                            });
                        }
                        let label = if app.settings.show_token {
                            "Hide"
                        } else {
                            "Show"
                        };
                        if plain_button(ui, &pal, label).clicked() {
                            app.settings.show_token = !app.settings.show_token;
                        }
                    },
                );
                let shown = if app.settings.show_token {
                    tok.clone()
                } else {
                    format!("{}{}", &tok[..tok.len().min(6)], "•".repeat(24))
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(shown)
                            .font(FontId::monospace(11.5))
                            .color(pal.muted),
                    )
                    .wrap()
                    .selectable(app.settings.show_token),
                );
            }
            if let Some(e) = &t.last_error {
                ui.label(
                    RichText::new(format!("Last refresh error: {e}"))
                        .color(pal.accent)
                        .size(12.0),
                );
            }
            ui.label(
                RichText::new(format!("Scopes: {}", t.scopes.join(", ")))
                    .color(pal.faint)
                    .size(11.5),
            );
        }
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let busy = app.settings.token_loading;
        if ui
            .add_enabled(
                !busy,
                egui::Button::new("Refresh now")
                    .stroke(pal.border)
                    .corner_radius(pal.r_small()),
            )
            .clicked()
        {
            app.settings.token_loading = true;
            app.backend.send(Command::RefreshToken);
        }
        if busy {
            ui.add(egui::Spinner::new().size(14.0).color(pal.muted));
        }
    });

    divider(ui, &pal);
    ui.label(RichText::new("Developer client ID").color(pal.text));
    ui.label(
        RichText::new(
            "Optional. Use your own Spotify app for Web API calls if you hit rate limits (429). \
             Register an app with redirect URI below, add your account under User Management, and paste its Client ID.",
        )
        .color(pal.muted)
        .size(12.0),
    );
    ui.hyperlink_to(
        RichText::new("Open Spotify Developer Dashboard ↗").size(12.5),
        DASHBOARD,
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Client ID").color(pal.muted).size(12.5));
        ui.add(
            egui::TextEdit::singleline(&mut app.settings.client_id)
                .hint_text("empty = shared Spotify desktop client")
                .desired_width(320.0)
                .font(FontId::monospace(12.5)),
        );
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("Redirect URI").color(pal.muted).size(12.5));
        ui.add(
            egui::TextEdit::singleline(&mut app.settings.draft.redirect_uri)
                .desired_width(320.0)
                .font(FontId::monospace(12.5)),
        );
    });

    let id = app.settings.client_id.trim().to_string();
    let valid = id.is_empty() || (id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit()));
    let new_id = (!id.is_empty()).then(|| id.clone());
    let changed = new_id != app.settings.saved.client_id
        || app.settings.draft.redirect_uri != app.settings.saved.redirect_uri;
    if !valid {
        ui.label(
            RichText::new("A client ID is 32 hex characters.")
                .color(pal.accent)
                .size(12.0),
        );
    }
    if new_id.as_deref() == Some(SPOTIFY_CLIENT_ID) {
        ui.label(
            RichText::new("That's the shared desktop client — leave it empty instead.")
                .color(pal.muted)
                .size(12.0),
        );
    }
    ui.add_enabled_ui(valid && changed, |ui| {
        let label = if new_id.is_some() {
            "Save & authorize"
        } else {
            "Save"
        };
        if accent_button(ui, &pal, label).clicked() {
            let mut cfg = app.settings.saved.clone();
            cfg.client_id = new_id;
            cfg.redirect_uri = app.settings.draft.redirect_uri.trim().to_string();
            app.settings.saved = cfg.clone();
            app.settings.draft.client_id = cfg.client_id.clone();
            let authorize = cfg.client_id.is_some();
            app.backend.send(Command::SaveConfig(cfg));
            if authorize {
                // Consent for the new client only; playback login is untouched.
                app.backend.send(Command::AuthorizeClient);
            }
        }
    });
}

fn playback(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let before = app.settings.draft.clone();
    let d = &mut app.settings.draft;
    row(
        ui,
        &pal,
        "Streaming quality",
        "Higher uses more bandwidth",
        |ui| {
            let label = |b: Bitrate| match b {
                Bitrate::Low => "Low (96 kbps)",
                Bitrate::Normal => "Normal (160 kbps)",
                Bitrate::High => "Very high (320 kbps)",
            };
            egui::ComboBox::from_id_salt("bitrate")
                .selected_text(label(d.bitrate))
                .width(180.0)
                .show_ui(ui, |ui| {
                    for b in [Bitrate::Low, Bitrate::Normal, Bitrate::High] {
                        ui.selectable_value(&mut d.bitrate, b, label(b));
                    }
                });
        },
    );
    row(
        ui,
        &pal,
        "Volume curve",
        "How the volume slider maps to loudness. Natural: even steps all the way up",
        |ui| {
            let before = d.volume_curve;
            egui::ComboBox::from_id_salt("volume_curve")
                .selected_text(d.volume_curve.label())
                .show_ui(ui, |ui| {
                    for c in VolumeCurve::ALL {
                        ui.selectable_value(&mut d.volume_curve, c, c.label());
                    }
                });
            if d.volume_curve != before {
                // Takes effect right away, no restart.
                crate::player::set_volume_curve(d.volume_curve);
            }
        },
    );
    row(
        ui,
        &pal,
        "Normalise volume",
        "Same loudness across tracks",
        |ui| {
            ui.checkbox(&mut d.normalisation, "");
        },
    );
    row(
        ui,
        &pal,
        "Audio backend",
        "rodio goes through ALSA → PipeWire",
        |ui| {
            let current = d.audio_backend.clone().unwrap_or_else(|| "default".into());
            egui::ComboBox::from_id_salt("backend")
                .selected_text(current)
                .width(180.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.audio_backend, None, "default");
                    for (name, _) in librespot_playback::audio_backend::BACKENDS {
                        ui.selectable_value(&mut d.audio_backend, Some(name.to_string()), *name);
                    }
                });
        },
    );
    row(ui, &pal, "Device name", "Shown in Spotify Connect", |ui| {
        ui.add(egui::TextEdit::singleline(&mut d.device_name).desired_width(180.0));
    });
    row(
        ui,
        &pal,
        "Audio cache size",
        "MiB of downloaded audio kept on disk (0 = off)",
        |ui| {
            ui.add(
                egui::DragValue::new(&mut d.audio_cache_mb)
                    .range(0..=65536)
                    .speed(16.0)
                    .suffix(" MiB"),
            );
        },
    );

    if app.settings.draft != before {
        app.settings.edited = Some(Instant::now());
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Changes save automatically.")
                .color(pal.faint)
                .size(12.0),
        );
        if app.settings.restart_needed {
            ui.label(
                RichText::new("Restart to apply audio changes")
                    .color(pal.muted)
                    .size(12.0),
            );
            if plain_button(ui, &pal, "Restart now").clicked() {
                flush(app);
                restart(ui);
            }
        }
    });
}

fn restart(ui: &Ui) {
    match std::env::current_exe() {
        Ok(exe) => {
            if let Err(e) = std::process::Command::new(exe).spawn() {
                tracing::error!("restart failed: {e}");
                return;
            }
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        Err(e) => tracing::error!("restart failed: {e}"),
    }
}

fn color_row(
    ui: &mut Ui,
    pal: &Palette,
    label: &str,
    c: &mut Rgb,
    alpha: Option<&mut f32>,
) -> bool {
    let mut changed = false;
    row(ui, pal, label, "", |ui| {
        if let Some(a) = alpha {
            changed |= ui
                .add(
                    egui::Slider::new(a, 0.0..=1.0)
                        .fixed_decimals(2)
                        .show_value(true),
                )
                .changed();
        }
        let mut rgb = [c.0, c.1, c.2];
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            *c = Rgb(rgb[0], rgb[1], rgb[2]);
            changed = true;
        }
    });
    changed
}

fn appearance(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut t = app.theme.clone();
    let mut changed = false;

    changed |= color_row(
        ui,
        &pal,
        "Background",
        &mut t.background,
        Some(&mut t.background_alpha),
    );
    changed |= color_row(
        ui,
        &pal,
        "Surfaces",
        &mut t.surface,
        Some(&mut t.surface_alpha),
    );
    changed |= color_row(ui, &pal, "Accent", &mut t.accent, None);
    row(
        ui,
        &pal,
        "Accent from album art",
        "Follow the dominant colour of the current cover",
        |ui| {
            changed |= ui.checkbox(&mut t.accent_from_art, "").changed();
        },
    );
    changed |= color_row(ui, &pal, "Text", &mut t.text, None);
    changed |= color_row(ui, &pal, "Muted text", &mut t.text_muted, None);
    changed |= color_row(
        ui,
        &pal,
        "Borders",
        &mut t.border,
        Some(&mut t.border_alpha),
    );
    row(
        ui,
        &pal,
        "Corner radius",
        "Match Hyprland's `rounding`",
        |ui| {
            changed |= ui
                .add(egui::Slider::new(&mut t.corner_radius, 0.0..=24.0).fixed_decimals(0))
                .changed();
        },
    );
    let mut font_commit = false;
    row(
        ui,
        &pal,
        "Font",
        "Any family fontconfig knows (press Enter)",
        |ui| {
            let r = ui
                .add(egui::TextEdit::singleline(&mut app.settings.font_text).desired_width(180.0));
            font_commit = r.lost_focus();
        },
    );
    row(ui, &pal, "Font size", "", |ui| {
        changed |= ui
            .add(egui::Slider::new(&mut t.font_size, 10.0..=20.0).step_by(0.5))
            .changed();
    });
    row(ui, &pal, "UI scale", "", |ui| {
        changed |= ui
            .add(egui::Slider::new(&mut t.scale, 0.75..=2.0).step_by(0.05))
            .changed();
    });

    if font_commit && app.settings.font_text.trim() != t.font {
        t.font = app.settings.font_text.trim().to_string();
        theme::load_fonts(ui.ctx(), &t.font);
        changed = true;
    }
    if changed {
        set_theme(app, ui.ctx(), t);
        app.settings.edited = Some(Instant::now());
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Changes save automatically.")
                .color(pal.faint)
                .size(12.0),
        );
        if plain_button(ui, &pal, "Defaults").clicked() {
            // Colours and fonts only; the other sections have their own resets.
            let d = Theme {
                layout: app.theme.layout.clone(),
                bar: app.theme.bar.clone(),
                home: app.theme.home.clone(),
                keys: app.theme.keys.clone(),
                playlists: app.theme.playlists.clone(),
                ..Theme::default()
            };
            if d.font != app.theme.font {
                theme::load_fonts(ui.ctx(), &d.font);
            }
            app.settings.font_text = d.font.clone();
            set_theme(app, ui.ctx(), d);
            app.settings.edited = Some(Instant::now());
        }
        if plain_button(ui, &pal, "Open theme.toml").clicked() {
            open_path(&app.paths.theme_file());
        }
    });
}

fn layout(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut l = app.theme.layout.clone();
    let slider = |ui: &mut Ui, v: &mut f32, r: std::ops::RangeInclusive<f32>, suffix: &str| {
        ui.add(egui::Slider::new(v, r).suffix(suffix).fixed_decimals(0));
    };
    ui.label(
        RichText::new("Tip: you can also drag the sidebar's right edge or the top edge of the now-playing bar.")
            .color(pal.faint)
            .size(12.0),
    );
    ui.add_space(4.0);
    row(ui, &pal, "Sidebar width", "", |ui| {
        slider(ui, &mut l.sidebar_width, Sizes::SIDEBAR, " px")
    });
    row(
        ui,
        &pal,
        "Now-playing bar height",
        "The album art grows with it",
        |ui| slider(ui, &mut l.bar_height, Sizes::BAR, " px"),
    );
    row(
        ui,
        &pal,
        "Song row height",
        "Smaller fits more songs on screen",
        |ui| slider(ui, &mut l.row_height, Sizes::ROW, " px"),
    );
    row(
        ui,
        &pal,
        "Card size",
        "Playlists, albums and podcasts in grids",
        |ui| slider(ui, &mut l.card_width, Sizes::CARD, " px"),
    );
    row(
        ui,
        &pal,
        "Panel spacing",
        "Gap between sidebar, content and bar",
        |ui| slider(ui, &mut l.panel_gap, Sizes::GAP, " px"),
    );
    row(ui, &pal, "Album column", "In song lists", |ui| {
        ui.checkbox(&mut l.show_album_column, "");
    });
    row(ui, &pal, "Podcasts in sidebar", "", |ui| {
        ui.checkbox(&mut l.show_podcasts, "");
    });
    row(ui, &pal, "Lyrics size", "", |ui| {
        ui.add(
            egui::Slider::new(&mut l.lyrics_scale, Sizes::LYRICS)
                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                .step_by(0.05),
        );
    });
    row(ui, &pal, "Centre lyrics", "", |ui| {
        ui.checkbox(&mut l.lyrics_center, "");
    });
    row(ui, &pal, "Notifications stay for", "", |ui| {
        slider(ui, &mut l.toast_seconds, Sizes::TOAST, " s")
    });
    row(
        ui,
        &pal,
        "Start on",
        "Page shown when Nocturne opens",
        |ui| {
            let name = |v: StartView| match v {
                StartView::Home => "Home",
                StartView::Search => "Search",
                StartView::Liked => "Liked Songs",
                StartView::Podcasts => "Podcasts",
            };
            egui::ComboBox::from_id_salt("start_view")
                .selected_text(name(l.start_view))
                .width(150.0)
                .show_ui(ui, |ui| {
                    for v in [
                        StartView::Home,
                        StartView::Search,
                        StartView::Liked,
                        StartView::Podcasts,
                    ] {
                        ui.selectable_value(&mut l.start_view, v, name(v));
                    }
                });
        },
    );
    if l != app.theme.layout {
        app.theme.layout = l;
        mark_edited(app);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Changes save automatically.")
                .color(pal.faint)
                .size(12.0),
        );
        if plain_button(ui, &pal, "Reset layout").clicked() {
            app.theme.layout = Sizes::default();
            mark_edited(app);
        }
    });
}

fn autosave_note(ui: &mut Ui, pal: &Palette) {
    ui.label(
        RichText::new("Changes save automatically.")
            .color(pal.faint)
            .size(12.0),
    );
}

fn bar_buttons(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut b = app.theme.bar.clone();
    ui.label(
        RichText::new("Play / pause, previous and next are always shown. Hidden buttons' shortcuts keep working.")
            .color(pal.faint)
            .size(12.0),
    );
    ui.add_space(4.0);
    for (label, desc, v) in [
        ("Shuffle", "", &mut b.shuffle),
        ("Repeat", "", &mut b.repeat),
        ("Like (heart)", "Next to the song title", &mut b.like),
        ("Add to playlist (+)", "Next to the song title", &mut b.add),
        (
            "Song times",
            "Elapsed and total time beside the seek bar",
            &mut b.times,
        ),
        ("Lyrics", "", &mut b.lyrics),
        ("Queue", "", &mut b.queue),
        ("Devices", "Spotify Connect", &mut b.devices),
        ("Volume", "Icon and slider", &mut b.volume),
    ] {
        row(ui, &pal, label, desc, |ui| {
            ui.checkbox(v, "");
        });
    }
    if b != app.theme.bar {
        app.theme.bar = b;
        mark_edited(app);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        autosave_note(ui, &pal);
        if plain_button(ui, &pal, "Show all").clicked() {
            app.theme.bar = Default::default();
            mark_edited(app);
        }
    });
}

fn playlists(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let editable = app.editable_playlists();
    let mut quick = app.theme.playlists.quick_add.clone();
    let current = quick
        .as_ref()
        .and_then(|id| editable.iter().find(|p| p.id == *id))
        .map_or("None".to_string(), |p| p.name.clone());
    row(
        ui,
        &pal,
        "Quick-add playlist",
        "Songs go here in one click (right-click menu, Ctrl+Shift+P)",
        |ui| {
            egui::ComboBox::from_id_salt("quick_add")
                .selected_text(current)
                .width(220.0)
                .height(360.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut quick, None, "None");
                    for p in &editable {
                        ui.selectable_value(&mut quick, Some(p.id.clone()), &p.name);
                    }
                });
        },
    );
    if quick != app.theme.playlists.quick_add {
        app.theme.playlists.quick_add = quick;
        mark_edited(app);
    }
    ui.add_space(4.0);
    autosave_note(ui, &pal);
}

fn home_page(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut h = app.theme.home.clone();
    ui.label(
        RichText::new("Tick what Home shows and use the arrows to change the order.")
            .color(pal.faint)
            .size(12.0),
    );
    ui.add_space(4.0);
    let n = h.sections.len();
    let mut swap = None;
    for (i, item) in h.sections.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.set_min_height(30.0);
            ui.checkbox(
                &mut item.show,
                RichText::new(item.section.label()).color(pal.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(i + 1 < n, |ui| {
                    if w::icon_button(ui, &pal, w::Icon::Down, 24.0, false)
                        .on_hover_text("Move down")
                        .clicked()
                    {
                        swap = Some((i, i + 1));
                    }
                });
                ui.add_enabled_ui(i > 0, |ui| {
                    if w::icon_button(ui, &pal, w::Icon::Up, 24.0, false)
                        .on_hover_text("Move up")
                        .clicked()
                    {
                        swap = Some((i, i - 1));
                    }
                });
            });
        });
    }
    if let Some((a, b)) = swap {
        h.sections.swap(a, b);
    }
    ui.add_space(4.0);
    row(
        ui,
        &pal,
        "Cards per section",
        "Playlists and podcasts",
        |ui| {
            ui.add(egui::Slider::new(&mut h.card_limit, HomeConfig::CARDS));
        },
    );
    row(
        ui,
        &pal,
        "Songs per section",
        "Recently played and liked",
        |ui| {
            ui.add(egui::Slider::new(&mut h.song_limit, HomeConfig::SONGS));
        },
    );
    if h != app.theme.home {
        app.theme.home = h;
        mark_edited(app);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        autosave_note(ui, &pal);
        if plain_button(ui, &pal, "Reset Home").clicked() {
            app.theme.home = HomeConfig::default();
            mark_edited(app);
        }
    });
}

fn shortcuts(app: &mut NocturneApp, ui: &mut Ui) {
    use super::keys::{self, Shortcut};
    let pal = app.pal;

    // Recording: the next key press becomes the new shortcut.
    if let Some(action) = app.settings.capturing {
        match ui.ctx().input_mut(keys::capture) {
            Some(Ok(sc)) => {
                let binding = sc.format();
                if let Some(owner) = app.theme.keys.owner(&binding, Some(action)) {
                    app.theme
                        .keys
                        .get_mut(owner)
                        .retain(|b| !b.eq_ignore_ascii_case(&binding));
                    app.toast(format!(
                        "{} moved here from “{}”",
                        sc.label(),
                        owner.label()
                    ));
                }
                let list = app.theme.keys.get_mut(action);
                if !list.iter().any(|b| b.eq_ignore_ascii_case(&binding)) {
                    list.push(binding);
                }
                app.settings.capturing = None;
                mark_edited(app);
            }
            Some(Err(())) => app.settings.capturing = None,
            None => ui.ctx().request_repaint(),
        }
    }

    ui.label(
        RichText::new("Click a shortcut to remove it, + to add one (then press the keys; Esc cancels). Mouse side buttons work too.")
            .color(pal.faint)
            .size(12.0),
    );
    ui.add_space(4.0);
    let mut remove = None;
    let mut record = None;
    for action in Action::ALL {
        let current: Vec<String> = app.theme.keys.get(action).to_vec();
        let capturing = app.settings.capturing == Some(action);
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui.label(RichText::new(action.label()).color(pal.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let add = if capturing { "Press keys…" } else { "+" };
                let b = egui::Button::new(
                    RichText::new(add)
                        .color(if capturing {
                            pal.on_accent()
                        } else {
                            pal.muted
                        })
                        .size(12.5),
                )
                .fill(if capturing {
                    pal.accent
                } else {
                    pal.surface_hover
                })
                .corner_radius(pal.r_small());
                if ui.add(b).on_hover_text("Add a shortcut").clicked() {
                    record = Some(if capturing { None } else { Some(action) });
                }
                for binding in current.iter().rev() {
                    let label = Shortcut::parse(binding)
                        .map_or_else(|| format!("{binding} (invalid)"), |s| s.label());
                    let chip = egui::Button::new(
                        RichText::new(label).color(pal.text).size(12.5).monospace(),
                    )
                    .fill(pal.surface_active)
                    .stroke(pal.border)
                    .corner_radius(pal.r_small());
                    if ui.add(chip).on_hover_text("Click to remove").clicked() {
                        remove = Some((action, binding.clone()));
                    }
                }
                if current.is_empty() && !capturing {
                    ui.label(RichText::new("none").color(pal.faint).size(12.0));
                }
            });
        });
    }
    if let Some(r) = record {
        app.settings.capturing = r;
    }
    if let Some((action, binding)) = remove {
        app.theme.keys.get_mut(action).retain(|b| *b != binding);
        mark_edited(app);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        autosave_note(ui, &pal);
        if plain_button(ui, &pal, "Reset shortcuts").clicked() {
            app.theme.keys = Keymap::default();
            app.settings.capturing = None;
            mark_edited(app);
        }
    });
}

fn set_theme(app: &mut NocturneApp, ctx: &egui::Context, t: Theme) {
    app.theme = t;
    app.pal = Palette::from_theme(&app.theme);
    app.accent_anim = app.pal.accent;
    theme::apply_style(ctx, &app.theme, &app.pal);
}

fn storage(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let (art, audio) = app.settings.cache.unwrap_or((0, 0));
    let known = app.settings.cache.is_some();
    let size = |b: u64| if known { human_bytes(b) } else { "…".into() };
    row(
        ui,
        &pal,
        "Album art cache",
        &app.paths.art_dir().display().to_string(),
        |ui| {
            if plain_button(ui, &pal, "Clear").clicked() {
                app.backend.send(Command::ClearArtCache);
            }
            ui.label(RichText::new(size(art)).color(pal.muted));
        },
    );
    row(
        ui,
        &pal,
        "Audio cache",
        &app.paths.audio_dir().display().to_string(),
        |ui| {
            if plain_button(ui, &pal, "Clear").clicked() {
                app.backend.send(Command::ClearAudioCache);
            }
            ui.label(RichText::new(size(audio)).color(pal.muted));
        },
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if plain_button(ui, &pal, "Open config folder").clicked() {
            open_path(&app.paths.config_dir);
        }
        if plain_button(ui, &pal, "Open cache folder").clicked() {
            open_path(&app.paths.cache_dir);
        }
    });
}

fn diagnostics(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    ui.label(
        RichText::new(
            "Checks your login, Web API token and library access the same way the app uses them.",
        )
        .color(pal.muted)
        .size(12.0),
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let running = app.diag_running;
        if ui
            .add_enabled(
                !running,
                egui::Button::new(RichText::new("Run checks").color(pal.on_accent()))
                    .fill(pal.accent)
                    .corner_radius(pal.r_small()),
            )
            .clicked()
        {
            app.diag_running = true;
            app.diagnostics = None;
            app.backend.send(Command::Diagnose);
        }
        if running {
            ui.add(egui::Spinner::new().size(14.0).color(pal.muted));
        }
        if plain_button(ui, &pal, "Open log file").clicked() {
            open_path(&app.paths.cache_dir.join("nocturne.log"));
        }
    });
    if let Some(checks) = &app.diagnostics {
        ui.add_space(6.0);
        egui::Grid::new("diag")
            .num_columns(3)
            .spacing(vec2(10.0, 6.0))
            .show(ui, |ui| {
                for c in checks {
                    let (mark, col) = if c.ok {
                        ("✓", pal.accent)
                    } else {
                        ("✗", Color32::from_rgb(240, 110, 110))
                    };
                    ui.label(RichText::new(mark).color(col).strong());
                    ui.label(RichText::new(c.name).color(pal.text));
                    ui.add(
                        egui::Label::new(RichText::new(&c.detail).color(pal.muted).size(12.5))
                            .wrap(),
                    );
                    ui.end_row();
                }
            });
    }
}

fn about(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    ui.label(RichText::new(format!("Nocturne {}", env!("CARGO_PKG_VERSION"))).color(pal.text));
    ui.label(
        RichText::new("librespot 0.8 · egui 0.38 · MPRIS: org.mpris.MediaPlayer2.nocturne")
            .color(pal.muted)
            .size(12.0),
    );
    ui.add_space(6.0);
    egui::Grid::new("shortcuts")
        .num_columns(2)
        .spacing(vec2(24.0, 4.0))
        .show(ui, |ui| {
            for (k, v) in [
                ("Space", "Play / pause"),
                ("Ctrl + ← / →", "Previous / next"),
                ("Ctrl + ↑ / ↓", "Volume"),
                ("/  ·  Ctrl + F", "Search"),
                ("Backspace  ·  Alt + ←", "Back"),
            ] {
                ui.label(
                    RichText::new(k)
                        .font(FontId::monospace(12.0))
                        .color(pal.text),
                );
                ui.label(RichText::new(v).color(pal.muted).size(12.5));
                ui.end_row();
            }
        });
}
