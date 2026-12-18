//! Screens and layout.

use std::sync::Arc;

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Id, Layout, Margin, Rect,
    RichText, Sense, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};

use super::theme::{Palette, SEMIBOLD, lerp_color};
use super::widgets::{self as w, ANIM, Icon};
use super::{LyricsState, NewPlaylist, NocturneApp, Phase, View};
use crate::api::model::*;
use crate::backend::{Command, ListKey};
use crate::config::{BarButtons, Layout as Sizes};
use crate::player::{PlayerCommand, Repeat, Status};

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// Paint the translucent window background. Unrounded on purpose: Hyprland
/// rounds (and blurs) the window itself; see README for the matching rules.
fn paint_background(app: &NocturneApp, ui: &Ui) {
    let r = ui.ctx().content_rect();
    ui.painter().rect_filled(r, CornerRadius::ZERO, app.pal.bg);
}

// ---------------------------------------------------------------------------
// Login

pub fn login_screen(app: &mut NocturneApp, ui: &mut Ui) {
    paint_background(app, ui);
    let pal = app.pal;
    let area = ui.ctx().content_rect();
    drag_area(ui, Rect::from_min_size(area.min, vec2(area.width(), 48.0)));

    let card = Rect::from_center_size(area.center(), vec2(360.0, 260.0));
    ui.painter()
        .rect(card, pal.r(), pal.surface, pal.border, StrokeKind::Inside);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(card.shrink(28.0))
            .layout(Layout::top_down(Align::Center)),
    );
    let ui = &mut child;
    ui.add_space(6.0);
    ui.label(
        RichText::new("Nocturne")
            .font(semibold(26.0))
            .color(pal.text),
    );
    ui.add_space(4.0);

    let (msg, waiting) = match &app.phase {
        Phase::Starting(s) => (Some(s.clone()), true),
        Phase::Login { message, waiting } => (message.clone(), *waiting),
        Phase::Ready => (None, false),
    };
    ui.label(RichText::new("Spotify, quietly.").color(pal.muted));
    ui.add_space(28.0);

    if waiting {
        ui.add(egui::Spinner::new().size(22.0).color(pal.accent));
        ui.add_space(10.0);
        let text = msg.unwrap_or_else(|| "Complete the login in your browser…".into());
        ui.label(RichText::new(text).color(pal.muted).size(12.5));
        if matches!(app.phase, Phase::Login { .. }) {
            ui.add_space(14.0);
            auth_buttons(app, ui);
        }
    } else {
        let (rect, resp) = ui.allocate_exact_size(vec2(220.0, 40.0), Sense::click());
        let hover = ui
            .ctx()
            .animate_bool_with_time(resp.id.with("h"), resp.hovered(), ANIM);
        let fill = lerp_color(pal.accent, Color32::WHITE, 0.12 * hover);
        ui.painter()
            .rect_filled(rect.expand(hover * 1.5), CornerRadius::same(20), fill);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Log in with Spotify",
            semibold(14.0),
            pal.on_accent(),
        );
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            app.phase = Phase::Login {
                message: Some("Complete the login in your browser…".into()),
                waiting: true,
            };
            app.backend.send(Command::Login);
        }
        ui.add_space(14.0);
        let text =
            msg.unwrap_or_else(|| "Requires Spotify Premium. Opens your browser once.".into());
        ui.label(RichText::new(text).color(pal.muted).size(12.0));
    }
}

/// Empty area that moves the window when dragged (floating windows).
fn drag_area(ui: &mut Ui, rect: Rect) {
    let resp = ui.interact(
        rect,
        Id::unique("drag_area").with(rect.min.x as i32),
        Sense::click_and_drag(),
    );
    if resp.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

// ---------------------------------------------------------------------------
// Main layout

/// "Open again" / "Copy link" / "Cancel" for an in-progress browser login.
fn auth_buttons(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let url = app.auth_flow.as_ref().and_then(|f| f.url.clone());
    ui.horizontal(|ui| {
        let link = |ui: &mut Ui, text: &str| {
            ui.add(egui::Button::new(RichText::new(text).color(pal.muted).size(12.5)).frame(false))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
        };
        // Centre the row within the parent.
        let w = if url.is_some() { 230.0 } else { 60.0 };
        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
        if let Some(url) = &url {
            if link(ui, "Open again").clicked() {
                let _ = std::process::Command::new("xdg-open").arg(url).spawn();
            }
            if link(ui, "Copy link").clicked() {
                ui.ctx().copy_text(url.clone());
                app.toast("Login link copied — paste it into your browser");
            }
        }
        if link(ui, "Cancel").clicked() {
            app.backend.cancel_login();
        }
    });
}

/// Modal shown while a browser authorization runs from inside the app.
fn auth_overlay(app: &mut NocturneApp, ui: &mut Ui) {
    let Some(label) = app.auth_flow.as_ref().map(|f| f.label.clone()) else {
        return;
    };
    let pal = app.pal;
    let frame = Frame::new()
        .fill(
            lerp_color(pal.bg, Color32::from_rgb(16, 16, 22), 0.7)
                .to_opaque()
                .gamma_multiply(0.96),
        )
        .stroke(pal.border)
        .corner_radius(pal.r())
        .inner_margin(Margin::same(26));
    egui::Modal::new(Id::unique("auth_overlay"))
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(120))
        .show(ui.ctx(), |ui| {
            ui.set_width(340.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(label).font(semibold(18.0)).color(pal.text));
                ui.add_space(14.0);
                ui.add(egui::Spinner::new().size(20.0).color(pal.accent));
                ui.add_space(10.0);
                ui.label(
                    RichText::new("Approve access in your browser. This window updates by itself.")
                        .color(pal.muted)
                        .size(12.5),
                );
                ui.add_space(12.0);
                auth_buttons(app, ui);
            });
        });
}

/// Contextual setup / problem banner above the content.
fn banner(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let info = app.settings.token.as_ref();
    let needs_auth = info.is_some_and(|t| t.configured_client.is_some() && !t.custom_authorized);
    let has_custom = info.is_some_and(|t| t.custom_authorized);
    enum Action {
        Authorize,
        Settings,
        Retry,
    }
    let (text, button, action) = if needs_auth {
        (
            "Finish setting up your client ID so Spotify doesn't rate-limit your library.",
            "Authorize",
            Action::Authorize,
        )
    } else if app.rate_limited && !has_custom {
        (
            "Spotify is rate-limiting the shared client. Add your own client ID to fix this.",
            "Open Settings",
            Action::Settings,
        )
    } else if app.rate_limited {
        (
            "Spotify is rate-limiting requests right now.",
            "Retry",
            Action::Retry,
        )
    } else {
        return;
    };
    ui.add_space(8.0);
    Frame::new()
        .fill(pal.accent.gamma_multiply(0.14))
        .stroke(egui::Stroke::new(1.0, pal.accent.gamma_multiply(0.45)))
        .corner_radius(pal.r_small())
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(text).color(pal.text).size(13.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let b =
                        egui::Button::new(RichText::new(button).color(pal.on_accent()).size(12.5))
                            .fill(pal.accent)
                            .corner_radius(pal.r_small());
                    if ui.add_enabled(app.auth_flow.is_none(), b).clicked() {
                        match action {
                            Action::Authorize => app.backend.send(Command::AuthorizeClient),
                            Action::Settings => app.navigate(View::Settings),
                            Action::Retry => app.retry_library(),
                        }
                    }
                });
            });
        });
}

/// Invisible drag strip for resizing a panel; returns the drag delta along
/// its axis while dragged. Shows a thin accent line on hover.
fn resize_handle(
    ui: &mut Ui,
    rect: Rect,
    id: &str,
    horizontal: bool,
    pal: &Palette,
) -> Option<f32> {
    let resp = ui.interact(rect, Id::unique(id), Sense::drag());
    let cursor = if horizontal {
        egui::CursorIcon::ResizeHorizontal
    } else {
        egui::CursorIcon::ResizeVertical
    };
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(cursor);
        let c = rect.center();
        let (a, b) = if horizontal {
            (
                pos2(c.x, rect.top() + 12.0),
                pos2(c.x, rect.bottom() - 12.0),
            )
        } else {
            (
                pos2(rect.left() + 12.0, c.y),
                pos2(rect.right() - 12.0, c.y),
            )
        };
        ui.painter().line_segment(
            [a, b],
            egui::Stroke::new(2.0, pal.accent.gamma_multiply(0.7)),
        );
    }
    resp.dragged().then(|| {
        let d = resp.drag_delta();
        if horizontal { d.x } else { d.y }
    })
}

pub fn main_layout(app: &mut NocturneApp, ui: &mut Ui) {
    auth_overlay(app, ui);
    new_playlist_dialog(app, ui);
    delete_dialog(app, ui);
    add_to_dialog(app, ui);
    paint_background(app, ui);
    let lay = app.theme.layout.clone();
    let m = lay.panel_gap.round() as i8;
    ui.ctx()
        .data_mut(|d| d.insert_temp(Id::unique("card_width"), lay.card_width));

    let bar = egui::Panel::bottom("now_playing")
        .exact_size(lay.bar_height + lay.panel_gap)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin {
            left: m,
            right: m,
            top: 0,
            bottom: m,
        }))
        .show(ui, |ui| now_playing(app, ui));
    // Drag the bar's top edge to resize it.
    let top = bar.response.rect.top();
    if let Some(dy) = resize_handle(
        ui,
        Rect::from_min_max(
            pos2(bar.response.rect.left(), top - 4.0),
            pos2(bar.response.rect.right(), top + 3.0),
        ),
        "bar_resize",
        false,
        &app.pal,
    ) {
        let l = &mut app.theme.layout;
        l.bar_height = (l.bar_height - dy).clamp(*Sizes::BAR.start(), *Sizes::BAR.end());
        super::settings::mark_edited(app);
    }

    // Never let the sidebar take more than 40% of a narrow window.
    let sidebar_w = lay
        .sidebar_width
        .min((ui.available_width() * 0.4).max(*Sizes::SIDEBAR.start()))
        + lay.panel_gap;
    let side = egui::Panel::left("sidebar")
        .exact_size(sidebar_w)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin {
            left: m,
            right: 0,
            top: m,
            bottom: m,
        }))
        .show(ui, |ui| sidebar(app, ui));
    // Drag the sidebar's right edge to resize it.
    let right = side.response.rect.right();
    if let Some(dx) = resize_handle(
        ui,
        Rect::from_min_max(
            pos2(right, side.response.rect.top()),
            pos2(right + lay.panel_gap.max(6.0), side.response.rect.bottom()),
        ),
        "sidebar_resize",
        true,
        &app.pal,
    ) {
        let l = &mut app.theme.layout;
        l.sidebar_width =
            (sidebar_w - lay.panel_gap + dx).clamp(*Sizes::SIDEBAR.start(), *Sizes::SIDEBAR.end());
        super::settings::mark_edited(app);
    }

    egui::CentralPanel::no_frame().show(ui, |ui| {
        Frame::new()
            .inner_margin(Margin {
                left: 22,
                right: 18,
                top: 14,
                bottom: m,
            })
            .show(ui, |ui| {
                top_bar(app, ui);
                banner(app, ui);
                ui.add_space(6.0);
                match app.view.clone() {
                    View::Home => home(app, ui),
                    View::Search => search(app, ui),
                    View::Settings => super::settings::view(app, ui),
                    View::Lyrics => lyrics_view(app, ui),
                    View::Queue => queue_view(app, ui),
                    View::Podcasts => podcasts_view(app, ui),
                    View::List {
                        key,
                        title,
                        subtitle,
                        image,
                    } => list_view(app, ui, &key, &title, &subtitle, image),
                }
            });
    });
}

