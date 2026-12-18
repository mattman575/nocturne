//! Turns a [`Theme`] into egui style + a resolved [`Palette`], and loads
//! fonts through fontconfig.

use std::collections::BTreeMap;
use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
};

use crate::config::{Rgb, Theme};

pub const SEMIBOLD: &str = "semibold";

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub surface_active: Color32,
    pub border: Stroke,
    pub accent: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub radius: f32,
}

fn rgba(c: Rgb, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.0, c.1, c.2, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

impl Palette {
    pub fn from_theme(t: &Theme) -> Self {
        let text = rgba(t.text, 1.0);
        let muted = rgba(t.text_muted, 1.0);
        Self {
            bg: rgba(t.background, t.background_alpha),
            surface: rgba(t.surface, t.surface_alpha),
            surface_hover: rgba(t.surface, (t.surface_alpha * 2.2).max(0.06)),
            surface_active: rgba(t.surface, (t.surface_alpha * 3.2).max(0.10)),
            border: Stroke::new(1.0, rgba(t.border, t.border_alpha)),
            accent: rgba(t.accent, 1.0),
            text,
            muted,
            faint: muted.gamma_multiply(0.55),
            radius: t.corner_radius,
        }
    }

    pub fn r(&self) -> CornerRadius {
        CornerRadius::same(self.radius.round() as u8)
    }
    /// Smaller radius for rows and buttons.
    pub fn r_small(&self) -> CornerRadius {
        CornerRadius::same((self.radius * 0.6).round() as u8)
    }
    /// Accent with readable text on top.
    pub fn on_accent(&self) -> Color32 {
        let [r, g, b, _] = self.accent.to_array();
        let lum = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        if lum > 140.0 {
            Color32::from_rgb(12, 12, 16)
        } else {
            Color32::WHITE
        }
    }
}

/// Apply style. Cheap; call on theme change and when the accent changes.
pub fn apply_style(ctx: &egui::Context, t: &Theme, p: &Palette) {
    ctx.set_zoom_factor(t.scale);
    let size = t.font_size;
    ctx.all_styles_mut(|style| {
        style.text_styles = BTreeMap::from([
            (TextStyle::Small, FontId::proportional(size * 0.82)),
            (TextStyle::Body, FontId::proportional(size)),
            (TextStyle::Button, FontId::proportional(size)),
            (TextStyle::Monospace, FontId::monospace(size * 0.92)),
            (
                TextStyle::Heading,
                FontId::new(size * 2.0, FontFamily::Name(SEMIBOLD.into())),
            ),
        ]);

        let s = &mut style.spacing;
        s.item_spacing = egui::vec2(8.0, 6.0);
        s.button_padding = egui::vec2(10.0, 6.0);
        s.interact_size.y = 28.0;
        s.scroll.bar_width = 6.0;
        s.scroll.floating = true;
        s.scroll.bar_inner_margin = 2.0;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = p.bg;
        v.window_stroke = p.border;
        v.window_corner_radius = p.r();
        v.menu_corner_radius = p.r_small();
        v.extreme_bg_color = p.surface;
        v.faint_bg_color = p.surface;
        v.text_edit_bg_color = Some(p.surface);
        v.hyperlink_color = p.accent;
        v.selection.bg_fill = p.accent.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, p.accent);
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;

        let w = &mut v.widgets;
        for (wv, fill, fg) in [
            (&mut w.noninteractive, Color32::TRANSPARENT, p.muted),
            (&mut w.inactive, p.surface, p.text),
            (&mut w.hovered, p.surface_hover, p.text),
            (&mut w.active, p.surface_active, p.text),
            (&mut w.open, p.surface_hover, p.text),
        ] {
            wv.bg_fill = fill;
            wv.weak_bg_fill = fill;
            wv.bg_stroke = Stroke::NONE;
            wv.corner_radius = p.r_small();
            wv.fg_stroke = Stroke::new(1.0, fg);
            wv.expansion = 0.0;
        }
        w.noninteractive.bg_stroke = p.border;
        w.hovered.bg_stroke = p.border;
    });
}

fn fc_match(pattern: &str) -> Option<String> {
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .output()
        .ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    (!path.is_empty()).then_some(path)
}

/// Load the theme's font family (regular + semibold) via fontconfig, keeping
/// egui's bundled fonts as glyph fallbacks.
pub fn load_fonts(ctx: &egui::Context, family: &str) {
    let mut defs = FontDefinitions::default();
    let mut semibold_chain: Vec<String> = Vec::new();

    if !family.trim().is_empty() {
        let regular = fc_match(family).and_then(|p| std::fs::read(&p).ok());
        let semibold =
            fc_match(&format!("{family}:weight=demibold")).and_then(|p| std::fs::read(&p).ok());
        if let Some(bytes) = regular {
            defs.font_data.insert(
                "theme-regular".into(),
                Arc::new(FontData::from_owned(bytes)),
            );
            defs.families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "theme-regular".into());
            semibold_chain.push("theme-regular".into());
        } else {
            tracing::warn!("font {family:?} not found via fontconfig; using bundled font");
        }
        if let Some(bytes) = semibold {
            defs.font_data.insert(
                "theme-semibold".into(),
                Arc::new(FontData::from_owned(bytes)),
            );
            semibold_chain.insert(0, "theme-semibold".into());
        }
    }
    let fallbacks = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for f in fallbacks {
        if !semibold_chain.contains(&f) {
            semibold_chain.push(f);
        }
    }
    defs.families
        .insert(FontFamily::Name(SEMIBOLD.into()), semibold_chain);
    ctx.set_fonts(defs);
}

/// Linear blend in sRGB space; good enough for UI accents.
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let [ar, ag, ab, aa] = a.to_array();
    let [br, bg, bb, ba] = b.to_array();
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(ar, br), l(ag, bg), l(ab, bb), l(aa, ba))
}
