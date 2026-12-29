//! Altium Designer + Proteus-inspired dark precision palette, egui visuals,
//! custom window icon generator, and crisp vector CAD icons (zero emoji chrome).

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Rounding, Stroke, Vec2};

/// Color tokens for the workbench chrome (Altium Designer Precision Dark Slate).
pub struct Palette;

impl Palette {
    pub const CHROME_BG: Color32 = Color32::from_rgb(24, 27, 32);       // #181B20 menu/status
    pub const PANEL_BG: Color32 = Color32::from_rgb(31, 35, 42);        // #1F232A dock panels
    pub const TOOLBAR_BG: Color32 = Color32::from_rgb(37, 41, 49);      // #252931 toolbars/tabs
    pub const INPUT_BG: Color32 = Color32::from_rgb(22, 25, 30);        // #16191E inputs
    pub const HOVER_BG: Color32 = Color32::from_rgb(48, 54, 65);        // #303641 hover fill
    pub const BORDER: Color32 = Color32::from_rgb(56, 63, 76);          // #383F4C hairline
    pub const BORDER_STRONG: Color32 = Color32::from_rgb(76, 86, 102);  // #4C5666 focus/active

    pub const ACCENT: Color32 = Color32::from_rgb(59, 130, 246);        // #3B82F6 Altium blue
    pub const ACCENT_SOFT: Color32 = Color32::from_rgb(30, 58, 95);     // #1E3A5F active pill
    pub const ACCENT_HI: Color32 = Color32::from_rgb(96, 165, 250);     // #60A5FA

    pub const TEXT: Color32 = Color32::from_rgb(230, 236, 245);         // #E6ECF5
    pub const TEXT_SEC: Color32 = Color32::from_rgb(160, 172, 190);     // #A0ACBE
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(112, 124, 142);   // #707C8E

    pub const OK: Color32 = Color32::from_rgb(34, 197, 94);             // #22C55E
    pub const WARN: Color32 = Color32::from_rgb(245, 158, 11);          // #F59E0B
    pub const ERR: Color32 = Color32::from_rgb(239, 68, 68);            // #EF4444
    pub const INFO: Color32 = Color32::from_rgb(56, 189, 248);          // #38BDF8

    // Layer copper colors (Altium/KiCad industry standard)
    pub const F_CU: Color32 = Color32::from_rgb(232, 93, 84);           // Top Copper red
    pub const IN1_CU: Color32 = Color32::from_rgb(229, 169, 60);        // Mid 1 amber
    pub const IN2_CU: Color32 = Color32::from_rgb(168, 116, 232);       // Mid 2 violet
    pub const B_CU: Color32 = Color32::from_rgb(75, 145, 241);          // Bottom Copper blue
    pub const SILK: Color32 = Color32::from_rgb(232, 234, 240);         // Silkscreen white
    pub const PAD_GOLD: Color32 = Color32::from_rgb(223, 176, 79);      // ENIG gold
    pub const KEEPOUT: Color32 = Color32::from_rgb(217, 119, 182);      // Keepout magenta
    pub const RATSNEST: Color32 = Color32::from_rgb(160, 210, 255);     // Airwires
}

pub fn layer_color(layer: &str) -> Color32 {
    match layer {
        "F.Cu" => Palette::F_CU,
        "B.Cu" => Palette::B_CU,
        "In1.Cu" => Palette::IN1_CU,
        "In2.Cu" => Palette::IN2_CU,
        "Silk" => Palette::SILK,
        "Keepout" => Palette::KEEPOUT,
        _ => Palette::TEXT_SEC,
    }
}