fn sidebar(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    w::surface_frame(&pal)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());

            // Brand / drag strip.
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            drag_area(ui, rect);
            ui.painter()
                .circle_filled(pos2(rect.left() + 14.0, rect.center().y), 4.0, pal.accent);
            ui.painter().text(
                pos2(rect.left() + 26.0, rect.center().y),
                Align2::LEFT_CENTER,
                "Nocturne",
                semibold(15.0),
                pal.text,
            );
            ui.add_space(4.0);

            let is = |v: &View, k: &ListKey| matches!(v, View::List { key, .. } if key == k);
            if w::nav_item(ui, &pal, Some(Icon::Home), "Home", app.view == View::Home).clicked() {
                app.navigate(View::Home);
            }
            if w::nav_item(
                ui,
                &pal,
                Some(Icon::Search),
                "Search",
                app.view == View::Search,
            )
            .clicked()
            {
                app.navigate(View::Search);
            }
            if w::nav_item(
                ui,
                &pal,
                Some(Icon::Heart),
                "Liked Songs",
                is(&app.view, &ListKey::Liked),
            )
            .clicked()
            {
                app.navigate(View::List {
                    key: ListKey::Liked,
                    title: "Liked Songs".into(),
                    subtitle: "Collection".into(),
                    image: None,
                });
            }

            if app.theme.layout.show_podcasts
                && w::nav_item(
                    ui,
                    &pal,
                    Some(Icon::Podcast),
                    "Podcasts",
                    app.view == View::Podcasts
                        || matches!(
                            &app.view,
                            View::List {
                                key: ListKey::Show(_),
                                ..
                            }
                        ),
                )
                .clicked()
            {
                app.navigate(View::Podcasts);
            }

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("PLAYLISTS")
                        .size(11.0)
                        .color(pal.faint)
                        .extra_letter_spacing(1.2),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(4.0);
                    if w::icon_button(ui, &pal, Icon::Plus, 22.0, false)
                        .on_hover_text("New playlist")
                        .clicked()
                    {
                        app.new_playlist = Some(NewPlaylist {
                            focus: true,
                            ..Default::default()
                        });
                    }
                });
            });
            ui.add_space(4.0);

            let footer_h = 40.0;
            let list_h = (ui.available_height() - footer_h - 6.0).max(0.0);
            egui::ScrollArea::vertical()
                .id_salt("sidebar_playlists")
                .max_height(list_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let playlists = app.playlists.clone();
                    for p in &playlists {
                        let sel = is(&app.view, &ListKey::Playlist(p.id.clone()));
                        if w::nav_item(ui, &pal, None, &p.name, sel).clicked() {
                            app.open_playlist(p);
                        }
                    }
                    if playlists.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.label(RichText::new("Loading…").color(pal.faint).size(12.0));
                        });
                    }
                });

            // Footer: user + logout.
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let initial = app
                    .user
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_uppercase()
                    .to_string();
                let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), 13.0, pal.accent.gamma_multiply(0.25));
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    initial,
                    semibold(12.0),
                    pal.accent,
                );
                let name_w = ui.available_width() - 40.0;
                let g = w::elided(ui, &app.user, FontId::proportional(13.0), pal.muted, name_w);
                ui.add(egui::Label::new(g).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let on = app.view == View::Settings;
                    if w::icon_button(ui, &pal, Icon::Settings, 28.0, on)
                        .on_hover_text("Settings")
                        .clicked()
                    {
                        app.navigate(View::Settings);
                    }
                });
            });
        });
}

fn top_bar(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let h = 36.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let ui = &mut child;

    let can_back = !app.history.is_empty();
    ui.add_enabled_ui(can_back, |ui| {
        if w::icon_button(ui, &pal, Icon::Back, 30.0, false).clicked() {
            app.back();
        }
    });
    ui.add_space(8.0);

    if app.view == View::Search {
        let edit = egui::TextEdit::singleline(&mut app.search_text)
            .hint_text("What do you want to listen to?")
            .desired_width(ui.available_width().min(420.0))
            .font(FontId::proportional(14.0))
            .frame(
                Frame::new()
                    .fill(pal.surface_hover)
                    .stroke(pal.border)
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(Margin::symmetric(14, 8)),
            );
        let resp = ui.add(edit);
        if app.focus_search {
            resp.request_focus();
            app.focus_search = false;
        }
        if resp.changed() {
            app.search_edited = Some(std::time::Instant::now());
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            app.search_edited = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        }
        if app.search_loading {
            ui.add(egui::Spinner::new().size(14.0).color(pal.muted));
        }
    }

    // Remaining space drags the window.
    let rest = Rect::from_min_max(pos2(ui.cursor().left(), rect.top()), rect.max);
    if rest.width() > 0.0 {
        drag_area(ui, rest);
    }
}

// ---------------------------------------------------------------------------
// Views

fn greeting() -> &'static str {
    use chrono::Timelike;
    match chrono::Local::now().hour() {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

fn home(app: &mut NocturneApp, ui: &mut Ui) {
    use crate::config::HomeSection as H;
    let pal = app.pal;
    let cfg = app.theme.home.clone();
    // Fetch what the chosen sections need.
    if cfg.shows(H::Podcasts) && app.shows.is_none() && !app.shows_requested {
        app.shows_requested = true;
        app.backend.send(Command::LoadShows);
    }
    if cfg.shows(H::LikedSongs) {
        app.load_list(ListKey::Liked, crate::backend::ListSource::None, false);
    }
    let show_album = app.theme.layout.show_album_column;
    let cards = cfg.card_limit as usize;
    let songs = cfg.song_limit as usize;

    egui::ScrollArea::vertical()
        .id_salt("home")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(10.0);
            let mut shown = 0;
            for item in cfg.sections.iter().filter(|i| i.show) {
                match item.section {
                    H::Greeting => {
                        let first = app.user.split_whitespace().next().unwrap_or("").to_string();
                        w::heading(ui, &pal, &format!("{}, {first}", greeting()), 28.0);
                    }
                    H::Playlists => {
                        if app.playlists.is_empty() {
                            continue;
                        }
                        w::heading(ui, &pal, "Your playlists", 17.0);
                        ui.add_space(8.0);
                        let playlists: Vec<_> = app.playlists.iter().take(cards).cloned().collect();
                        let mut open = None;
                        card_grid(ui, |ui, width| {
                            for p in &playlists {
                                let tex = p
                                    .image
                                    .as_deref()
                                    .and_then(|u| app.art.get(u))
                                    .map(|a| a.tex);
                                if w::card(ui, &pal, tex.as_ref(), &p.name, &p.owner, width, false)
                                    .clicked()
                                {
                                    open = Some(p.clone());
                                }
                            }
                        });
                        if let Some(p) = open {
                            app.open_playlist(&p);
                        }
                    }
                    H::Podcasts => {
                        let Some(v) = app.shows.clone().filter(|v| !v.is_empty()) else {
                            continue;
                        };
                        w::heading(ui, &pal, "Your podcasts", 17.0);
                        ui.add_space(8.0);
                        let v: Vec<_> = v.into_iter().take(cards).collect();
                        if let Some(sh) = show_grid(app, ui, &v) {
                            app.open_show(&sh);
                        }
                    }
                    H::RecentlyPlayed | H::LikedSongs => {
                        let (key, title, empty) = if item.section == H::RecentlyPlayed {
                            (
                                ListKey::Recent,
                                "Recently played",
                                "Nothing yet — go play something.",
                            )
                        } else {
                            (
                                ListKey::Liked,
                                "Recently liked songs",
                                "No liked songs yet.",
                            )
                        };
                        w::heading(ui, &pal, title, 17.0);
                        ui.add_space(6.0);
                        let tracks = app
                            .lists
                            .get(&key)
                            .map(|l| l.tracks.clone())
                            .unwrap_or_default();
                        if tracks.is_empty() {
                            ui.label(RichText::new(empty).color(pal.muted));
                        } else {
                            column_header(ui, &pal, show_album);
                            let ctx_key = (key == ListKey::Liked).then_some(&key);
                            let context = if key == ListKey::Liked {
                                "Liked Songs"
                            } else {
                                "Recently played"
                            };
                            for i in 0..tracks.len().min(songs) {
                                let a = track_row(app, ui, &key, &tracks, i, show_album);
                                apply_row_action(app, ui, a, &tracks, context, ctx_key);
                            }
                        }
                    }
                }
                shown += 1;
                ui.add_space(22.0);
            }
            if shown == 0 {
                ui.label(
                    RichText::new(
                        "Your Home page is empty. Choose what it shows in Settings → Home page.",
                    )
                    .color(pal.muted),
                );
            }
            ui.add_space(20.0);
        });
}

/// Lay out fixed-width cards in a wrapping grid that fills the width.
fn card_grid(ui: &mut Ui, add: impl FnOnce(&mut Ui, f32)) {
    let avail = ui.available_width();
    let min_w = ui
        .ctx()
        .data(|d| d.get_temp::<f32>(Id::unique("card_width")))
        .unwrap_or(158.0);
    let cols = ((avail + 12.0) / (min_w + 12.0)).floor().max(1.0);
    let width = ((avail - (cols - 1.0) * 12.0) / cols).floor() - 0.5;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
        ui.horizontal_wrapped(|ui| add(ui, width));
    });
}

fn search(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let Some(res) = app.search_results.clone() else {
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            w::paint_icon(ui, r, Icon::Search, pal.faint);
            ui.add_space(8.0);
            ui.label(RichText::new("Search songs, artists, albums and playlists").color(pal.muted));
        });
        return;
    };

    egui::ScrollArea::vertical()
        .id_salt("search")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(8.0);
            if !res.tracks.is_empty() {
                w::heading(ui, &pal, "Songs", 17.0);
                ui.add_space(6.0);
                let tracks = Arc::new(res.tracks.clone());
                let key = ListKey::Artist(format!("search:{}", res.query));
                for i in 0..tracks.len() {
                    let a = track_row(
                        app,
                        ui,
                        &key,
                        &tracks,
                        i,
                        app.theme.layout.show_album_column,
                    );
                    apply_row_action(app, ui, a, &tracks, &format!("Search: {}", res.query), None);
                }
                ui.add_space(22.0);
            }
            if !res.artists.is_empty() {
                w::heading(ui, &pal, "Artists", 17.0);
                ui.add_space(8.0);
                let mut open = None;
                card_grid(ui, |ui, width| {
                    for a in &res.artists {
                        let tex = a
                            .image
                            .as_deref()
                            .and_then(|u| app.art.get(u))
                            .map(|a| a.tex);
                        if w::card(ui, &pal, tex.as_ref(), &a.name, "Artist", width, true).clicked()
                        {
                            open = Some(a.clone());
                        }
                    }
                });
                if let Some(a) = open {
                    app.open_artist(&a.id, &a.name, a.image.clone());
                }
                ui.add_space(22.0);
            }
            if !res.albums.is_empty() {
                w::heading(ui, &pal, "Albums", 17.0);
                ui.add_space(8.0);
                let mut open = None;
                card_grid(ui, |ui, width| {
                    for a in &res.albums {
                        let tex = a
                            .image
                            .as_deref()
                            .and_then(|u| app.art.get(u))
                            .map(|a| a.tex);
                        if w::card(ui, &pal, tex.as_ref(), &a.name, &a.artists, width, false)
                            .clicked()
                        {
                            open = Some(a.clone());
                        }
                    }
                });
                if let Some(a) = open {
                    app.open_album(&a);
                }
                ui.add_space(22.0);
            }
            if !res.playlists.is_empty() {
                w::heading(ui, &pal, "Playlists", 17.0);
                ui.add_space(8.0);
                let mut open = None;
                card_grid(ui, |ui, width| {
                    for p in &res.playlists {
                        let tex = p
                            .image
                            .as_deref()
                            .and_then(|u| app.art.get(u))
                            .map(|a| a.tex);
                        if w::card(ui, &pal, tex.as_ref(), &p.name, &p.owner, width, false)
                            .clicked()
                        {
                            open = Some(p.clone());
                        }
                    }
                });
                if let Some(p) = open {
                    app.open_playlist(&p);
                }
                ui.add_space(22.0);
            }
            if !res.shows.is_empty() {
                w::heading(ui, &pal, "Podcasts", 17.0);
                ui.add_space(8.0);
                if let Some(sh) = show_grid(app, ui, &res.shows) {
                    app.open_show(&sh);
                }
            }
            if res.tracks.is_empty()
                && res.albums.is_empty()
                && res.artists.is_empty()
                && res.playlists.is_empty()
                && res.shows.is_empty()
            {
                ui.label(RichText::new(format!("No results for “{}”", res.query)).color(pal.muted));
            }
            ui.add_space(20.0);
        });
}

