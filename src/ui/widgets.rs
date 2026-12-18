//! Custom-painted widgets: vector icons, animated buttons, seek bar, cards.

use std::f32::consts::{PI, TAU};

use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Id, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, TextureHandle, Ui, Vec2, pos2, vec2,
};

use super::theme::{Palette, SEMIBOLD, lerp_color};

/// Hover/press animation duration.
pub const ANIM: f32 = 0.14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Play,
    Pause,
    Next,
    Prev,
    Shuffle,
    Repeat,
    RepeatOne,
    Volume(u8),
    Home,
    Search,
    Heart,
    Note,
    Settings,
    Back,
    Plus,
    Share,
    Devices,
    Lyrics,
    HeartFilled,
    More,
    Queue,
    Podcast,
    Up,
    Down,
    Close,
}

fn arc(c: Pos2, r: f32, from: f32, to: f32, n: usize) -> Vec<Pos2> {
    (0..=n)
        .map(|i| {
            let a = from + (to - from) * i as f32 / n as f32;
            c + r * Vec2::angled(a)
        })
        .collect()
}

fn arrow_head(tip: Pos2, dir: Vec2, s: f32, stroke: Stroke) -> Shape {
    let d = dir.normalized();
    let n = d.rot90();
    Shape::line(
        vec![tip - d * s + n * s * 0.8, tip, tip - d * s - n * s * 0.8],
        stroke,
    )
}