pub fn layer_display_name(layer: &str) -> &'static str {
    match layer {
        "F.Cu" => "Top (F.Cu)",
        "In1.Cu" => "Mid 1 (In1.Cu)",
        "In2.Cu" => "Mid 2 (In2.Cu)",
        "B.Cu" => "Bot (B.Cu)",
        "Silk" => "Top Overlay",
        "Keepout" => "Keep-Out",
        _ => "Layer",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicTheme {
    ProteusLight,
    AltiumDark,
}

impl SchematicTheme {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::ProteusLight => "Proteus Light",
            Self::AltiumDark => "Altium Dark",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolderMask {
    Green,
    Black,
    Blue,
    Red,
    Purple,
    White,
}

impl SolderMask {
    pub fn all() -> &'static [Self] {
        &[
            Self::Green,
            Self::Black,
            Self::Blue,
            Self::Red,
            Self::Purple,
            Self::White,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Green => "Green",
            Self::Black => "Matte Black",
            Self::Blue => "Blue",
            Self::Red => "Red",
            Self::Purple => "Purple",
            Self::White => "White",
        }
    }

    pub fn colors(self) -> (Color32, Color32, Color32) {
        // (top mask, bottom mask, board edge/FR4 core)
        match self {
            Self::Green => (
                Color32::from_rgb(22, 82, 50),
                Color32::from_rgb(16, 62, 38),
                Color32::from_rgb(155, 140, 82),
            ),
            Self::Black => (
                Color32::from_rgb(30, 33, 38),
                Color32::from_rgb(22, 24, 28),
                Color32::from_rgb(142, 130, 84),
            ),
            Self::Blue => (
                Color32::from_rgb(20, 62, 128),
                Color32::from_rgb(14, 46, 98),
                Color32::from_rgb(152, 138, 86),
            ),
            Self::Red => (
                Color32::from_rgb(122, 28, 28),
                Color32::from_rgb(92, 20, 20),
                Color32::from_rgb(152, 138, 86),
            ),
            Self::Purple => (
                Color32::from_rgb(66, 36, 108),
                Color32::from_rgb(48, 26, 82),
                Color32::from_rgb(152, 138, 86),
            ),
            Self::White => (
                Color32::from_rgb(214, 218, 224),
                Color32::from_rgb(190, 194, 200),
                Color32::from_rgb(148, 136, 84),
            ),
        }
    }
}

/// Apply the cohesive Altium/Proteus dark precision desktop theme to egui.
pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Palette::PANEL_BG;
    visuals.panel_fill = Palette::PANEL_BG;
    visuals.faint_bg_color = Color32::from_rgb(27, 30, 37);
    visuals.extreme_bg_color = Palette::INPUT_BG;
    visuals.code_bg_color = Color32::from_rgb(18, 21, 26);
    visuals.override_text_color = Some(Palette::TEXT);

    let r = Rounding::same(3.0);
    visuals.window_rounding = Rounding::same(4.0);
    visuals.menu_rounding = Rounding::same(3.0);
    visuals.window_stroke = Stroke::new(1.0_f32, Palette::BORDER_STRONG);

    visuals.widgets.noninteractive.bg_fill = Palette::PANEL_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Palette::BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Palette::TEXT_SEC);
    visuals.widgets.noninteractive.rounding = r;

    visuals.widgets.inactive.bg_fill = Palette::TOOLBAR_BG;
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(35, 39, 47);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Palette::BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Palette::TEXT);
    visuals.widgets.inactive.rounding = r;

    visuals.widgets.hovered.bg_fill = Palette::HOVER_BG;
    visuals.widgets.hovered.weak_bg_fill = Palette::HOVER_BG;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Palette::BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.rounding = r;

    visuals.widgets.active.bg_fill = Palette::ACCENT_SOFT;
    visuals.widgets.active.weak_bg_fill = Palette::ACCENT_SOFT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Palette::ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.rounding = r;

    visuals.widgets.open.bg_fill = Palette::HOVER_BG;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, Palette::ACCENT);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.open.rounding = r;

    visuals.selection.bg_fill = Palette::ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0_f32, Palette::ACCENT_HI);
    visuals.hyperlink_color = Palette::ACCENT_HI;

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(5.0, 4.0);
    style.spacing.button_padding = Vec2::new(7.0, 3.0);
    style.spacing.interact_size = Vec2::new(22.0, 22.0);
    style.spacing.menu_margin = egui::Margin::same(6.0);
    style.spacing.window_margin = egui::Margin::same(8.0);
    style.spacing.indent = 14.0;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.handle_min_length = 24.0;
    ctx.set_style(style);

    // Silence unused import warning if CornerRadius isn't in egui 0.29
    let _ = std::mem::size_of::<()>();
}