fn list_view(
    app: &mut NocturneApp,
    ui: &mut Ui,
    key: &ListKey,
    title: &str,
    subtitle: &str,
    image: Option<String>,
) {
    let pal = app.pal;
    let (tracks, total, loading) = app
        .lists
        .get(key)
        .map(|l| (l.tracks.clone(), l.total, l.loading))
        .unwrap_or_default();

    // Header.
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(128.0), Sense::hover());
        let img = image
            .clone()
            .or_else(|| tracks.first().and_then(|t| t.art_large.clone()));
        if *key == ListKey::Liked {
            ui.painter()
                .rect_filled(r, pal.r(), pal.accent.gamma_multiply(0.22));
            w::paint_icon(ui, r.shrink(40.0), Icon::Heart, pal.accent);
            ui.painter()
                .rect_stroke(r, pal.r(), pal.border, StrokeKind::Inside);
        } else {
            let tex = img.as_deref().and_then(|u| app.art.get(u)).map(|a| a.tex);
            let round = matches!(key, ListKey::Artist(_));
            w::paint_art(ui, &pal, r, tex.as_ref(), pal.r(), round);
        }
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.add_space(14.0);
            ui.label(
                RichText::new(subtitle.to_uppercase())
                    .size(11.0)
                    .color(pal.muted)
                    .extra_letter_spacing(1.0),
            );
            ui.add_space(2.0);
            let g = w::elided(ui, title, semibold(30.0), pal.text, ui.available_width());
            ui.add(egui::Label::new(g).selectable(false));
            let count = total.unwrap_or(tracks.len() as u32);
            let mins: u64 = tracks.iter().map(|t| t.duration_ms as u64).sum::<u64>() / 60_000;
            let meta = if mins >= 60 {
                format!("{count} songs · {} hr {} min", mins / 60, mins % 60)
            } else {
                format!("{count} songs · {mins} min")
            };
            ui.label(RichText::new(meta).color(pal.muted).size(12.5));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let playing_here = app.snap.context.as_deref() == Some(title)
                    && app.snap.status == Status::Playing;
                if w::play_button(ui, &pal, playing_here, 42.0).clicked() && !tracks.is_empty() {
                    if app.snap.context.as_deref() == Some(title)
                        && app.snap.status != Status::Stopped
                    {
                        app.cmd(PlayerCommand::PlayPause);
                    } else {
                        let start = if app.snap.shuffle {
                            fastrand_index(tracks.len())
                        } else {
                            0
                        };
                        app.play_list(tracks.clone(), start, title, Some(key));
                    }
                }
                ui.add_space(6.0);
                if w::icon_button(ui, &pal, Icon::Shuffle, 34.0, app.snap.shuffle)
                    .on_hover_text("Shuffle")
                    .clicked()
                {
                    app.cmd(PlayerCommand::ToggleShuffle);
                }
                let share_uri = match key {
                    ListKey::Playlist(id) => Some(format!("spotify:playlist:{id}")),
                    ListKey::Album(id) => Some(format!("spotify:album:{id}")),
                    ListKey::Artist(id) => Some(format!("spotify:artist:{id}")),
                    ListKey::Show(id) => Some(format!("spotify:show:{id}")),
                    _ => None,
                };
                if let ListKey::Show(id) = key {
                    let saved = app.show_saved(id);
                    let icon = if saved {
                        Icon::HeartFilled
                    } else {
                        Icon::Heart
                    };
                    let tip = if saved {
                        "Unfollow podcast"
                    } else {
                        "Follow podcast"
                    };
                    if w::icon_button(ui, &pal, icon, 34.0, saved)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        let shows = app.shows.get_or_insert_with(Vec::new);
                        if saved {
                            shows.retain(|s| s.id != *id);
                        } else {
                            shows.insert(
                                0,
                                ShowSummary {
                                    id: id.clone(),
                                    name: title.to_string(),
                                    publisher: subtitle
                                        .strip_prefix("Podcast · ")
                                        .unwrap_or("")
                                        .to_string(),
                                    image_small: image.clone(),
                                    image: image.clone(),
                                },
                            );
                        }
                        app.backend.send(Command::SetInLibrary {
                            uri: format!("spotify:show:{id}"),
                            on: !saved,
                        });
                        app.toast(if saved {
                            "Podcast unfollowed"
                        } else {
                            "Following podcast"
                        });
                    }
                }
                if let ListKey::Playlist(id) = key {
                    playlist_menu(app, ui, id, title);
                }
                if let Some(uri) = share_uri
                    && w::icon_button(ui, &pal, Icon::Share, 34.0, false)
                        .on_hover_text("Copy link")
                        .clicked()
                {
                    app.share(ui.ctx(), &uri, &format!("“{title}”"));
                }
                if !tracks.is_empty() && !matches!(key, ListKey::Show(_)) {
                    let uris: Vec<String> = tracks
                        .iter()
                        .filter(|t| t.playable)
                        .map(|t| t.uri.clone())
                        .collect();
                    if w::icon_button(ui, &pal, Icon::Plus, 34.0, false)
                        .on_hover_text("Add all to a playlist")
                        .clicked()
                    {
                        let n = uris.len();
                        let what = if n == 1 {
                            "1 song".to_string()
                        } else {
                            format!("{n} songs from “{title}”")
                        };
                        app.open_add_to(uris, what, title.to_string());
                    }
                }
                if loading {
                    ui.add_space(6.0);
                    ui.add(egui::Spinner::new().size(14.0).color(pal.muted));
                }
            });
        });
    });
    ui.add_space(14.0);

    let show_album =
        app.theme.layout.show_album_column && !matches!(key, ListKey::Album(_) | ListKey::Show(_));
    column_header(ui, &pal, show_album);
    if tracks.is_empty() && !loading {
        ui.add_space(20.0);
        ui.label(RichText::new("No tracks here.").color(pal.muted));
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt(("list", format!("{key:?}")))
        .auto_shrink([false, false])
        .show_rows(
            ui,
            app.theme.layout.row_height,
            tracks.len(),
            |ui, range| {
                for i in range {
                    let a = track_row(app, ui, key, &tracks, i, show_album);
                    apply_row_action(app, ui, a, &tracks, title, Some(key));
                }
            },
        );
}

fn fastrand_index(n: usize) -> usize {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0);
    if n == 0 { 0 } else { t % n }
}

// ---------------------------------------------------------------------------
// Track rows

struct Cols {
    idx: Rect,
    art: Rect,
    title: Rect,
    album: Option<Rect>,
    dur: Rect,
}

fn columns(row: Rect, show_album: bool) -> Cols {
    let idx = Rect::from_min_size(row.min, vec2(40.0, row.height()));
    let art_size = (row.height() - 16.0).clamp(24.0, 64.0);
    let art = Rect::from_center_size(
        pos2(row.left() + 41.0 + art_size / 2.0, row.center().y),
        Vec2::splat(art_size),
    );
    let dur = Rect::from_min_max(pos2(row.right() - 122.0, row.top()), row.max);
    let x0 = art.right() + 12.0;
    let span = dur.left() - x0 - 12.0;
    let album_visible = show_album && row.width() > 620.0;
    let title_w = if album_visible { span * 0.58 } else { span };
    let title = Rect::from_min_max(pos2(x0, row.top()), pos2(x0 + title_w, row.bottom()));
    let album = album_visible.then(|| {
        Rect::from_min_max(
            pos2(title.right() + 16.0, row.top()),
            pos2(dur.left() - 8.0, row.bottom()),
        )
    });
    Cols {
        idx,
        art,
        title,
        album,
        dur,
    }
}

fn column_header(ui: &mut Ui, pal: &Palette, show_album: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let c = columns(rect, show_album);
    let f = FontId::proportional(11.5);
    let p = ui.painter();
    p.text(
        c.idx.center(),
        Align2::CENTER_CENTER,
        "#",
        f.clone(),
        pal.faint,
    );
    p.text(
        pos2(c.title.left(), rect.center().y),
        Align2::LEFT_CENTER,
        "TITLE",
        f.clone(),
        pal.faint,
    );
    if let Some(a) = c.album {
        p.text(
            pos2(a.left(), rect.center().y),
            Align2::LEFT_CENTER,
            "ALBUM",
            f.clone(),
            pal.faint,
        );
    }
    p.text(
        pos2(c.dur.right() - 12.0, rect.center().y),
        Align2::RIGHT_CENTER,
        "TIME",
        f,
        pal.faint,
    );
    p.hline(rect.x_range(), rect.bottom(), pal.border);
    ui.add_space(4.0);
}

enum RowAction {
    None,
    Select,
    Play(usize),
    Enqueue(Track),
    Album(Track),
    Artist(Artist),
    /// Open the playlist picker for this song.
    AddTo(Track),
    /// Add straight to the quick-add playlist.
    QuickAdd(Track),
    Share(Track),
    CopyUri(String),
    ToggleLike(Track),
    RemoveFromPlaylist {
        playlist_id: String,
        uri: String,
    },
}