/// Paint `icon` centred in `rect`.
pub fn paint_icon(ui: &Ui, rect: Rect, icon: Icon, color: Color32) {
    let p = ui.painter();
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5; // half-size
    let w = (s * 0.14).clamp(1.3, 2.2);
    let st = Stroke::new(w, color);
    match icon {
        Icon::Play => {
            let pts = vec![
                c + vec2(-0.42 * s, -0.55 * s),
                c + vec2(0.62 * s, 0.0),
                c + vec2(-0.42 * s, 0.55 * s),
            ];
            p.add(Shape::convex_polygon(
                pts,
                color,
                Stroke::new(w * 0.6, color),
            ));
        }
        Icon::Pause => {
            for dx in [-0.28, 0.28] {
                let r = Rect::from_center_size(c + vec2(dx * s, 0.0), vec2(0.26 * s, 1.1 * s));
                p.rect_filled(r, CornerRadius::same(2), color);
            }
        }
        Icon::Next | Icon::Prev => {
            let f = if icon == Icon::Next { 1.0 } else { -1.0 };
            let pts = vec![
                c + vec2(f * -0.5 * s, -0.5 * s),
                c + vec2(f * 0.32 * s, 0.0),
                c + vec2(f * -0.5 * s, 0.5 * s),
            ];
            p.add(Shape::convex_polygon(
                pts,
                color,
                Stroke::new(w * 0.5, color),
            ));
            let x = c.x + f * 0.5 * s;
            p.line_segment(
                [pos2(x, c.y - 0.5 * s), pos2(x, c.y + 0.5 * s)],
                Stroke::new(w * 1.2, color),
            );
        }
        Icon::Shuffle => {
            let l = c.x - 0.7 * s;
            let r = c.x + 0.7 * s;
            let t = c.y - 0.45 * s;
            let b = c.y + 0.45 * s;
            let mid = |y0: f32, y1: f32| -> Vec<Pos2> {
                (0..=12)
                    .map(|i| {
                        let u = i as f32 / 12.0;
                        let e = 0.5 - 0.5 * (u * PI).cos();
                        pos2(l + (r - l - 0.15 * s) * u, y0 + (y1 - y0) * e)
                    })
                    .collect()
            };
            p.add(Shape::line(mid(b, t), st));
            p.add(Shape::line(mid(t, b), st));
            p.add(arrow_head(pos2(r, t), vec2(1.0, 0.0), 0.28 * s, st));
            p.add(arrow_head(pos2(r, b), vec2(1.0, 0.0), 0.28 * s, st));
        }
        Icon::Repeat | Icon::RepeatOne => {
            let r = Rect::from_center_size(c, vec2(1.4 * s, 0.9 * s));
            let k = 0.22 * s;
            // Open loop: gap on the top-right where the arrow sits.
            let mut pts = vec![pos2(r.right() - 0.35 * s, r.top())];
            pts.extend(arc(pos2(r.right() - k, r.top() + k), k, -PI / 2.0, 0.0, 6));
            pts.extend(arc(
                pos2(r.right() - k, r.bottom() - k),
                k,
                0.0,
                PI / 2.0,
                6,
            ));
            pts.extend(arc(pos2(r.left() + k, r.bottom() - k), k, PI / 2.0, PI, 6));
            pts.extend(arc(pos2(r.left() + k, r.top() + k), k, PI, 1.5 * PI, 6));
            pts.push(pos2(r.center().x + 0.05 * s, r.top()));
            p.add(Shape::line(pts, st));
            p.add(arrow_head(
                pos2(r.center().x + 0.12 * s, r.top()),
                vec2(1.0, 0.0),
                0.24 * s,
                st,
            ));
            if icon == Icon::RepeatOne {
                p.text(
                    c + vec2(0.0, 0.03 * s),
                    Align2::CENTER_CENTER,
                    "1",
                    FontId::new(s * 0.72, FontFamily::Name(SEMIBOLD.into())),
                    color,
                );
            }
        }
        Icon::Volume(level) => {
            let body = vec![
                c + vec2(-0.75 * s, -0.25 * s),
                c + vec2(-0.45 * s, -0.25 * s),
                c + vec2(-0.05 * s, -0.6 * s),
                c + vec2(-0.05 * s, 0.6 * s),
                c + vec2(-0.45 * s, 0.25 * s),
                c + vec2(-0.75 * s, 0.25 * s),
            ];
            p.add(Shape::closed_line(body, st));
            if level == 0 {
                let o = c + vec2(0.45 * s, 0.0);
                let d = 0.25 * s;
                p.line_segment([o + vec2(-d, -d), o + vec2(d, d)], st);
                p.line_segment([o + vec2(-d, d), o + vec2(d, -d)], st);
            } else {
                for i in 0..level.min(2) {
                    let r = (0.35 + 0.3 * i as f32) * s;
                    p.add(Shape::line(arc(c + vec2(0.0, 0.0), r, -0.9, 0.9, 10), st));
                }
            }
        }
        Icon::Home => {
            let pts = vec![
                c + vec2(-0.65 * s, -0.05 * s),
                c + vec2(0.0, -0.65 * s),
                c + vec2(0.65 * s, -0.05 * s),
            ];
            p.add(Shape::line(pts, st));
            let body = vec![
                c + vec2(-0.48 * s, -0.18 * s),
                c + vec2(-0.48 * s, 0.62 * s),
                c + vec2(0.48 * s, 0.62 * s),
                c + vec2(0.48 * s, -0.18 * s),
            ];
            p.add(Shape::line(body, st));
        }
        Icon::Search => {
            let o = c + vec2(-0.12 * s, -0.12 * s);
            p.circle_stroke(o, 0.42 * s, st);
            p.line_segment(
                [
                    o + Vec2::angled(PI / 4.0) * 0.42 * s,
                    c + vec2(0.62 * s, 0.62 * s),
                ],
                st,
            );
        }
        Icon::Heart | Icon::HeartFilled => {
            let pts: Vec<Pos2> = (0..48)
                .map(|i| {
                    let t = i as f32 / 48.0 * TAU;
                    let x = 16.0 * t.sin().powi(3);
                    let y = 13.0 * t.cos()
                        - 5.0 * (2.0 * t).cos()
                        - 2.0 * (3.0 * t).cos()
                        - (4.0 * t).cos();
                    c + vec2(x, -y - 2.0) * (s * 0.042)
                })
                .collect();
            if icon == Icon::HeartFilled {
                // The heart is star-shaped around its centroid: fan it.
                let centre = pts.iter().fold(Vec2::ZERO, |a, p| a + p.to_vec2()) / pts.len() as f32;
                let mut mesh = egui::Mesh::default();
                mesh.colored_vertex(centre.to_pos2(), color);
                for q in &pts {
                    mesh.colored_vertex(*q, color);
                }
                let n = pts.len() as u32;
                for i in 0..n {
                    mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
                }
                p.add(Shape::mesh(mesh));
            }
            p.add(Shape::closed_line(pts, st));
        }
        Icon::Note => {
            p.circle_filled(c + vec2(-0.25 * s, 0.4 * s), 0.22 * s, color);
            p.line_segment(
                [c + vec2(-0.05 * s, 0.4 * s), c + vec2(-0.05 * s, -0.55 * s)],
                st,
            );
            p.line_segment(
                [c + vec2(-0.05 * s, -0.55 * s), c + vec2(0.4 * s, -0.35 * s)],
                st,
            );
        }
        Icon::Settings => {
            // Gear: ring + 8 teeth.
            p.circle_stroke(c, 0.42 * s, st);
            p.circle_stroke(c, 0.16 * s, st);
            for i in 0..8 {
                let d = Vec2::angled(i as f32 * TAU / 8.0);
                p.line_segment(
                    [c + d * 0.48 * s, c + d * 0.72 * s],
                    Stroke::new(w * 1.6, color),
                );
            }
        }
        Icon::Back => {
            let pts = vec![
                c + vec2(0.2 * s, -0.5 * s),
                c + vec2(-0.3 * s, 0.0),
                c + vec2(0.2 * s, 0.5 * s),
            ];
            p.add(Shape::line(pts, st));
        }
        Icon::Plus => {
            p.line_segment([c + vec2(-0.55 * s, 0.0), c + vec2(0.55 * s, 0.0)], st);
            p.line_segment([c + vec2(0.0, -0.55 * s), c + vec2(0.0, 0.55 * s)], st);
        }
        Icon::Share => {
            // Open-top box with an arrow leaving it.
            let box_pts = vec![
                c + vec2(-0.25 * s, -0.15 * s),
                c + vec2(-0.55 * s, -0.15 * s),
                c + vec2(-0.55 * s, 0.7 * s),
                c + vec2(0.55 * s, 0.7 * s),
                c + vec2(0.55 * s, -0.15 * s),
                c + vec2(0.25 * s, -0.15 * s),
            ];
            p.add(Shape::line(box_pts, st));
            p.line_segment([c + vec2(0.0, 0.3 * s), c + vec2(0.0, -0.75 * s)], st);
            p.add(arrow_head(
                c + vec2(0.0, -0.75 * s),
                vec2(0.0, -1.0),
                0.28 * s,
                st,
            ));
        }
        Icon::Devices => {
            // Monitor + phone.
            let screen =
                Rect::from_min_max(c + vec2(-0.75 * s, -0.55 * s), c + vec2(0.3 * s, 0.25 * s));
            p.rect_stroke(screen, CornerRadius::same(2), st, StrokeKind::Middle);
            p.line_segment([c + vec2(-0.45 * s, 0.55 * s), c + vec2(0.0, 0.55 * s)], st);
            p.line_segment(
                [c + vec2(-0.22 * s, 0.25 * s), c + vec2(-0.22 * s, 0.55 * s)],
                st,
            );
            let phone =
                Rect::from_min_max(c + vec2(0.4 * s, -0.25 * s), c + vec2(0.8 * s, 0.6 * s));
            p.rect_stroke(phone, CornerRadius::same(2), st, StrokeKind::Middle);
        }
        Icon::More => {
            for k in [-1.0, 0.0, 1.0] {
                p.circle_filled(c + vec2(k * 0.5 * s, 0.0), w * 0.95, color);
            }
        }
        Icon::Queue => {
            for (k, len) in [(-0.5, 1.0), (0.0, 1.0), (0.5, 0.55)] {
                p.line_segment(
                    [
                        c + vec2(-0.7 * s, k * s),
                        c + vec2((-0.7 + 1.3 * len) * s, k * s),
                    ],
                    st,
                );
            }
            let tri = vec![
                c + vec2(0.15 * s, 0.25 * s),
                c + vec2(0.75 * s, 0.5 * s),
                c + vec2(0.15 * s, 0.75 * s),
            ];
            p.add(Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        Icon::Podcast => {
            p.circle_filled(c + vec2(0.0, -0.1 * s), 0.16 * s, color);
            for (r, span) in [(0.42, 0.75), (0.75, 0.8)] {
                p.add(Shape::line(
                    arc(
                        c + vec2(0.0, -0.1 * s),
                        r * s,
                        -PI / 2.0 - span,
                        -PI / 2.0 + span,
                        12,
                    ),
                    st,
                ));
                p.add(Shape::line(
                    arc(
                        c + vec2(0.0, -0.1 * s),
                        r * s,
                        PI / 2.0 - span,
                        PI / 2.0 + span,
                        12,
                    )
                    .into_iter()
                    .rev()
                    .collect(),
                    st,
                ));
            }
        }
        Icon::Up | Icon::Down => {
            let d = if icon == Icon::Up { -1.0 } else { 1.0 };
            let pts = vec![
                c + vec2(-0.45 * s, -0.22 * s * d),
                c + vec2(0.0, 0.25 * s * d),
                c + vec2(0.45 * s, -0.22 * s * d),
            ];
            p.add(Shape::line(pts, st));
        }
        Icon::Close => {
            p.line_segment(
                [c + vec2(-0.45 * s, -0.45 * s), c + vec2(0.45 * s, 0.45 * s)],
                st,
            );
            p.line_segment(
                [c + vec2(-0.45 * s, 0.45 * s), c + vec2(0.45 * s, -0.45 * s)],
                st,
            );
        }
        Icon::Lyrics => {
            // Microphone.
            let head =
                Rect::from_min_max(c + vec2(-0.26 * s, -0.8 * s), c + vec2(0.26 * s, 0.15 * s));
            p.rect_stroke(
                head,
                CornerRadius::same((0.26 * s) as u8),
                st,
                StrokeKind::Middle,
            );
            let u = arc(c + vec2(0.0, -0.1 * s), 0.48 * s, 0.0, PI, 16);
            p.add(Shape::line(u, st));
            p.line_segment([c + vec2(0.0, 0.38 * s), c + vec2(0.0, 0.75 * s)], st);
            p.line_segment(
                [c + vec2(-0.28 * s, 0.75 * s), c + vec2(0.28 * s, 0.75 * s)],
                st,
            );
        }
    }
}

/// Round, borderless icon button with an animated hover halo.
pub fn icon_button(ui: &mut Ui, pal: &Palette, icon: Icon, size: f32, active: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hover = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), resp.hovered(), ANIM);
    let press =
        ui.ctx()
            .animate_bool_with_time(resp.id.with("p"), resp.is_pointer_button_down_on(), 0.08);
    if hover > 0.0 {
        ui.painter().circle_filled(
            rect.center(),
            size * 0.5,
            pal.surface_hover.gamma_multiply(hover),
        );
    }
    let base = if active { pal.accent } else { pal.muted };
    let hi = if active { pal.accent } else { pal.text };
    let col = lerp_color(base, hi, hover);
    let shrink = 1.0 - 0.08 * press;
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size * 0.5 * shrink));
    paint_icon(ui, icon_rect, icon, col);
    if active {
        ui.painter()
            .circle_filled(rect.center() + vec2(0.0, size * 0.42), 1.6, pal.accent);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The big play/pause button: accent-filled circle that breathes on hover.
pub fn play_button(ui: &mut Ui, pal: &Palette, playing: bool, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hover = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), resp.hovered(), ANIM);
    let press =
        ui.ctx()
            .animate_bool_with_time(resp.id.with("p"), resp.is_pointer_button_down_on(), 0.08);
    let scale = 1.0 + 0.06 * hover - 0.08 * press;
    let r = size * 0.5 * scale;
    ui.painter().circle_filled(rect.center(), r, pal.text);
    // Crossfade the glyph between play and pause.
    let t = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("state"), playing, 0.12);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size * 0.42 * scale));
    let dark = Color32::from_rgb(14, 14, 18);
    if t < 1.0 {
        paint_icon(
            ui,
            icon_rect.translate(vec2(size * 0.03, 0.0)),
            Icon::Play,
            dark.gamma_multiply(1.0 - t),
        );
    }
    if t > 0.0 {
        paint_icon(ui, icon_rect, Icon::Pause, dark.gamma_multiply(t));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Thin horizontal slider (seek / volume). Grows and shows a knob on hover.
/// Returns `Some(fraction)` while the user drags or clicks.
pub fn slim_slider(
    ui: &mut Ui,
    pal: &Palette,
    id: Id,
    width: f32,
    frac: f32,
) -> (Response, Option<f32>) {
    let height = 16.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let hover =
        ui.ctx()
            .animate_bool_with_time(id.with("h"), resp.hovered() || resp.dragged(), ANIM);

    let mut out = None;
    let mut shown = frac.clamp(0.0, 1.0);
    if (resp.dragged() || resp.clicked() || resp.is_pointer_button_down_on())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        shown = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        out = Some(shown);
    }

    let th = 3.0 + 2.0 * hover;
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), th));
    let p = ui.painter();
    let rr = CornerRadius::same((th * 0.5).round() as u8);
    p.rect_filled(track, rr, pal.surface_active);
    let mut fill = track;
    fill.set_right(track.left() + track.width() * shown);
    let fill_col = lerp_color(pal.text, pal.accent, hover);
    p.rect_filled(fill, rr, fill_col);
    if hover > 0.01 {
        p.circle_filled(pos2(fill.right(), track.center().y), 6.0 * hover, pal.text);
    }
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), out)
}