/// Crisp vector CAD toolbar icon button (22x22) with active highlight & tooltip.
#[derive(Clone, Copy)]
pub enum CadIcon {
    Select,
    Wire,
    Route,
    Via,
    Pour,
    Keepout,
    Autoroute,
    Rotate,
    Delete,
    Undo,
    Redo,
    Fit,
    ZoomIn,
    ZoomOut,
    Save,
    Open,
    New,
    Play,
    Pause,
    Step,
    Stop,
    #[allow(dead_code)]
    Reset,
    Sun,
    Moon,
    Ai,
    SingleLayer,
    Probe,
}

pub fn icon_button(
    ui: &mut egui::Ui,
    icon: CadIcon,
    active: bool,
    accent_override: Option<Color32>,
    tooltip: &str,
) -> egui::Response {
    let size = Vec2::new(26.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered();
    let bg = if active {
        Palette::ACCENT_SOFT
    } else if hovered {
        Palette::HOVER_BG
    } else {
        Color32::TRANSPARENT
    };
    let border = if active {
        Stroke::new(1.0_f32, accent_override.unwrap_or(Palette::ACCENT))
    } else if hovered {
        Stroke::new(1.0_f32, Palette::BORDER_STRONG)
    } else {
        Stroke::NONE
    };
    let fg = accent_override.unwrap_or(if active {
        Palette::ACCENT_HI
    } else if hovered {
        Color32::WHITE
    } else {
        Palette::TEXT_SEC
    });

    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(3.0), bg);
    if border.width > 0.0 {
        p.rect_stroke(rect, Rounding::same(3.0), border);
    }
    paint_icon(p, rect.center(), fg, icon);
    resp.on_hover_text(tooltip)
}