fn track_row(
    app: &mut NocturneApp,
    ui: &mut Ui,
    key: &ListKey,
    tracks: &Arc<Vec<Track>>,
    i: usize,
    show_album: bool,
) -> RowAction {
    let pal = app.pal;
    let t = &tracks[i];
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), app.theme.layout.row_height),
        Sense::click(),
    );
    if !ui.is_rect_visible(rect) {
        return RowAction::None;
    }
    let is_current = app.snap.track.as_ref().is_some_and(|c| c.uri == t.uri);
    let selected = app
        .selected
        .as_ref()
        .is_some_and(|(k, s)| k == key && *s == i);
    let hover = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), resp.hovered(), ANIM);
    let bg = if selected {
        pal.surface_active
    } else {
        pal.surface_hover.gamma_multiply(hover)
    };
    ui.painter().rect_filled(rect, pal.r_small(), bg);

    let c = columns(rect, show_album);
    let dim = if t.playable { 1.0 } else { 0.4 };
    let title_col = if is_current { pal.accent } else { pal.text }.gamma_multiply(dim);
    let muted = pal.muted.gamma_multiply(dim);

    // Index / playing indicator / hover play glyph.
    if is_current && app.snap.status == Status::Playing {
        eq_bars(ui, c.idx.center(), pal.accent);
    } else if hover > 0.5 && t.playable {
        w::paint_icon(
            ui,
            Rect::from_center_size(c.idx.center(), Vec2::splat(13.0)),
            Icon::Play,
            pal.text,
        );
    } else {
        ui.painter().text(
            c.idx.center(),
            Align2::CENTER_CENTER,
            (i + 1).to_string(),
            FontId::proportional(12.5),
            if is_current { pal.accent } else { pal.faint },
        );
    }

    let tex = t
        .art_small
        .as_deref()
        .and_then(|u| app.art.get(u))
        .map(|a| a.tex);
    w::paint_art(ui, &pal, c.art, tex.as_ref(), CornerRadius::same(6), false);

    let g = w::elided(
        ui,
        &t.name,
        FontId::proportional(14.0),
        title_col,
        c.title.width(),
    );
    ui.painter()
        .galley(pos2(c.title.left(), rect.center().y - 17.0), g, title_col);
    let g = w::elided(
        ui,
        &t.artist_line(),
        FontId::proportional(12.5),
        muted,
        c.title.width(),
    );
    ui.painter()
        .galley(pos2(c.title.left(), rect.center().y + 2.0), g, muted);
    if let Some(a) = c.album {
        let g = w::elided(ui, &t.album, FontId::proportional(13.0), muted, a.width());
        ui.painter()
            .galley(pos2(a.left(), rect.center().y - g.size().y / 2.0), g, muted);
    }
    ui.painter().text(
        pos2(c.dur.right() - 12.0, rect.center().y),
        Align2::RIGHT_CENTER,
        fmt_duration(t.duration_ms),
        FontId::proportional(12.5),
        muted,
    );

    let mut action = RowAction::None;
    // Heart: shown when liked, or while hovering the row.
    let is_track = t.uri.starts_with("spotify:track:");
    let liked = app.is_liked(&t.uri);
    if is_track {
        // "+" add to playlist, shown while hovering.
        let pr = Rect::from_center_size(
            pos2(c.dur.left() + 16.0, rect.center().y),
            Vec2::splat(22.0),
        );
        let presp = ui.interact(pr, resp.id.with("add"), Sense::click());
        if hover > 0.5 || presp.hovered() {
            let col = if presp.hovered() { pal.text } else { muted };
            w::paint_icon(ui, pr.shrink(4.0), Icon::Plus, col);
        }
        if presp.on_hover_text("Add to playlist").clicked() {
            action = RowAction::AddTo(t.clone());
        }
        let hr = Rect::from_center_size(
            pos2(c.dur.left() + 42.0, rect.center().y),
            Vec2::splat(22.0),
        );
        let hresp = ui.interact(hr, resp.id.with("heart"), Sense::click());
        if liked || hover > 0.5 || hresp.hovered() {
            let col = if liked {
                pal.accent
            } else if hresp.hovered() {
                pal.text
            } else {
                muted
            };
            let icon = if liked {
                Icon::HeartFilled
            } else {
                Icon::Heart
            };
            w::paint_icon(ui, hr.shrink(4.0), icon, col);
        }
        let tip = if liked {
            "Remove from Liked Songs"
        } else {
            "Save to Liked Songs"
        };
        if hresp.on_hover_text(tip).clicked() {
            action = RowAction::ToggleLike(t.clone());
        }
    }

    if resp.double_clicked() && t.playable {
        action = RowAction::Play(i);
    } else if resp.clicked() {
        action = RowAction::Select;
    }
    let editable = app.editable_playlists();
    let quick = app.quick_add_playlist();
    let removable = match key {
        ListKey::Playlist(id) if editable.iter().any(|p| p.id == *id) => Some(id.clone()),
        _ => None,
    };
    resp.context_menu(|ui| {
        ui.set_min_width(180.0);
        if ui.button("Play").clicked() {
            action = RowAction::Play(i);
        }
        if ui.button("Add to queue").clicked() {
            action = RowAction::Enqueue(t.clone());
        }
        if is_track {
            let label = if liked {
                "Remove from Liked Songs"
            } else {
                "Save to Liked Songs"
            };
            if ui.button(label).clicked() {
                action = RowAction::ToggleLike(t.clone());
            }
        }
        if let Some(a) = track_menu_extras(ui, t, quick.as_ref()) {
            action = a;
        }
        if let Some(pid) = &removable
            && ui.button("Remove from this playlist").clicked()
        {
            action = RowAction::RemoveFromPlaylist {
                playlist_id: pid.clone(),
                uri: t.uri.clone(),
            };
        }
        ui.separator();
        if t.album_id.is_some() && ui.button("Go to album").clicked() {
            action = RowAction::Album(t.clone());
        }
        for a in t.artists.iter().filter(|a| a.id.is_some()).take(3) {
            if ui.button(format!("Go to {}", a.name)).clicked() {
                action = RowAction::Artist(a.clone());
            }
        }
    });
    if let RowAction::Select = action {
        app.selected = Some((key.clone(), i));
    }
    action
}

/// "Add to playlist" items and "Share" submenu for a track.
fn track_menu_extras(ui: &mut Ui, t: &Track, quick: Option<&PlaylistSummary>) -> Option<RowAction> {
    let mut action = None;
    if ui.button("Add to playlist…").clicked() {
        action = Some(RowAction::AddTo(t.clone()));
    }
    if let Some(q) = quick
        && ui.button(format!("Add to “{}”", q.name)).clicked()
    {
        action = Some(RowAction::QuickAdd(t.clone()));
    }
    ui.menu_button("Share", |ui| {
        if ui.button("Copy song link").clicked() {
            action = Some(RowAction::Share(t.clone()));
        }
        if ui.button("Copy Spotify URI").clicked() {
            action = Some(RowAction::CopyUri(t.uri.clone()));
        }
    });
    action
}

fn apply_row_action(
    app: &mut NocturneApp,
    ui: &Ui,
    a: RowAction,
    tracks: &Arc<Vec<Track>>,
    context: &str,
    key: Option<&ListKey>,
) {
    match a {
        RowAction::None | RowAction::Select => {}
        RowAction::Play(i) => app.play_list(tracks.clone(), i, context, key),
        RowAction::AddTo(t) => {
            app.open_add_to(vec![t.uri.clone()], format!("“{}”", t.name), String::new())
        }
        RowAction::QuickAdd(t) => app.quick_add(vec![t.uri.clone()], format!("“{}”", t.name)),
        RowAction::Share(t) => app.share(ui.ctx(), &t.uri, &format!("“{}”", t.name)),
        RowAction::ToggleLike(t) => app.toggle_like(&t),
        RowAction::RemoveFromPlaylist { playlist_id, uri } => {
            // Drop the row right away; the backend reloads the list after.
            if let Some(l) = app.lists.get_mut(&ListKey::Playlist(playlist_id.clone())) {
                Arc::make_mut(&mut l.tracks).retain(|t| t.uri != uri);
                l.total = l.total.map(|n| n.saturating_sub(1));
            }
            app.selected = None;
            app.backend.send(Command::RemoveFromPlaylist {
                playlist_id,
                uris: vec![uri],
            });
        }
        RowAction::CopyUri(uri) => {
            ui.ctx().copy_text(uri);
            app.toast("Spotify URI copied");
        }
        RowAction::Enqueue(t) => {
            app.toast(format!("Added “{}” to queue", t.name));
            app.cmd(PlayerCommand::Enqueue(t));
        }
        RowAction::Album(t) => app.open_album_of(&t),
        RowAction::Artist(a) => {
            if let Some(id) = &a.id {
                app.open_artist(id, &a.name, None);
            }
        }
    }
}

/// Little animated equaliser for the playing row.
fn eq_bars(ui: &Ui, c: egui::Pos2, col: Color32) {
    let t = ui.input(|i| i.time) as f32;
    for k in 0..3 {
        let ph = t * (5.0 + k as f32 * 1.7) + k as f32 * 1.3;
        let h = 4.0 + 8.0 * (0.5 + 0.5 * ph.sin());
        let x = c.x - 5.0 + k as f32 * 5.0;
        let r = Rect::from_min_max(pos2(x - 1.5, c.y + 6.0 - h), pos2(x + 1.5, c.y + 6.0));
        ui.painter().rect_filled(r, CornerRadius::same(1), col);
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(50));
}

// ---------------------------------------------------------------------------
// Now playing bar