/// Sidebar navigation entry with icon, label and animated selection pill.
pub fn nav_item(
    ui: &mut Ui,
    pal: &Palette,
    icon: Option<Icon>,
    label: &str,
    selected: bool,
) -> Response {
    let h = 34.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let hover = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), resp.hovered(), ANIM);
    let sel = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("s"), selected, ANIM);
    let bg = lerp_color(
        pal.surface_hover.gamma_multiply(hover),
        pal.surface_active,
        sel,
    );
    ui.painter().rect_filled(rect, pal.r_small(), bg);
    if sel > 0.0 {
        let bar = Rect::from_min_size(rect.left_top() + vec2(0.0, 9.0), vec2(3.0, h - 18.0));
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), pal.accent.gamma_multiply(sel));
    }
    let col = lerp_color(lerp_color(pal.muted, pal.text, hover), pal.text, sel);
    let mut x = rect.left() + 12.0;
    if let Some(icon) = icon {
        let ir = Rect::from_center_size(pos2(x + 9.0, rect.center().y), Vec2::splat(18.0));
        paint_icon(ui, ir, icon, if selected { pal.accent } else { col });
        x += 28.0;
    }
    let galley = elided(
        ui,
        label,
        FontId::proportional(13.5),
        col,
        rect.right() - x - 8.0,
    );
    ui.painter().galley(
        pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        col,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Single-line text, elided with "…" to fit `max_w`.
pub fn elided(
    ui: &Ui,
    text: &str,
    font: FontId,
    col: Color32,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, col);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(1.0));
    ui.painter().layout_job(job)
}