fn paint_icon(p: &egui::Painter, c: Pos2, col: Color32, icon: CadIcon) {
    let st = Stroke::new(1.4_f32, col);
    match icon {
        CadIcon::Select => {
            let pts = vec![
                c + Vec2::new(-4.0, -6.0),
                c + Vec2::new(-4.0, 5.5),
                c + Vec2::new(-1.0, 3.0),
                c + Vec2::new(1.5, 6.5),
                c + Vec2::new(3.0, 5.5),
                c + Vec2::new(0.8, 2.2),
                c + Vec2::new(4.5, 2.0),
            ];
            p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        CadIcon::Wire => {
            p.line_segment([c + Vec2::new(-7.0, 4.0), c + Vec2::new(0.0, 4.0)], st);
            p.line_segment([c + Vec2::new(0.0, 4.0), c + Vec2::new(0.0, -4.0)], st);
            p.line_segment([c + Vec2::new(0.0, -4.0), c + Vec2::new(7.0, -4.0)], st);
            p.circle_filled(c + Vec2::new(-7.0, 4.0), 1.8, col);
            p.circle_filled(c + Vec2::new(7.0, -4.0), 1.8, col);
        }
        CadIcon::Route => {
            let st2 = Stroke::new(2.0_f32, col);
            p.line_segment([c + Vec2::new(-7.0, 4.5), c + Vec2::new(-2.0, 4.5)], st2);
            p.line_segment([c + Vec2::new(-2.0, 4.5), c + Vec2::new(2.0, -4.5)], st2);
            p.line_segment([c + Vec2::new(2.0, -4.5), c + Vec2::new(7.0, -4.5)], st2);
            p.circle_stroke(c + Vec2::new(-7.0, 4.5), 2.0, st);
            p.circle_stroke(c + Vec2::new(7.0, -4.5), 2.0, st);
        }
        CadIcon::Via => {
            p.circle_filled(c, 5.5, col);
            p.circle_filled(c, 2.5, Palette::TOOLBAR_BG);
        }
        CadIcon::Pour => {
            let r = Rect::from_center_size(c, Vec2::new(13.0, 11.0));
            p.rect_stroke(r, Rounding::same(1.0), st);
            for i in -2..=2 {
                let x = c.x + i as f32 * 2.5;
                p.line_segment([Pos2::new(x - 2.0, r.bottom()), Pos2::new(x + 2.0, r.top())], Stroke::new(1.0_f32, col));
            }
        }
        CadIcon::Keepout => {
            let r = Rect::from_center_size(c, Vec2::new(12.0, 10.0));
            p.rect_stroke(r, Rounding::same(1.0), st);
            p.line_segment([r.left_top(), r.right_bottom()], st);
            p.line_segment([r.right_top(), r.left_bottom()], st);
        }
        CadIcon::Autoroute => {
            p.line_segment([c + Vec2::new(-7.0, 5.0), c + Vec2::new(-3.0, 5.0)], st);
            p.line_segment([c + Vec2::new(-3.0, 5.0), c + Vec2::new(-3.0, 0.0)], st);
            p.line_segment([c + Vec2::new(-3.0, 0.0), c + Vec2::new(3.0, 0.0)], st);
            p.line_segment([c + Vec2::new(3.0, 0.0), c + Vec2::new(3.0, -5.0)], st);
            p.line_segment([c + Vec2::new(3.0, -5.0), c + Vec2::new(7.0, -5.0)], st);
            p.circle_filled(c + Vec2::new(-7.0, 5.0), 1.6, Palette::OK);
            p.circle_filled(c + Vec2::new(7.0, -5.0), 1.6, Palette::OK);
        }
        CadIcon::Rotate => {
            p.circle_stroke(c, 5.0, st);
            p.line_segment([c + Vec2::new(3.0, -4.5), c + Vec2::new(6.8, -4.5)], st);
            p.line_segment([c + Vec2::new(5.0, -4.5), c + Vec2::new(5.0, -1.0)], st);
        }
        CadIcon::Delete => {
            p.line_segment([c + Vec2::new(-4.5, -4.5), c + Vec2::new(4.5, 4.5)], Stroke::new(1.6_f32, col));
            p.line_segment([c + Vec2::new(4.5, -4.5), c + Vec2::new(-4.5, 4.5)], Stroke::new(1.6_f32, col));
        }
        CadIcon::Undo => {
            p.line_segment([c + Vec2::new(-6.0, -1.0), c + Vec2::new(2.0, -1.0)], st);
            p.line_segment([c + Vec2::new(2.0, -1.0), c + Vec2::new(5.0, 2.0)], st);
            p.line_segment([c + Vec2::new(5.0, 2.0), c + Vec2::new(2.0, 5.0)], st);
            p.line_segment([c + Vec2::new(-6.0, -1.0), c + Vec2::new(-2.5, -4.5)], st);
            p.line_segment([c + Vec2::new(-6.0, -1.0), c + Vec2::new(-2.5, 2.5)], st);
        }
        CadIcon::Redo => {
            p.line_segment([c + Vec2::new(6.0, -1.0), c + Vec2::new(-2.0, -1.0)], st);
            p.line_segment([c + Vec2::new(-2.0, -1.0), c + Vec2::new(-5.0, 2.0)], st);
            p.line_segment([c + Vec2::new(-5.0, 2.0), c + Vec2::new(-2.0, 5.0)], st);
            p.line_segment([c + Vec2::new(6.0, -1.0), c + Vec2::new(2.5, -4.5)], st);
            p.line_segment([c + Vec2::new(6.0, -1.0), c + Vec2::new(2.5, 2.5)], st);
        }
        CadIcon::Fit => {
            let s = 5.5;
            let k = 2.8;
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = c + Vec2::new(sx * s, sy * s);
                p.line_segment([corner, corner + Vec2::new(-sx * k, 0.0)], st);
                p.line_segment([corner, corner + Vec2::new(0.0, -sy * k)], st);
            }
        }
        CadIcon::ZoomIn => {
            p.circle_stroke(c + Vec2::new(-1.5, -1.5), 4.2, st);
            p.line_segment([c + Vec2::new(1.5, 1.5), c + Vec2::new(5.5, 5.5)], st);
            p.line_segment([c + Vec2::new(-3.5, -1.5), c + Vec2::new(0.5, -1.5)], st);
            p.line_segment([c + Vec2::new(-1.5, -3.5), c + Vec2::new(-1.5, 0.5)], st);
        }
        CadIcon::ZoomOut => {
            p.circle_stroke(c + Vec2::new(-1.5, -1.5), 4.2, st);
            p.line_segment([c + Vec2::new(1.5, 1.5), c + Vec2::new(5.5, 5.5)], st);
            p.line_segment([c + Vec2::new(-3.5, -1.5), c + Vec2::new(0.5, -1.5)], st);
        }
        CadIcon::Save => {
            let r = Rect::from_center_size(c, Vec2::new(12.0, 12.0));
            p.rect_stroke(r, Rounding::same(1.0), st);
            p.rect_filled(Rect::from_min_size(r.min + Vec2::new(3.0, 0.5), Vec2::new(6.0, 4.0)), Rounding::ZERO, col);
            p.rect_stroke(Rect::from_min_size(r.min + Vec2::new(2.5, 6.5), Vec2::new(7.0, 5.0)), Rounding::ZERO, st);
        }
        CadIcon::Open => {
            let body = Rect::from_min_max(c + Vec2::new(-6.0, -2.5), c + Vec2::new(6.0, 5.0));
            p.rect_stroke(body, Rounding::same(1.0), st);
            p.line_segment([c + Vec2::new(-6.0, -2.5), c + Vec2::new(-6.0, -5.0)], st);
            p.line_segment([c + Vec2::new(-6.0, -5.0), c + Vec2::new(-1.0, -5.0)], st);
            p.line_segment([c + Vec2::new(-1.0, -5.0), c + Vec2::new(0.5, -2.5)], st);
        }
        CadIcon::New => {
            let r = Rect::from_center_size(c, Vec2::new(10.0, 12.0));
            p.rect_stroke(r, Rounding::same(1.0), st);
            p.line_segment([c + Vec2::new(-2.5, 0.0), c + Vec2::new(2.5, 0.0)], st);
            p.line_segment([c + Vec2::new(0.0, -2.5), c + Vec2::new(0.0, 2.5)], st);
        }
        CadIcon::Play => {
            let pts = vec![
                c + Vec2::new(-4.0, -5.5),
                c + Vec2::new(5.5, 0.0),
                c + Vec2::new(-4.0, 5.5),
            ];
            p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        CadIcon::Pause => {
            p.rect_filled(Rect::from_min_size(c + Vec2::new(-4.5, -5.0), Vec2::new(3.2, 10.0)), Rounding::same(0.5), col);
            p.rect_filled(Rect::from_min_size(c + Vec2::new(1.3, -5.0), Vec2::new(3.2, 10.0)), Rounding::same(0.5), col);
        }
        CadIcon::Step => {
            let pts = vec![
                c + Vec2::new(-5.5, -5.0),
                c + Vec2::new(2.5, 0.0),
                c + Vec2::new(-5.5, 5.0),
            ];
            p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
            p.rect_filled(Rect::from_min_size(c + Vec2::new(3.2, -5.0), Vec2::new(2.4, 10.0)), Rounding::same(0.5), col);
        }
        CadIcon::Stop => {
            p.rect_filled(Rect::from_center_size(c, Vec2::new(9.0, 9.0)), Rounding::same(1.0), col);
        }
        CadIcon::Reset => {
            p.circle_stroke(c, 4.8, st);
            p.line_segment([c + Vec2::new(-6.0, -1.5), c + Vec2::new(-3.2, -4.5)], st);
            p.line_segment([c + Vec2::new(-6.0, -1.5), c + Vec2::new(-2.0, -1.0)], st);
        }
        CadIcon::Sun => {
            p.circle_stroke(c, 3.2, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let dir = Vec2::new(a.cos(), a.sin());
                p.line_segment([c + dir * 4.8, c + dir * 6.8], st);
            }
        }
        CadIcon::Moon => {
            p.circle_stroke(c, 4.8, st);
            p.circle_filled(c + Vec2::new(2.0, -1.5), 3.6, Palette::TOOLBAR_BG);
        }
        CadIcon::Ai => {
            let r = Rect::from_center_size(c, Vec2::new(9.0, 9.0));
            p.rect_stroke(r, Rounding::same(1.5), st);
            p.circle_filled(c, 1.8, col);
            for d in [-2.5_f32, 2.5_f32] {
                p.line_segment([c + Vec2::new(d, -4.5), c + Vec2::new(d, -6.8)], st);
                p.line_segment([c + Vec2::new(d, 4.5), c + Vec2::new(d, 6.8)], st);
                p.line_segment([c + Vec2::new(-4.5, d), c + Vec2::new(-6.8, d)], st);
                p.line_segment([c + Vec2::new(4.5, d), c + Vec2::new(6.8, d)], st);
            }
        }
        CadIcon::SingleLayer => {
            let pts = vec![
                c + Vec2::new(0.0, -5.0),
                c + Vec2::new(6.5, -1.0),
                c + Vec2::new(0.0, 3.0),
                c + Vec2::new(-6.5, -1.0),
            ];
            p.add(egui::Shape::convex_polygon(pts, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 140), st));
            p.line_segment([c + Vec2::new(-5.5, 3.0), c + Vec2::new(0.0, 6.2)], Stroke::new(1.1_f32, col.gamma_multiply(0.5)));
            p.line_segment([c + Vec2::new(5.5, 3.0), c + Vec2::new(0.0, 6.2)], Stroke::new(1.1_f32, col.gamma_multiply(0.5)));
        }
        CadIcon::Probe => {
            p.line_segment([c + Vec2::new(-5.5, 5.5), c + Vec2::new(3.5, -3.5)], Stroke::new(2.0_f32, col));
            p.line_segment([c + Vec2::new(3.5, -3.5), c + Vec2::new(6.0, -6.0)], st);
            p.circle_filled(c + Vec2::new(-5.5, 5.5), 1.8, Palette::WARN);
        }
    }
}