fn now_playing(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    w::surface_frame(&pal)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            let r = ui.available_rect_before_wrap();
            ui.allocate_rect(r, Sense::hover());
            let snap = app.snap.clone();
            let bb = app.theme.bar.clone();
            let lay = np_layout(r, &bb);

            // Left: art + title/artist.
            let left = lay.left;
            let art_size = np_art(r);
            let art = Rect::from_min_size(
                pos2(left.left(), left.center().y - art_size / 2.0),
                Vec2::splat(art_size),
            );
            let tex = snap
                .track
                .as_ref()
                .and_then(|t| t.art_large.as_deref())
                .and_then(|u| app.art.get(u))
                .map(|a| a.tex);
            w::paint_art(ui, &pal, art, tex.as_ref(), CornerRadius::same(8), false);
            if let Some(t) = &snap.track {
                let quick = app.quick_add_playlist();
                let lresp = ui.interact(left, Id::unique("np_left"), Sense::click());
                let mut act = None;
                lresp.context_menu(|ui| {
                    ui.set_min_width(180.0);
                    act = track_menu_extras(ui, t, quick.as_ref());
                });
                if let Some(a) = act {
                    apply_row_action(app, ui, a, &Arc::new(vec![]), "", None);
                }
                let x = art.right() + 14.0;
                // Heart only when there's room for it next to the title.
                let heart = bb.like
                    && t.uri.starts_with("spotify:track:")
                    && left.width() >= art_size + 14.0 + 50.0 + 34.0;
                // "+" beside it, if there's room for both.
                let add = bb.add
                    && t.uri.starts_with("spotify:track:")
                    && left.width() >= art_size + 14.0 + 50.0 + if heart { 66.0 } else { 34.0 };
                let buttons = heart as u8 as f32 + add as u8 as f32;
                let tw = (left.right()
                    - x
                    - if buttons > 0.0 {
                        4.0 + 32.0 * buttons
                    } else {
                        4.0
                    })
                .max(0.0);
                if add {
                    let cx = left.right() - 20.0 - if heart { 32.0 } else { 0.0 };
                    let ar = Rect::from_center_size(pos2(cx, left.center().y), Vec2::splat(28.0));
                    let mut au = ui.new_child(UiBuilder::new().max_rect(ar));
                    let r = w::icon_button(&mut au, &pal, Icon::Plus, 28.0, false)
                        .on_hover_text("Add to playlist (right-click: quick add)");
                    if r.clicked() {
                        app.open_add_to(
                            vec![t.uri.clone()],
                            format!("“{}”", t.name),
                            String::new(),
                        );
                    } else if r.secondary_clicked() {
                        app.quick_add(vec![t.uri.clone()], format!("“{}”", t.name));
                    }
                }
                if heart {
                    let liked = app.is_liked(&t.uri);
                    let hr = Rect::from_center_size(
                        pos2(left.right() - 20.0, left.center().y),
                        Vec2::splat(28.0),
                    );
                    let mut hu = ui.new_child(UiBuilder::new().max_rect(hr));
                    let icon = if liked {
                        Icon::HeartFilled
                    } else {
                        Icon::Heart
                    };
                    let tip = if liked {
                        "Remove from Liked Songs"
                    } else {
                        "Save to Liked Songs"
                    };
                    if w::icon_button(&mut hu, &pal, icon, 28.0, liked)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        app.toggle_like(t);
                    }
                }
                let title = w::elided(ui, &t.name, semibold(14.0), pal.text, tw);
                let title_rect = Rect::from_min_size(pos2(x, left.center().y - 19.0), title.size());
                ui.painter().galley(title_rect.min, title, pal.text);
                if t.album_id.is_some() {
                    let resp = ui.interact(title_rect, Id::unique("np_title"), Sense::click());
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        app.open_album_of(t);
                    }
                }
                let artist = w::elided(
                    ui,
                    &t.artist_line(),
                    FontId::proportional(12.5),
                    pal.muted,
                    tw,
                );
                let artist_rect =
                    Rect::from_min_size(pos2(x, left.center().y + 3.0), artist.size());
                let resp = ui.interact(artist_rect, Id::unique("np_artist"), Sense::click());
                let col = if resp.hovered() { pal.text } else { pal.muted };
                ui.painter()
                    .galley_with_override_text_color(artist_rect.min, artist, col);
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    && let Some(a) = t.artists.first()
                    && let Some(id) = &a.id
                {
                    app.open_artist(id, &a.name, None);
                }
            } else {
                ui.painter().text(
                    pos2(art.right() + 14.0, left.center().y),
                    Align2::LEFT_CENTER,
                    "Nothing playing",
                    FontId::proportional(13.0),
                    pal.faint,
                );
            }

            // Centre: controls + progress.
            let mid = lay.mid;
            // Controls + progress, centred vertically in taller bars.
            let block_top = (mid.center().y - 31.0).max(mid.top());
            let controls = Rect::from_min_max(
                pos2(mid.left(), block_top),
                pos2(mid.right(), block_top + 42.0),
            );
            let mut cu = ui.new_child(
                UiBuilder::new()
                    .max_rect(controls)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let small = np_small_controls(&bb);
            let total = 32.0 * small + 40.0 + small * lay.gap;
            cu.add_space(((controls.width() - total) / 2.0).max(0.0));
            cu.spacing_mut().item_spacing.x = lay.gap;
            if bb.shuffle
                && w::icon_button(&mut cu, &pal, Icon::Shuffle, 32.0, snap.shuffle)
                    .on_hover_text("Shuffle")
                    .clicked()
            {
                app.cmd(PlayerCommand::ToggleShuffle);
            }
            if w::icon_button(&mut cu, &pal, Icon::Prev, 32.0, false).clicked() {
                app.cmd(PlayerCommand::Prev);
            }
            let playing = matches!(snap.status, Status::Playing | Status::Loading);
            if w::play_button(&mut cu, &pal, playing, 40.0).clicked() {
                app.cmd(PlayerCommand::PlayPause);
            }
            if w::icon_button(&mut cu, &pal, Icon::Next, 32.0, false).clicked() {
                app.cmd(PlayerCommand::Next);
            }
            let (ricon, ractive) = match snap.repeat {
                Repeat::Off => (Icon::Repeat, false),
                Repeat::All => (Icon::Repeat, true),
                Repeat::One => (Icon::RepeatOne, true),
            };
            if bb.repeat
                && w::icon_button(&mut cu, &pal, ricon, 32.0, ractive)
                    .on_hover_text("Repeat")
                    .clicked()
            {
                app.cmd(PlayerCommand::CycleRepeat);
            }

            // Progress row.
            let prow = Rect::from_min_max(
                pos2(mid.left(), controls.bottom() + 2.0),
                pos2(mid.right(), (controls.bottom() + 22.0).min(mid.bottom())),
            );
            let dur = snap.track.as_ref().map_or(0, |t| t.duration_ms);
            let pos = snap.position_now();
            let frac = app.seek_drag.unwrap_or(if dur > 0 {
                pos as f32 / dur as f32
            } else {
                0.0
            });
            let shown_pos = (frac * dur as f32) as u32;
            let inset = if bb.times {
                let tf = FontId::proportional(11.5);
                ui.painter().text(
                    pos2(prow.left() + 36.0, prow.center().y),
                    Align2::RIGHT_CENTER,
                    fmt_duration(shown_pos),
                    tf.clone(),
                    pal.muted,
                );
                ui.painter().text(
                    pos2(prow.right() - 36.0, prow.center().y),
                    Align2::LEFT_CENTER,
                    fmt_duration(dur),
                    tf,
                    pal.muted,
                );
                46.0
            } else {
                4.0
            };
            let srect = Rect::from_min_max(
                pos2(prow.left() + inset, prow.top()),
                pos2(prow.right() - inset, prow.bottom()),
            );
            let mut su = ui.new_child(
                UiBuilder::new()
                    .max_rect(srect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let (resp, drag) =
                w::slim_slider(&mut su, &pal, Id::unique("seek"), srect.width(), frac);
            if let Some(f) = drag {
                app.seek_drag = Some(f);
            }
            if (resp.drag_stopped() || resp.clicked())
                && let Some(f) = app.seek_drag.take()
            {
                app.cmd(PlayerCommand::Seek((f * dur as f32) as u32));
            }

            // Right: volume, devices, lyrics, queue (folded into ⋯ when tight).
            let mut vu = ui.new_child(
                UiBuilder::new()
                    .max_rect(lay.right)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            vu.spacing_mut().item_spacing.x = NP_GAP;
            // ~5% per mouse-wheel notch; touchpads scroll smoothly.
            let scroll = ui.input(|i| i.smooth_scroll_delta.y) * 0.001;
            let vol = app.volume();
            if lay.slider > 0.0 {
                let (vresp, vdrag) =
                    w::slim_slider(&mut vu, &pal, Id::unique("volume"), lay.slider, vol);
                if let Some(v) = vdrag {
                    app.set_volume(v);
                }
                if vresp.hovered() && scroll != 0.0 {
                    app.nudge_volume(scroll);
                }
                vresp.on_hover_text(format!("{:.0}%", (vol * 100.0).round()));
            }
            if bb.volume {
                let level = if vol <= 0.001 {
                    0
                } else if vol < 0.5 {
                    1
                } else {
                    2
                };
                let vbtn = w::icon_button(&mut vu, &pal, Icon::Volume(level), NP_BTN, false)
                    .on_hover_text(format!(
                        "Volume {:.0}% (scroll to change, click to mute)",
                        (vol * 100.0).round()
                    ));
                if vbtn.hovered() && scroll != 0.0 {
                    app.nudge_volume(scroll);
                }
                if vbtn.clicked() {
                    app.toggle_mute();
                }
            }

            if lay.compact {
                let more =
                    w::icon_button(&mut vu, &pal, Icon::More, NP_BTN, false).on_hover_text("More");
                if more.clicked() {
                    app.devices = None;
                    app.backend.send(Command::Devices);
                }
                let mut go = None;
                let mut transfer = None;
                egui::Popup::menu(&more)
                    .align(egui::RectAlign::TOP_END)
                    .show(|ui| {
                        ui.set_min_width(250.0);
                        if bb.queue && ui.button("Queue").clicked() {
                            go = Some(View::Queue);
                        }
                        if bb.lyrics && ui.button("Lyrics").clicked() {
                            go = Some(View::Lyrics);
                        }
                        if bb.devices {
                            ui.separator();
                            transfer = device_list(app, ui);
                        }
                    });
                if let Some(v) = go {
                    app.navigate(v);
                }
                if let Some((id, name)) = transfer {
                    app.backend.send(Command::Transfer { id, name });
                    egui::Popup::close_all(&more.ctx);
                }
            } else {
                if bb.devices {
                    let dresp = w::icon_button(
                        &mut vu,
                        &pal,
                        Icon::Devices,
                        NP_BTN,
                        snap.remote_device.is_some(),
                    )
                    .on_hover_text("Connect to a device");
                    if dresp.clicked() {
                        app.devices = None;
                        app.backend.send(Command::Devices);
                    }
                    devices_popup(app, &dresp);
                }
                for (icon, view, tip) in [
                    (Icon::Lyrics, View::Lyrics, "Lyrics"),
                    (Icon::Queue, View::Queue, "Queue"),
                ] {
                    let shown = if view == View::Lyrics {
                        bb.lyrics
                    } else {
                        bb.queue
                    };
                    if !shown {
                        continue;
                    }
                    let on = app.view == view;
                    if w::icon_button(&mut vu, &pal, icon, NP_BTN, on)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        if on {
                            app.back();
                        } else {
                            app.navigate(view);
                        }
                    }
                }
            }
            if let Some(dev) = &snap.remote_device {
                // "Playing on <device>" under the controls.
                ui.painter().text(
                    pos2(r.right() - 4.0, r.bottom() + 2.0),
                    Align2::RIGHT_BOTTOM,
                    format!("Playing on {dev}"),
                    FontId::proportional(11.0),
                    pal.accent,
                );
            }
        });
}

/// Now-playing bar icon button size and spacing (right cluster).
const NP_BTN: f32 = 30.0;
const NP_GAP: f32 = 6.0;

/// Where the now-playing bar's three sections go for a given width. Space is
/// given up in order: the volume slider shrinks then hides, the gaps between
/// controls tighten, the controls move off-centre rather than overlap, the
/// title truncates, and below 600px queue/lyrics/devices fold into "⋯".
struct NpLayout {
    left: Rect,
    mid: Rect,
    right: Rect,
    /// Gap between the playback controls.
    gap: f32,
    /// Volume slider width (0 = hidden).
    slider: f32,
    /// Queue / lyrics / devices live in a "⋯" menu.
    compact: bool,
}

/// Album art size in the now-playing bar (follows the bar height).
fn np_art(r: Rect) -> f32 {
    (r.height() - 4.0).clamp(32.0, 116.0)
}

fn np_layout(r: Rect, b: &BarButtons) -> NpLayout {
    let w = r.width();
    // Queue / lyrics / devices: folded into one "⋯" when tight (if 2+ shown).
    let extras = [b.queue, b.lyrics, b.devices]
        .iter()
        .filter(|x| **x)
        .count() as f32;
    let compact = w < 600.0 && extras >= 2.0;
    let slider: f32 = if !b.volume {
        0.0
    } else if w >= 1000.0 {
        110.0
    } else if w >= 820.0 {
        80.0
    } else {
        0.0
    };
    let buttons = (if compact { 1.0 } else { extras }) + if b.volume { 1.0 } else { 0.0 };
    let right_w = buttons * NP_BTN
        + (buttons - 1.0).max(0.0) * NP_GAP
        + if slider > 0.0 { slider + NP_GAP } else { 0.0 };
    let small = np_small_controls(b);
    let gaps = small + 0.0; // between `small + 1` buttons
    // Small buttons + play button + minimum gaps.
    let controls_min = 32.0 * small + 40.0 + 4.0 * gaps;
    let left_min = np_art(r) + 14.0 + 50.0;
    let pad = 12.0;
    let room = w - right_w - left_min - 2.0 * pad;
    let mid_w = (w * 0.42)
        .clamp(controls_min, 620.0)
        .min(room.max(controls_min));
    // Centred when possible, otherwise pushed aside instead of overlapping.
    let lo = r.left() + left_min + pad;
    let hi = (r.right() - right_w - pad - mid_w).max(lo);
    let x = (r.center().x - mid_w / 2.0).clamp(lo, hi);
    let mid = Rect::from_min_max(pos2(x, r.top()), pos2(x + mid_w, r.bottom()));
    NpLayout {
        left: Rect::from_min_max(r.min, pos2(mid.left() - pad, r.bottom())),
        right: Rect::from_min_max(pos2(r.right() - right_w, r.top()), r.max),
        gap: ((mid_w - (32.0 * small + 40.0)) / gaps).clamp(4.0, 14.0),
        mid,
        slider,
        compact,
    }
}

/// Number of small playback buttons (prev/next + optional shuffle/repeat).
fn np_small_controls(b: &BarButtons) -> f32 {
    2.0 + b.shuffle as u8 as f32 + b.repeat as u8 as f32
}

// ---------------------------------------------------------------------------
// Devices, new playlist, lyrics

fn devices_popup(app: &mut NocturneApp, button: &egui::Response) {
    let mut transfer = None;
    egui::Popup::menu(button)
        .align(egui::RectAlign::TOP_END)
        .show(|ui| {
            ui.set_min_width(250.0);
            transfer = device_list(app, ui);
        });
    if let Some((id, name)) = transfer {
        app.backend.send(Command::Transfer { id, name });
        egui::Popup::close_all(&button.ctx);
    }
}