/// Paint album art (or a placeholder) into `rect`.
pub fn paint_art(
    ui: &Ui,
    pal: &Palette,
    rect: Rect,
    tex: Option<&TextureHandle>,
    rounding: CornerRadius,
    round: bool,
) {
    let p = ui.painter();
    let rr = if round {
        CornerRadius::same((rect.width() / 2.0) as u8)
    } else {
        rounding
    };
    match tex {
        Some(t) => {
            let img = egui::Image::new(t)
                .corner_radius(rr)
                .fit_to_exact_size(rect.size());
            img.paint_at(ui, rect);
        }
        None => {
            p.rect_filled(rect, rr, pal.surface_hover);
            let ir = Rect::from_center_size(rect.center(), Vec2::splat(rect.width() * 0.35));
            paint_icon(ui, ir, Icon::Note, pal.faint);
        }
    }
    p.rect_stroke(rect, rr, pal.border, StrokeKind::Inside);
}

/// Album/playlist/artist card for grids.
pub fn card(
    ui: &mut Ui,
    pal: &Palette,
    tex: Option<&TextureHandle>,
    title: &str,
    subtitle: &str,
    width: f32,
    round: bool,
) -> Response {
    let pad = 10.0;
    let art = width - 2.0 * pad;
    let h = pad + art + 8.0 + 18.0 + 16.0 + pad;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    let hover = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), resp.hovered(), ANIM);
    ui.painter().rect(
        rect,
        pal.r(),
        lerp_color(pal.surface, pal.surface_hover, hover),
        pal.border,
        StrokeKind::Inside,
    );
    let lift = -2.0 * hover;
    let art_rect = Rect::from_min_size(rect.min + vec2(pad, pad + lift), Vec2::splat(art));
    paint_art(ui, pal, art_rect, tex, pal.r_small(), round);
    let text_w = width - 2.0 * pad;
    let g = elided(
        ui,
        title,
        FontId::new(13.5, FontFamily::Name(SEMIBOLD.into())),
        pal.text,
        text_w,
    );
    ui.painter().galley(
        pos2(rect.left() + pad, art_rect.bottom() + 8.0),
        g,
        pal.text,
    );
    let g = elided(ui, subtitle, FontId::proportional(12.0), pal.muted, text_w);
    ui.painter().galley(
        pos2(rect.left() + pad, art_rect.bottom() + 27.0),
        g,
        pal.muted,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Section heading.
pub fn heading(ui: &mut Ui, pal: &Palette, text: &str, size: f32) {
    ui.label(
        egui::RichText::new(text)
            .font(FontId::new(size, FontFamily::Name(SEMIBOLD.into())))
            .color(pal.text),
    );
}

/// Soft translucent panel background with hairline border.
pub fn surface_frame(pal: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.surface)
        .stroke(pal.border)
        .corner_radius(pal.r())
        .inner_margin(egui::Margin::same(14))
}