/// Small colored document badge chip for Altium/Proteus-style document tabs.
pub fn badge_chip(ui: &mut egui::Ui, label: &str, col: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(26.0, 14.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(2.0), Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 42));
    p.rect_stroke(rect, Rounding::same(2.0), Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 140)));
    p.text(rect.center(), Align2::CENTER_CENTER, label, FontId::monospace(8.5), col);
}

/// Procedural crisp 64x64 RGBA Brodus EDA app icon (PCB + IC chip mark).
/// Fixes REA finding: brodus-app.exe previously had no embedded icon / generic eframe 'e'.
pub fn app_icon_rgba(size: u32) -> egui::IconData {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let set = |rgba: &mut [u8], x: i32, y: i32, col: [u8; 4]| {
        if x >= 0 && y >= 0 && x < size as i32 && y < size as i32 {
            let idx = ((y as u32 * size + x as u32) * 4) as usize;
            rgba[idx..idx + 4].copy_from_slice(&col);
        }
    };
    let fill_rect = |rgba: &mut [u8], x0: f32, y0: f32, x1: f32, y1: f32, col: [u8; 4]| {
        for y in (y0 as i32)..=(y1 as i32) {
            for x in (x0 as i32)..=(x1 as i32) {
                set(rgba, x, y, col);
            }
        }
    };

    // Rounded dark emerald-slate PCB tile
    for y in 0..size {
        for x in 0..size {
            let fx = (x as f32 + 0.5) / s;
            let fy = (y as f32 + 0.5) / s;
            let dx = (fx - 0.5).abs() - 0.34;
            let dy = (fy - 0.5).abs() - 0.34;
            let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0);
            if dist <= 0.14 {
                let border = dist > 0.115;
                let col = if border {
                    [59, 130, 246, 255]
                } else {
                    [18, 58, 42, 255]
                };
                set(&mut rgba, x as i32, y as i32, col);
            }
        }
    }

    // Gold IC pins extending from chip body
    let gold = [228, 182, 82, 255];
    for i in 0..4 {
        let p = s * (0.31 + i as f32 * 0.125);
        fill_rect(&mut rgba, s * 0.15, p - s * 0.025, s * 0.85, p + s * 0.025, gold);
        fill_rect(&mut rgba, p - s * 0.025, s * 0.15, p + s * 0.025, s * 0.85, gold);
    }

    // Dark matte IC package body
    fill_rect(&mut rgba, s * 0.25, s * 0.25, s * 0.75, s * 0.75, [28, 33, 42, 255]);
    // Inner trace ring
    fill_rect(&mut rgba, s * 0.28, s * 0.28, s * 0.72, s * 0.31, [96, 165, 250, 255]);
    fill_rect(&mut rgba, s * 0.28, s * 0.69, s * 0.72, s * 0.72, [34, 197, 94, 255]);
    // Pin-1 glowing indicator dot
    fill_rect(&mut rgba, s * 0.33, s * 0.36, s * 0.42, s * 0.45, [59, 130, 246, 255]);
    // Signal waveform bar
    fill_rect(&mut rgba, s * 0.45, s * 0.51, s * 0.66, s * 0.57, [230, 236, 245, 255]);
    fill_rect(&mut rgba, s * 0.52, s * 0.39, s * 0.58, s * 0.62, [230, 236, 245, 255]);

    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}