/// "Connect to a device" list; returns the device clicked (id, name).
fn device_list(app: &mut NocturneApp, ui: &mut Ui) -> Option<(String, String)> {
    let pal = app.pal;
    let mut transfer = None;
    ui.add_space(4.0);
    ui.label(
        RichText::new("Connect to a device")
            .font(semibold(14.0))
            .color(pal.text),
    );
    ui.add_space(6.0);
    match &app.devices {
        None => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0).color(pal.muted));
                ui.label(RichText::new("Looking for devices…").color(pal.muted));
            });
        }
        Some(list) if list.is_empty() => {
            ui.label(
                RichText::new("No devices found. Open Spotify on another device to see it here.")
                    .color(pal.muted)
                    .size(12.5),
            );
        }
        Some(list) => {
            let mut list = list.clone();
            list.sort_by_key(|d| (!d.is_self, !d.active));
            for d in list {
                let name = if d.is_self {
                    format!("{} (this app)", d.name)
                } else {
                    d.name.clone()
                };
                let col = if d.active { pal.accent } else { pal.text };
                let sub = if d.active {
                    "Playing".to_string()
                } else if d.restricted {
                    format!("{} · can't be controlled", d.kind)
                } else {
                    d.kind.clone()
                };
                let can = !d.active && !d.restricted;
                let (_, resp) = ui.allocate_exact_size(
                    vec2(ui.available_width(), 40.0),
                    if can { Sense::click() } else { Sense::hover() },
                );
                let resp = if can {
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                } else {
                    resp
                };
                // Paint two-line label over the button.
                let r = resp.rect;
                if can && resp.hovered() {
                    ui.painter()
                        .rect_filled(r, pal.r_small(), pal.surface_hover);
                }
                w::paint_icon(
                    ui,
                    Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), Vec2::splat(18.0)),
                    Icon::Devices,
                    col,
                );
                ui.painter().text(
                    pos2(r.left() + 36.0, r.center().y - 8.0),
                    Align2::LEFT_CENTER,
                    name,
                    FontId::proportional(13.5),
                    col,
                );
                ui.painter().text(
                    pos2(r.left() + 36.0, r.center().y + 9.0),
                    Align2::LEFT_CENTER,
                    sub,
                    FontId::proportional(11.5),
                    pal.muted,
                );
                if resp.clicked() {
                    transfer = Some((d.id.clone(), d.name.clone()));
                }
            }
        }
    }
    ui.add_space(4.0);
    transfer
}

fn new_playlist_dialog(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let Some(np) = app.new_playlist.as_mut() else {
        return;
    };
    let frame = Frame::new()
        .fill(
            lerp_color(pal.bg, Color32::from_rgb(16, 16, 22), 0.7)
                .to_opaque()
                .gamma_multiply(0.97),
        )
        .stroke(pal.border)
        .corner_radius(pal.r())
        .inner_margin(Margin::same(22));
    let mut create = false;
    let modal = egui::Modal::new(Id::unique("new_playlist"))
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(120))
        .show(ui.ctx(), |ui| {
            ui.set_width(360.0);
            let editing = np.editing.is_some();
            let heading = if editing {
                "Edit playlist"
            } else {
                "New playlist"
            };
            ui.label(RichText::new(heading).font(semibold(18.0)).color(pal.text));
            if !np.add.is_empty() {
                let n = np.add.len();
                ui.label(
                    RichText::new(if n == 1 {
                        "1 song will be added".to_string()
                    } else {
                        format!("{n} songs will be added")
                    })
                    .color(pal.muted)
                    .size(12.5),
                );
            }
            ui.add_space(12.0);
            let field = || {
                Frame::new()
                    .fill(pal.surface_hover)
                    .stroke(pal.border)
                    .corner_radius(pal.r_small())
                    .inner_margin(Margin::symmetric(10, 7))
            };
            let name = ui.add(
                egui::TextEdit::singleline(&mut np.name)
                    .hint_text("Name")
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(14.0))
                    .frame(field()),
            );
            if np.focus {
                name.request_focus();
                np.focus = false;
            }
            ui.add_space(8.0);
            ui.add(
                egui::TextEdit::multiline(&mut np.description)
                    .hint_text(if editing {
                        "New description (empty keeps the current one)"
                    } else {
                        "Description (optional)"
                    })
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .frame(field()),
            );
            ui.add_space(8.0);
            ui.checkbox(
                &mut np.public,
                RichText::new("Public (shown on your profile)").color(pal.text),
            );
            ui.add_space(14.0);
            let enter = name.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ok = !np.name.trim().is_empty();
                    let label = if editing { "Save" } else { "Create" };
                    let b = egui::Button::new(RichText::new(label).color(pal.on_accent()))
                        .fill(pal.accent)
                        .corner_radius(pal.r_small());
                    if ui.add_enabled(ok, b).clicked() || (ok && enter) {
                        create = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Cancel").color(pal.muted))
                                .frame(false),
                        )
                        .clicked()
                    {
                        ui.close();
                    }
                });
            });
        });
    if create
        && app
            .new_playlist
            .as_ref()
            .is_some_and(|n| n.editing.is_some())
    {
        let np = app.new_playlist.take().expect("open");
        let id = np.editing.expect("checked");
        let name = np.name.trim().to_string();
        // Rename on screen right away.
        for p in app.playlists.iter_mut().filter(|p| p.id == id) {
            p.name = name.clone();
            p.public = Some(np.public);
        }
        if let View::List {
            key: ListKey::Playlist(k),
            title,
            ..
        } = &mut app.view
            && *k == id
        {
            *title = name.clone();
        }
        let desc = np.description.trim().to_string();
        app.backend.send(Command::EditPlaylist {
            playlist_id: id,
            name,
            description: (!desc.is_empty()).then_some(desc),
            public: np.public,
        });
    } else if create {
        let np = app.new_playlist.take().expect("open");
        app.backend.send(Command::CreatePlaylist {
            name: np.name.trim().to_string(),
            description: np.description.trim().to_string(),
            public: np.public,
            add: np.add,
        });
    } else if modal.should_close() {
        app.new_playlist = None;
    }
}

/// "⋯" menu in a playlist header: edit / delete (own) or remove (followed).
fn playlist_menu(app: &mut NocturneApp, ui: &mut Ui, id: &str, title: &str) {
    let pal = app.pal;
    let Some(p) = app.playlists.iter().find(|p| p.id == id).cloned() else {
        return; // not in the library (e.g. opened from search)
    };
    let own = !app.user_id.is_empty() && p.owner_id == app.user_id;
    let r = w::icon_button(ui, &pal, Icon::More, 34.0, false).on_hover_text("More");
    egui::Popup::menu(&r).show(|ui| {
        ui.set_min_width(190.0);
        if own {
            if ui.button("Edit details…").clicked() {
                app.new_playlist = Some(NewPlaylist {
                    name: title.to_string(),
                    public: p.public.unwrap_or(false),
                    focus: true,
                    editing: Some(p.id.clone()),
                    ..Default::default()
                });
            }
            if ui.button("Delete playlist…").clicked() {
                app.confirm_delete = Some(p.clone());
            }
        } else if ui.button("Remove from your library").clicked() {
            app.confirm_delete = Some(p.clone());
        }
    });
}

fn delete_dialog(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let Some(p) = app.confirm_delete.clone() else {
        return;
    };
    let own = p.owner_id == app.user_id;
    let frame = Frame::new()
        .fill(
            lerp_color(pal.bg, Color32::from_rgb(16, 16, 22), 0.7)
                .to_opaque()
                .gamma_multiply(0.97),
        )
        .stroke(pal.border)
        .corner_radius(pal.r())
        .inner_margin(Margin::same(22));
    let mut confirmed = false;
    let modal = egui::Modal::new(Id::unique("delete_playlist"))
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(120))
        .show(ui.ctx(), |ui| {
            ui.set_width(340.0);
            let heading = if own { "Delete playlist?" } else { "Remove from library?" };
            ui.label(RichText::new(heading).font(semibold(18.0)).color(pal.text));
            ui.add_space(8.0);
            let body = if own {
                format!("“{}” will be deleted from your library. Spotify keeps it recoverable for 90 days at spotify.com/account.", p.name)
            } else {
                format!("“{}” will be removed from your library. You can follow it again later.", p.name)
            };
            ui.label(RichText::new(body).color(pal.muted).size(13.0));
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if own { "Delete" } else { "Remove" };
                let b = egui::Button::new(RichText::new(label).color(Color32::WHITE))
                    .fill(Color32::from_rgb(200, 70, 70))
                    .corner_radius(pal.r_small());
                if ui.add(b).clicked() {
                    confirmed = true;
                }
                if ui.add(egui::Button::new(RichText::new("Cancel").color(pal.muted)).frame(false)).clicked() {
                    ui.close();
                }
            });
        });
    if confirmed {
        app.confirm_delete = None;
        app.backend.send(Command::SetInLibrary {
            uri: format!("spotify:playlist:{}", p.id),
            on: false,
        });
    } else if modal.should_close() {
        app.confirm_delete = None;
    }
}

/// Searchable "Add to playlist" picker.
fn add_to_dialog(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    if app.add_to.is_none() {
        return;
    }
    let editable = app.editable_playlists();
    let recent: Vec<PlaylistSummary> = app
        .theme
        .playlists
        .recent
        .iter()
        .filter_map(|id| editable.iter().find(|p| p.id == *id).cloned())
        .collect();
    let quick_id = app.theme.playlists.quick_add.clone();
    let frame = Frame::new()
        .fill(
            lerp_color(pal.bg, Color32::from_rgb(16, 16, 22), 0.7)
                .to_opaque()
                .gamma_multiply(0.97),
        )
        .stroke(pal.border)
        .corner_radius(pal.r())
        .inner_margin(Margin::same(20));

    enum Pick {
        Add(PlaylistSummary),
        New,
        Star(String),
    }
    let mut pick = None;
    let modal = egui::Modal::new(Id::unique("add_to_playlist"))
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(120))
        .show(ui.ctx(), |ui| {
            let Some(st) = app.add_to.as_mut() else {
                return;
            };
            ui.set_width(380.0);
            ui.label(RichText::new("Add to playlist").font(semibold(18.0)).color(pal.text));
            let g = w::elided(ui, &st.what, FontId::proportional(12.5), pal.muted, 380.0);
            ui.label(RichText::new(g.text()).color(pal.muted).size(12.5));
            ui.add_space(10.0);
            let search = ui.add(
                egui::TextEdit::singleline(&mut st.filter)
                    .hint_text("Find a playlist")
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(14.0))
                    .frame(
                        Frame::new()
                            .fill(pal.surface_hover)
                            .stroke(pal.border)
                            .corner_radius(pal.r_small())
                            .inner_margin(Margin::symmetric(10, 7)),
                    ),
            );
            if st.focus {
                search.request_focus();
                st.focus = false;
            }
            let needle = st.filter.trim().to_lowercase();
            let matches: Vec<&PlaylistSummary> = editable
                .iter()
                .filter(|p| needle.is_empty() || p.name.to_lowercase().contains(&needle))
                .collect();
            // Enter = add to the first match.
            if search.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && !needle.is_empty()
                && let Some(p) = matches.first()
            {
                pick = Some(Pick::Add((*p).clone()));
            }
            let one = (st.uris.len() == 1).then(|| st.uris[0].clone());
            ui.add_space(8.0);

            egui::ScrollArea::vertical()
                .max_height(380.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if needle.is_empty()
                        && picker_row(ui, &pal, None, "New playlist", "", false, None).0
                    {
                        pick = Some(Pick::New);
                    }
                    let mut list = |ui: &mut Ui, heading: &str, items: &[&PlaylistSummary]| {
                        if items.is_empty() {
                            return;
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new(heading).color(pal.faint).size(11.5));
                        for p in items {
                            let tex = p.image.as_deref().and_then(|u| app.art.get(u)).map(|a| a.tex);
                            let has = one.as_deref().is_some_and(|u| app.playlist_has(&p.id, u));
                            let sub = if has {
                                "Already has this song".to_string()
                            } else {
                                p.track_count.map_or(String::new(), |n| {
                                    if n == 1 { "1 song".into() } else { format!("{n} songs") }
                                })
                            };
                            let quick = quick_id.as_deref() == Some(p.id.as_str());
                            let (clicked, star) = picker_row(ui, &pal, tex.as_ref(), &p.name, &sub, true, Some(quick));
                            if star {
                                pick = Some(Pick::Star(p.id.clone()));
                            } else if clicked {
                                pick = Some(Pick::Add((*p).clone()));
                            }
                        }
                    };
                    if needle.is_empty() {
                        let r: Vec<&PlaylistSummary> = recent.iter().collect();
                        list(ui, "RECENT", &r);
                        list(ui, "ALL PLAYLISTS", &matches);
                    } else {
                        list(ui, "MATCHES", &matches);
                    }
                    if editable.is_empty() {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("You don't have any playlists you can add to yet.")
                                .color(pal.muted)
                                .size(12.5),
                        );
                    } else if matches.is_empty() {
                        ui.add_space(8.0);
                        ui.label(RichText::new("No playlist with that name.").color(pal.muted).size(12.5));
                    }
                });
            ui.add_space(8.0);
            ui.label(
                RichText::new("☆ marks your quick-add playlist: add to it in one click from the right-click menu or Ctrl+Shift+P.")
                    .color(pal.faint)
                    .size(11.5),
            );
        });

    match pick {
        Some(Pick::Add(p)) => {
            if let Some(st) = app.add_to.take() {
                app.add_to_playlist(&p, st.uris);
            }
        }
        Some(Pick::New) => {
            if let Some(st) = app.add_to.take() {
                app.new_playlist = Some(NewPlaylist {
                    name: st.new_name,
                    add: st.uris,
                    focus: true,
                    ..Default::default()
                });
            }
        }
        Some(Pick::Star(id)) => {
            let q = &mut app.theme.playlists.quick_add;
            *q = if q.as_deref() == Some(id.as_str()) {
                None
            } else {
                Some(id)
            };
            super::settings::mark_edited(app);
        }
        None => {
            if modal.should_close() {
                app.add_to = None;
            }
        }
    }
}

/// One row of the playlist picker. Returns (row clicked, star clicked).
fn picker_row(
    ui: &mut Ui,
    pal: &Palette,
    tex: Option<&egui::TextureHandle>,
    name: &str,
    sub: &str,
    art: bool,
    star: Option<bool>,
) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    let star_rect = Rect::from_center_size(
        pos2(rect.right() - 18.0, rect.center().y),
        Vec2::splat(28.0),
    );
    let sresp = star.map(|_| ui.interact(star_rect, resp.id.with("star"), Sense::click()));
    if resp.hovered() || sresp.as_ref().is_some_and(|r| r.hovered()) {
        ui.painter()
            .rect_filled(rect, pal.r_small(), pal.surface_hover);
    }
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), Vec2::splat(36.0));
    if art {
        w::paint_art(ui, pal, icon_rect, tex, CornerRadius::same(4), false);
    } else {
        ui.painter()
            .rect_filled(icon_rect, CornerRadius::same(4), pal.surface_active);
        w::paint_icon(ui, icon_rect.shrink(10.0), Icon::Plus, pal.text);
    }
    let x = icon_rect.right() + 12.0;
    let tw = (star_rect.left() - 8.0 - x).max(0.0);
    let ny = if sub.is_empty() {
        rect.center().y - 9.0
    } else {
        rect.center().y - 17.0
    };
    let g = w::elided(ui, name, FontId::proportional(14.0), pal.text, tw);
    ui.painter().galley(pos2(x, ny), g, pal.text);
    if !sub.is_empty() {
        let g = w::elided(ui, sub, FontId::proportional(12.0), pal.muted, tw);
        ui.painter()
            .galley(pos2(x, rect.center().y + 2.0), g, pal.muted);
    }
    let mut star_clicked = false;
    if let (Some(on), Some(sr)) = (star, sresp) {
        if on || sr.hovered() || resp.hovered() {
            let col = if on {
                pal.accent
            } else if sr.hovered() {
                pal.text
            } else {
                pal.faint
            };
            ui.painter().text(
                star_rect.center(),
                Align2::CENTER_CENTER,
                if on { "★" } else { "☆" },
                FontId::proportional(17.0),
                col,
            );
        }
        let tip = if on {
            "Your quick-add playlist (click to unset)"
        } else {
            "Make this your quick-add playlist"
        };
        star_clicked = sr.on_hover_text(tip).clicked();
    }
    (resp.clicked() && !star_clicked, star_clicked)
}

/// Grid of podcast cards; returns the clicked one.
fn show_grid(app: &mut NocturneApp, ui: &mut Ui, shows: &[ShowSummary]) -> Option<ShowSummary> {
    let pal = app.pal;
    let mut open = None;
    card_grid(ui, |ui, width| {
        for sh in shows {
            let tex = sh
                .image
                .as_deref()
                .and_then(|u| app.art.get(u))
                .map(|a| a.tex);
            if w::card(
                ui,
                &pal,
                tex.as_ref(),
                &sh.name,
                &sh.publisher,
                width,
                false,
            )
            .clicked()
            {
                open = Some(sh.clone());
            }
        }
    });
    open
}

fn podcasts_view(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    egui::ScrollArea::vertical()
        .id_salt("podcasts")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(10.0);
            w::heading(ui, &pal, "Podcasts", 28.0);
            ui.add_space(16.0);
            match app.shows.clone() {
                None => {
                    ui.add(egui::Spinner::new().size(18.0).color(pal.muted));
                }
                Some(v) if v.is_empty() => {
                    ui.label(
                        RichText::new("You don't follow any podcasts yet. Find one in Search and press the heart.")
                            .color(pal.muted),
                    );
                }
                Some(v) => {
                    if let Some(sh) = show_grid(app, ui, &v) {
                        app.open_show(&sh);
                    }
                }
            }
            ui.add_space(20.0);
        });
}

enum QueueAction {
    PlayFrom(usize),
    Up(usize),
    Down(usize),
    Remove(usize),
}

fn queue_row(
    app: &mut NocturneApp,
    ui: &mut Ui,
    t: &Track,
    idx: Option<usize>,
    last: bool,
    editable: bool,
) -> Option<QueueAction> {
    let pal = app.pal;
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), app.theme.layout.row_height),
        Sense::click(),
    );
    let hover = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), resp.contains_pointer(), ANIM);
    ui.painter()
        .rect_filled(rect, pal.r_small(), pal.surface_hover.gamma_multiply(hover));
    let art = Rect::from_center_size(pos2(rect.left() + 28.0, rect.center().y), Vec2::splat(38.0));
    let tex = t
        .art_small
        .as_deref()
        .and_then(|u| app.art.get(u))
        .map(|a| a.tex);
    w::paint_art(ui, &pal, art, tex.as_ref(), CornerRadius::same(6), false);
    let tw = rect.width() - 56.0 - 150.0;
    let col = if idx.is_none() { pal.accent } else { pal.text };
    let g = w::elided(ui, &t.name, FontId::proportional(14.0), col, tw);
    ui.painter()
        .galley(pos2(art.right() + 12.0, rect.center().y - 17.0), g, col);
    let g = w::elided(
        ui,
        &t.artist_line(),
        FontId::proportional(12.5),
        pal.muted,
        tw,
    );
    ui.painter().galley(
        pos2(art.right() + 12.0, rect.center().y + 2.0),
        g,
        pal.muted,
    );
    ui.painter().text(
        pos2(rect.right() - 12.0, rect.center().y),
        Align2::RIGHT_CENTER,
        fmt_duration(t.duration_ms),
        FontId::proportional(12.5),
        pal.muted,
    );
    let i = idx?;
    let mut act = None;
    if editable && (hover > 0.3) {
        let mut x = rect.right() - 70.0;
        for (icon, tip, a, enabled) in [
            (Icon::Close, "Remove", QueueAction::Remove(i), true),
            (Icon::Down, "Move down", QueueAction::Down(i), !last),
            (Icon::Up, "Move up", QueueAction::Up(i), i > 0),
        ] {
            let r = Rect::from_center_size(pos2(x, rect.center().y), Vec2::splat(26.0));
            x -= 30.0;
            let mut cu = ui.new_child(UiBuilder::new().max_rect(r));
            cu.add_enabled_ui(enabled, |ui| {
                if w::icon_button(ui, &pal, icon, 26.0, false)
                    .on_hover_text(tip)
                    .clicked()
                {
                    act = Some(a);
                }
            });
        }
    }
    if editable && resp.double_clicked() {
        act = Some(QueueAction::PlayFrom(i));
    }
    act
}

fn queue_view(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    ui.add_space(10.0);
    w::heading(ui, &pal, "Queue", 28.0);
    ui.add_space(12.0);
    let Some(q) = app.queue.clone() else {
        ui.add(egui::Spinner::new().size(18.0).color(pal.muted));
        return;
    };
    let editable = app.snap.remote_device.is_none() && app.snap.status != Status::Stopped;
    if let Some(dev) = &app.snap.remote_device {
        ui.label(
            RichText::new(format!("Playing on {dev}. Spotify only lets the playing device change its queue, so this is view-only until playback moves to Nocturne."))
                .color(pal.muted)
                .size(12.5),
        );
        ui.add_space(8.0);
    }
    let Some(cur) = q.current.clone() else {
        ui.label(RichText::new("Nothing is playing.").color(pal.muted));
        return;
    };
    ui.label(
        RichText::new("NOW PLAYING")
            .size(11.0)
            .color(pal.faint)
            .extra_letter_spacing(1.2),
    );
    ui.add_space(4.0);
    queue_row(app, ui, &cur, None, true, false);
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("NEXT UP")
                .size(11.0)
                .color(pal.faint)
                .extra_letter_spacing(1.2),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if editable
                && !q.next.is_empty()
                && ui
                    .add(
                        egui::Button::new(RichText::new("Clear").color(pal.muted).size(12.5))
                            .frame(false),
                    )
                    .clicked()
            {
                app.set_queue(vec![]);
            }
        });
    });
    if editable && !q.next.is_empty() {
        ui.label(
            RichText::new("Hover a song to move or remove it, double-click to play from there. Editing makes this list the new queue.")
                .color(pal.faint)
                .size(11.5),
        );
    }
    ui.add_space(4.0);
    if q.next.is_empty() {
        ui.label(RichText::new("Nothing queued.").color(pal.muted));
        return;
    }
    let mut action = None;
    egui::ScrollArea::vertical()
        .id_salt("queue")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let n = q.next.len();
            for (i, t) in q.next.iter().enumerate() {
                if let Some(a) = queue_row(app, ui, t, Some(i), i + 1 == n, editable) {
                    action = Some(a);
                }
            }
        });
    let mut next = q.next.clone();
    match action {
        None => {}
        Some(QueueAction::PlayFrom(i)) => {
            let mut tracks = vec![cur];
            tracks.extend(next);
            app.cmd(PlayerCommand::SetQueue {
                tracks,
                start: i + 1,
                keep_position: false,
            });
            app.queue_for = None;
        }
        Some(QueueAction::Up(i)) => {
            next.swap(i, i - 1);
            app.set_queue(next);
        }
        Some(QueueAction::Down(i)) => {
            next.swap(i, i + 1);
            app.set_queue(next);
        }
        Some(QueueAction::Remove(i)) => {
            next.remove(i);
            app.set_queue(next);
        }
    }
}

/// `0xAARRGGBB` → colour (alpha 0 is treated as opaque).
fn argb(c: u32) -> Color32 {
    let [a, r, g, b] = c.to_be_bytes();
    Color32::from_rgba_unmultiplied(r, g, b, if a == 0 { 255 } else { a })
}

/// Lyrics view in the style of Spotify's: the song's colour as background,
/// big bold lines, the current line lit, sung lines dimmed, smooth
/// auto-scroll, click a line to jump to it.
fn lyrics_view(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let panel = ui.available_rect_before_wrap();
    ui.allocate_rect(panel, Sense::hover());
    let Some(track) = app.snap.track.clone() else {
        ui.painter().rect_filled(panel, pal.r(), pal.surface);
        ui.painter().text(
            panel.center(),
            Align2::CENTER_CENTER,
            "Play something to see its lyrics.",
            semibold(18.0),
            pal.muted,
        );
        return;
    };

    let state = app
        .lyrics
        .as_ref()
        .filter(|(u, _)| *u == track.uri)
        .map(|(_, s)| s);
    let lyrics = match state {
        Some(LyricsState::Ready(Some(l))) => Some(l.clone()),
        _ => None,
    };

    // Colours: Spotify's own for this song, else derived from the cover.
    let (bg, upcoming, highlight) = match lyrics.as_ref().and_then(|l| l.colors) {
        Some(c) => (argb(c.background), argb(c.text), argb(c.highlight)),
        None => {
            let art_accent = track
                .art_large
                .as_deref()
                .and_then(|u| app.art.get(u))
                .map(|a| a.accent)
                .filter(|c| *c != Color32::TRANSPARENT);
            let bg = lerp_color(art_accent.unwrap_or(pal.accent), Color32::BLACK, 0.45);
            (bg, lerp_color(bg, Color32::BLACK, 0.55), Color32::WHITE)
        }
    };
    let past = lerp_color(upcoming, highlight, 0.7);
    let bg = Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 240);
    ui.painter().rect_filled(panel, pal.r(), bg);

    let inner = panel.shrink2(vec2(44.0, 22.0));
    let mut ui = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    let ui = &mut ui;

    // Header: song + artist.
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(&track.name)
                .font(semibold(15.0))
                .color(highlight),
        );
        ui.label(RichText::new(track.artist_line()).size(14.0).color(past));
    });
    ui.add_space(10.0);

    let message = |ui: &mut Ui, big: &str, small: &str| {
        ui.add_space(ui.available_height() * 0.3);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(big).font(semibold(26.0)).color(highlight));
            if !small.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(small).size(13.0).color(past));
            }
        });
    };
    let lyrics = match (state, lyrics) {
        (_, Some(l)) => l,
        (None | Some(LyricsState::Loading), _) => {
            ui.add_space(ui.available_height() * 0.35);
            ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(26.0).color(highlight)));
            return;
        }
        (Some(LyricsState::Failed(e)), _) => {
            message(ui, "Couldn't load lyrics", e);
            return;
        }
        _ => {
            message(ui, "Hmm. We don't know the lyrics for this one.", "");
            return;
        }
    };

    if !lyrics.synced {
        ui.label(
            RichText::new("These lyrics aren't synced to the song yet.")
                .size(12.5)
                .color(past),
        );
        ui.add_space(8.0);
    }

    let pos = app.snap.position_now();
    let current = lyrics.current_line(pos);
    let size = (ui.available_width() / 24.0).clamp(22.0, 34.0) * app.theme.layout.lyrics_scale;
    let center = app.theme.layout.lyrics_center;
    let prev_hover = app.lyrics_scroll.hovered;
    let mut new_hover = None;
    let vh = ui.available_height();
    let now = std::time::Instant::now();
    let st = &mut app.lyrics_scroll;
    if st.paused_until.is_some_and(|t| now >= t) {
        st.paused_until = None;
    }
    let follow = lyrics.synced && st.paused_until.is_none();

    // Ease the scroll offset towards the current line (kept ~38% down).
    if follow {
        let target = current
            .and_then(|c| st.lines.get(c))
            .map(|(top, h)| (top + h / 2.0 - vh * 0.38).max(0.0))
            .unwrap_or(0.0);
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        st.offset += (target - st.offset) * (1.0 - (-dt * 7.0).exp());
        if (target - st.offset).abs() < 0.5 {
            st.offset = target;
        } else {
            ui.ctx().request_repaint();
        }
    }
    let mut area = egui::ScrollArea::vertical()
        .id_salt("lyrics")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if follow {
        area = area.vertical_scroll_offset(st.offset);
    }

    // Read the wheel before the scroll area consumes it.
    let area_rect = ui.available_rect_before_wrap();
    let wheel = ui.input(|i| i.smooth_scroll_delta.y != 0.0) && ui.rect_contains_pointer(area_rect);
    let time = ui.input(|i| i.time) as f32;
    let mut seek = None;
    let mut lines_pos = Vec::with_capacity(lyrics.lines.len());
    let out = area.show(ui, |ui| {
        let align = if center { Align::Center } else { Align::Min };
        ui.with_layout(Layout::top_down(align), |ui| {
            let top0 = ui.min_rect().top();
            ui.add_space(8.0);

            // Intro: animated dots until the first line.
            let first_start = lyrics.lines.first().and_then(|l| l.start_ms).unwrap_or(0);
            if lyrics.synced && current.is_none() && first_start > 1500 {
                let p = pos as f32 / first_start as f32;
                dots(ui, size, highlight, upcoming, Some((p, time)));
                ui.add_space(size * 0.6);
            }

            for (i, line) in lyrics.lines.iter().enumerate() {
                let is_cur = current == Some(i);
                let lit = ui.ctx().animate_bool_with_time(
                    Id::unique(("lyric_line", i)),
                    is_cur || !lyrics.synced,
                    0.3,
                );
                let base = match current {
                    Some(c) if i < c => past,
                    _ => upcoming,
                };
                let mut col = lerp_color(base, highlight, lit);
                let top = ui.cursor().top();
                if line.words.is_empty() {
                    // Instrumental break: dots that fill up over the gap.
                    let anim = is_cur.then(|| {
                        let start = line.start_ms.unwrap_or(0);
                        let end = lyrics
                            .lines
                            .get(i + 1)
                            .and_then(|l| l.start_ms)
                            .unwrap_or(start + 1);
                        let p = (pos.saturating_sub(start)) as f32
                            / (end.saturating_sub(start)).max(1) as f32;
                        (p, time)
                    });
                    dots(ui, size, col, upcoming, anim);
                } else {
                    let sense = if line.start_ms.is_some() {
                        Sense::click()
                    } else {
                        Sense::hover()
                    };
                    // Hover brightening uses last frame's hover (colour is set before layout).
                    if prev_hover == Some(i) && line.start_ms.is_some() && !is_cur {
                        col = lerp_color(col, highlight, 0.5);
                    }
                    // A Label centres each wrapped row when the layout is centred.
                    let resp = ui.add(
                        egui::Label::new(
                            RichText::new(&line.words).font(semibold(size)).color(col),
                        )
                        .wrap()
                        .selectable(false)
                        .sense(sense),
                    );
                    if resp.hovered() {
                        new_hover = Some(i);
                    }
                    if let Some(ms) = line.start_ms
                        && resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        seek = Some(ms);
                    }
                }
                lines_pos.push((top - top0, ui.cursor().top() - top));
                ui.add_space(size * 0.55);
            }
            ui.add_space(24.0);
            ui.label(
                RichText::new(format!("Lyrics provided by {}", lyrics.provider))
                    .size(12.0)
                    .color(past),
            );
            // Room so the last lines can scroll up to the focus point.
            ui.add_space(vh * 0.55);
        });
    });
    let st = &mut app.lyrics_scroll;
    st.lines = lines_pos;
    st.hovered = new_hover;

    // Scrolling by hand pauses following for a while.
    if lyrics.synced && wheel {
        st.paused_until = Some(now + std::time::Duration::from_secs(6));
    }
    if !follow {
        st.offset = out.state.clamped_offset().y;
    }
    if lyrics.synced && st.paused_until.is_some() {
        let r = Rect::from_center_size(
            pos2(out.inner_rect.center().x, out.inner_rect.bottom() - 26.0),
            vec2(190.0, 34.0),
        );
        let resp = ui.interact(r, Id::unique("lyrics_back"), Sense::click());
        let fill = if resp.hovered() {
            highlight
        } else {
            lerp_color(highlight, bg, 0.1)
        };
        ui.painter().rect_filled(r, CornerRadius::same(17), fill);
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            "Back to current line",
            semibold(13.0),
            lerp_color(bg, Color32::BLACK, 0.3),
        );
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            st.paused_until = None;
        }
    }

    if let Some(ms) = seek {
        app.lyrics_scroll.paused_until = None;
        app.cmd(PlayerCommand::Seek(ms));
    }
    if lyrics.synced && app.snap.status == Status::Playing {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// Three dots for intros / instrumental breaks. With `anim = (progress, t)`
/// they light up one by one as the gap passes, and breathe.
fn dots(ui: &mut Ui, size: f32, col: Color32, dim: Color32, anim: Option<(f32, f32)>) {
    let r = size * 0.16;
    let (rect, _) = ui.allocate_exact_size(vec2(size * 2.2, size * 1.1), Sense::hover());
    let (p, t) = anim.unwrap_or((1.0, 0.0));
    let breathe = if anim.is_some() {
        1.0 + 0.12 * (t * 3.0).sin()
    } else {
        1.0
    };
    for k in 0..3 {
        let c = pos2(rect.left() + r * 1.4 + k as f32 * r * 3.4, rect.center().y);
        let on = ((p * 3.0) - k as f32).clamp(0.0, 1.0);
        let colour = if anim.is_some() {
            lerp_color(dim, col, on)
        } else {
            col
        };
        ui.painter().circle_filled(c, r * breathe, colour);
    }
}

// ---------------------------------------------------------------------------
// Toasts

pub fn toasts(app: &mut NocturneApp, ui: &mut Ui) {
    let pal = app.pal;
    let screen = ui.ctx().content_rect();
    let mut y = screen.bottom() - 112.0;
    for t in app.toasts.iter().rev().take(3) {
        let age = t.at.elapsed().as_secs_f32();
        let alpha = (age / 0.2).min(1.0) * ((6.0 - age) / 0.5).clamp(0.0, 1.0);
        let font = FontId::proportional(13.0);
        let g = ui
            .painter()
            .layout(t.text.clone(), font, pal.text.gamma_multiply(alpha), 380.0);
        let size = g.size() + vec2(28.0, 20.0);
        let rect = Rect::from_min_size(pos2(screen.right() - size.x - 20.0, y - size.y), size);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            Id::unique("toasts"),
        ));
        let bg = Color32::from_rgba_unmultiplied(20, 20, 26, (235.0 * alpha) as u8);
        painter.rect(
            rect,
            pal.r_small(),
            bg,
            egui::Stroke::new(1.0, pal.border.color.gamma_multiply(alpha)),
            StrokeKind::Inside,
        );
        painter.galley(rect.min + vec2(14.0, 10.0), g, pal.text);
        y = rect.top() - 8.0;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
}

#[cfg(test)]
mod np_layout_tests {
    use super::*;

    /// At every width the three sections of the now-playing bar must not
    /// overlap, and each must be big enough for what's drawn in it.
    #[test]
    fn sections_never_overlap() {
        for (w, h) in (400..=2400)
            .step_by(4)
            .flat_map(|w| [(w, 54.0f32), (w, 62.0), (w, 120.0)])
        {
            // The narrowest widths only need to work at the default height.
            if w < 460 && h > 62.0 {
                continue;
            }
            let r = Rect::from_min_size(pos2(10.0, 0.0), vec2(w as f32, h));
            for mask in 0u8..=255 {
                let bit = |i: u8| mask & (1 << i) != 0;
                let b = BarButtons {
                    shuffle: bit(0),
                    repeat: bit(1),
                    like: bit(2),
                    lyrics: bit(3),
                    queue: bit(4),
                    devices: bit(5),
                    volume: bit(6),
                    times: bit(7),
                    add: true,
                };
                let l = np_layout(r, &b);
                assert!(l.left.right() <= l.mid.left(), "left/mid overlap at {w}");
                assert!(
                    l.mid.right() <= l.right.left(),
                    "mid/right overlap at {w}: {l:?}",
                    l = (l.mid, l.right)
                );
                // Controls fit with the chosen gap.
                let small = np_small_controls(&b);
                let controls = 32.0 * small + 40.0 + small * l.gap;
                assert!(controls <= l.mid.width() + 0.5, "controls don't fit at {w}");
                // Right cluster fits its buttons (+ slider).
                let extras = [b.queue, b.lyrics, b.devices]
                    .iter()
                    .filter(|x| **x)
                    .count() as f32;
                let n = (if l.compact { 1.0 } else { extras }) + b.volume as u8 as f32;
                let need = n * NP_BTN
                    + (n - 1.0).max(0.0) * NP_GAP
                    + if l.slider > 0.0 {
                        l.slider + NP_GAP
                    } else {
                        0.0
                    };
                assert!(
                    need <= l.right.width() + 0.5,
                    "right cluster doesn't fit at {w}"
                );
                // Album art always has room.
                assert!(l.left.width() >= np_art(r), "no room for art at {w}");
            }
        }
    }
}
