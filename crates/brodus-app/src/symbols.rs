//! IEEE/IEC vector schematic symbol renderer for all 19 Brodus `ComponentKind`s,
//! accurate pin offsets matching `brodus-sim`, Proteus-style live pin logic dots,
//! glowing LEDs, clickable tactile push-buttons, and mini device picker previews.

use crate::theme::SchematicTheme;
use brodus_core::{Component, ComponentKind};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Rounding, Shape, Stroke, Vec2};
use std::collections::BTreeMap;

/// Exact color set for the schematic sheet (supports both Proteus Light Paper & Altium Dark).
pub struct SchColors {
    pub bg: Color32,
    pub grid_minor: Color32,
    pub grid_major: Color32,
    pub frame: Color32,
    pub frame_text: Color32,
    pub title_bg: Color32,
    pub body_stroke: Color32,
    pub body_fill: Color32,
    pub wire: Color32,
    pub wire_active: Color32,
    pub net_label: Color32,
    pub refdes: Color32,
    pub value: Color32,
    pub pin_text: Color32,
    pub pin_dot: Color32,
    pub sel_glow: Color32,
}

impl SchColors {
    pub fn for_theme(theme: SchematicTheme) -> Self {
        match theme {
            SchematicTheme::ProteusLight => Self {
                bg: Color32::from_rgb(245, 247, 241),         // Classic Proteus ISIS drafting sheet
                grid_minor: Color32::from_rgb(225, 230, 219),
                grid_major: Color32::from_rgb(198, 206, 192),
                frame: Color32::from_rgb(29, 78, 168),        // Classic blueprint blue frame
                frame_text: Color32::from_rgb(29, 78, 168),
                title_bg: Color32::from_rgb(236, 240, 232),
                body_stroke: Color32::from_rgb(138, 16, 16),  // Classic Proteus maroon symbol lines
                body_fill: Color32::from_rgb(252, 248, 218),  // Soft IC cream fill
                wire: Color32::from_rgb(0, 128, 0),           // Classic Proteus green wires
                wire_active: Color32::from_rgb(217, 119, 6),
                net_label: Color32::from_rgb(15, 76, 129),
                refdes: Color32::from_rgb(15, 23, 42),
                value: Color32::from_rgb(124, 45, 18),
                pin_text: Color32::from_rgb(51, 65, 85),
                pin_dot: Color32::from_rgb(190, 24, 24),
                sel_glow: Color32::from_rgb(37, 99, 235),
            },
            SchematicTheme::AltiumDark => Self {
                bg: Color32::from_rgb(19, 23, 29),
                grid_minor: Color32::from_rgb(29, 35, 44),
                grid_major: Color32::from_rgb(42, 50, 62),
                frame: Color32::from_rgb(68, 82, 102),
                frame_text: Color32::from_rgb(126, 142, 164),
                title_bg: Color32::from_rgb(26, 31, 39),
                body_stroke: Color32::from_rgb(245, 198, 112), // Warm Altium gold symbol lines
                body_fill: Color32::from_rgb(28, 38, 52),
                wire: Color32::from_rgb(88, 214, 141),
                wire_active: Color32::from_rgb(255, 206, 92),
                net_label: Color32::from_rgb(125, 211, 252),
                refdes: Color32::from_rgb(240, 244, 250),
                value: Color32::from_rgb(255, 210, 120),
                pin_text: Color32::from_rgb(156, 172, 192),
                pin_dot: Color32::from_rgb(248, 113, 113),
                sel_glow: Color32::from_rgb(96, 165, 250),
            },
        }
    }
}

/// Logical (unscaled) pin offsets in schematic world coordinates (matching `brodus-sim` pin order!).
/// World coords match `Component::x / y` where default demo spacing is ~100..120 units.
pub fn local_pin_offsets(kind: ComponentKind) -> Vec<(usize, Vec2, &'static str)> {
    match kind {
        ComponentKind::Ground => vec![(1, Vec2::new(0.0, -18.0), "")],
        ComponentKind::Junction => vec![(1, Vec2::new(0.0, 0.0), "")],
        ComponentKind::DcVoltage
        | ComponentKind::PulseVoltage
        | ComponentKind::SineVoltage
        | ComponentKind::DcCurrent => vec![
            (1, Vec2::new(0.0, -32.0), "+"),
            (2, Vec2::new(0.0, 32.0), "-"),
        ],
        ComponentKind::Resistor
        | ComponentKind::Capacitor
        | ComponentKind::Inductor
        | ComponentKind::PushButton
        | ComponentKind::Connector => vec![
            (1, Vec2::new(-32.0, 0.0), "1"),
            (2, Vec2::new(32.0, 0.0), "2"),
        ],
        ComponentKind::Diode | ComponentKind::Led => vec![
            (1, Vec2::new(-32.0, 0.0), "A"),
            (2, Vec2::new(32.0, 0.0), "K"),
        ],
        // Matches brodus-sim: BJT pin1=C, pin2=B, pin3=E
        ComponentKind::BjtNpn => vec![
            (1, Vec2::new(16.0, -28.0), "C"),
            (2, Vec2::new(-32.0, 0.0), "B"),
            (3, Vec2::new(16.0, 28.0), "E"),
        ],
        // Matches brodus-sim: MOSFET pin1=D, pin2=G, pin3=S
        ComponentKind::MosfetN | ComponentKind::MosfetP => vec![
            (1, Vec2::new(16.0, -28.0), "D"),
            (2, Vec2::new(-32.0, 0.0), "G"),
            (3, Vec2::new(16.0, 28.0), "S"),
        ],
        // Matches brodus-sim: OpAmp pin1=+, pin2=-, pin3=OUT
        ComponentKind::OpAmp => vec![
            (1, Vec2::new(-34.0, 12.0), "+"),
            (2, Vec2::new(-34.0, -12.0), "-"),
            (3, Vec2::new(34.0, 0.0), "OUT"),
        ],
        ComponentKind::LogicGate => vec![
            (1, Vec2::new(-32.0, -10.0), "A"),
            (2, Vec2::new(-32.0, 10.0), "B"),
            (3, Vec2::new(32.0, 0.0), "Y"),
        ],
        // Output pins PB0..PB3 on RIGHT (matches demo_mcu_3d_live & demo_mcu_blink_rc left-to-right flow)
        ComponentKind::Mcu => vec![
            (1, Vec2::new(46.0, -24.0), "PB0"),
            (2, Vec2::new(46.0, -8.0), "PB1"),
            (3, Vec2::new(46.0, 8.0), "PB2"),
            (4, Vec2::new(46.0, 24.0), "PB3"),
            (5, Vec2::new(-46.0, 24.0), "PB4"),
            (6, Vec2::new(-46.0, 8.0), "PB5"),
            (7, Vec2::new(-46.0, -8.0), "TX"),
            (8, Vec2::new(-46.0, -24.0), "RX"),
        ],
    }
}

/// Rotated pin offsets in schematic world coordinates.
pub fn schematic_pin_offsets(c: &Component) -> Vec<(usize, Vec2)> {
    let rad = (c.angle as f32).to_radians();
    let (sa, ca) = rad.sin_cos();
    local_pin_offsets(c.kind)
        .into_iter()
        .map(|(pin, off, _)| (pin, Vec2::new(off.x * ca - off.y * sa, off.x * sa + off.y * ca)))
        .collect()
}

pub fn component_hit_half_size(kind: ComponentKind) -> Vec2 {
    match kind {
        ComponentKind::Mcu => Vec2::new(40.0, 36.0),
        ComponentKind::OpAmp | ComponentKind::LogicGate => Vec2::new(28.0, 24.0),
        ComponentKind::BjtNpn | ComponentKind::MosfetN | ComponentKind::MosfetP => {
            Vec2::new(26.0, 26.0)
        }
        ComponentKind::Ground | ComponentKind::Junction => Vec2::new(16.0, 16.0),
        _ => Vec2::new(24.0, 20.0),
    }
}

/// Paint a crisp rotated vector schematic symbol.
pub fn paint_symbol(
    painter: &egui::Painter,
    center: Pos2,
    zoom: f32,
    kind: ComponentKind,
    angle_deg: f64,
    value: &str,
    colors: &SchColors,
    selected: bool,
    dnp: bool,
    led_brightness: f32,
    button_pressed: bool,
    ghost_alpha: f32,
) {
    let rad = (angle_deg as f32).to_radians();
    let (sa, ca) = rad.sin_cos();
    let xf = |x: f32, y: f32| -> Pos2 {
        center + Vec2::new((x * ca - y * sa) * zoom, (x * sa + y * ca) * zoom)
    };
    let fade = |c: Color32| -> Color32 {
        if ghost_alpha < 0.99 {
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (c.a() as f32 * ghost_alpha) as u8)
        } else {
            c
        }
    };

    let stroke_col = if selected {
        fade(colors.sel_glow)
    } else if dnp {
        fade(colors.body_stroke.gamma_multiply(0.45))
    } else {
        fade(colors.body_stroke)
    };
    let w = (if selected { 2.3 } else { 1.75 } * zoom.clamp(0.7, 1.8)).max(1.1);
    let st = Stroke::new(w, stroke_col);
    let fill = fade(colors.body_fill);

    // Selection bounding halo
    if selected && ghost_alpha > 0.9 {
        let hs = component_hit_half_size(kind) * zoom;
        let sel_r = Rect::from_center_size(center, hs * 2.15);
        painter.rect_filled(
            sel_r,
            Rounding::same(3.0),
            Color32::from_rgba_unmultiplied(colors.sel_glow.r(), colors.sel_glow.g(), colors.sel_glow.b(), 28),
        );
        painter.rect_stroke(sel_r, Rounding::same(3.0), Stroke::new(1.0_f32, colors.sel_glow));
    }

    let poly = |pts: &[(f32, f32)], closed: bool| {
        let screen: Vec<Pos2> = pts.iter().map(|&(x, y)| xf(x, y)).collect();
        for seg in screen.windows(2) {
            painter.line_segment([seg[0], seg[1]], st);
        }
        if closed && screen.len() > 2 {
            painter.line_segment([*screen.last().unwrap(), screen[0]], st);
        }
    };

    match kind {
        ComponentKind::Resistor => {
            // Classic IEEE zig-zag resistor (matches Proteus/Altium US style)
            poly(
                &[
                    (-32.0, 0.0),
                    (-18.0, 0.0),
                    (-15.0, -7.0),
                    (-9.0, 7.0),
                    (-3.0, -7.0),
                    (3.0, 7.0),
                    (9.0, -7.0),
                    (15.0, 7.0),
                    (18.0, 0.0),
                    (32.0, 0.0),
                ],
                false,
            );
        }
        ComponentKind::Capacitor => {
            painter.line_segment([xf(-32.0, 0.0), xf(-4.5, 0.0)], st);
            painter.line_segment([xf(4.5, 0.0), xf(32.0, 0.0)], st);
            painter.line_segment([xf(-4.5, -13.0), xf(-4.5, 13.0)], Stroke::new(w * 1.25, stroke_col));
            painter.line_segment([xf(4.5, -13.0), xf(4.5, 13.0)], Stroke::new(w * 1.25, stroke_col));
        }
        ComponentKind::Inductor => {
            painter.line_segment([xf(-32.0, 0.0), xf(-18.0, 0.0)], st);
            painter.line_segment([xf(18.0, 0.0), xf(32.0, 0.0)], st);
            for bump in 0..4 {
                let cx = -13.5 + bump as f32 * 9.0;
                let mut pts = Vec::with_capacity(9);
                for k in 0..=8 {
                    let a = std::f32::consts::PI * (1.0 - k as f32 / 8.0);
                    pts.push((cx + 4.5 * a.cos(), -6.0 * a.sin()));
                }
                poly(&pts, false);
            }
        }
        ComponentKind::Diode | ComponentKind::Led => {
            let is_led = kind == ComponentKind::Led;
            if is_led && led_brightness > 0.04 && ghost_alpha > 0.9 {
                let gr = 20.0 * zoom;
                painter.circle_filled(
                    xf(0.0, 0.0),
                    gr * (1.0 + led_brightness * 0.7),
                    Color32::from_rgba_unmultiplied(255, 70, 50, (95.0 * led_brightness) as u8),
                );
                painter.circle_filled(
                    xf(0.0, 0.0),
                    gr * 0.65,
                    Color32::from_rgba_unmultiplied(255, 180, 90, (130.0 * led_brightness) as u8),
                );
            }
            painter.line_segment([xf(-32.0, 0.0), xf(-9.0, 0.0)], st);
            painter.line_segment([xf(9.0, 0.0), xf(32.0, 0.0)], st);
            let tri = vec![xf(-9.0, -9.5), xf(-9.0, 9.5), xf(9.0, 0.0)];
            let tri_fill = if is_led && led_brightness > 0.05 {
                Color32::from_rgb(
                    (180.0 + 75.0 * led_brightness) as u8,
                    (40.0 + 110.0 * led_brightness) as u8,
                    40,
                )
            } else {
                fill
            };
            painter.add(Shape::convex_polygon(tri, tri_fill, st));
            painter.line_segment([xf(9.0, -9.5), xf(9.0, 9.5)], Stroke::new(w * 1.2, stroke_col));
            if is_led {
                let ray_col = if led_brightness > 0.05 {
                    Color32::from_rgb(255, 130, 70)
                } else {
                    stroke_col
                };
                let rst = Stroke::new((w * 0.75).max(1.0), ray_col);
                for dx in [-2.0_f32, 5.0_f32] {
                    let s = xf(dx, -11.0);
                    let e = xf(dx + 6.0, -19.0);
                    painter.line_segment([s, e], rst);
                    painter.line_segment([e, xf(dx + 2.0, -18.5)], rst);
                    painter.line_segment([e, xf(dx + 6.0, -15.0)], rst);
                }
            }
        }
        ComponentKind::PushButton => {
            painter.line_segment([xf(-32.0, 0.0), xf(-11.0, 0.0)], st);
            painter.line_segment([xf(11.0, 0.0), xf(32.0, 0.0)], st);
            painter.circle_stroke(xf(-10.0, 0.0), 3.0 * zoom, st);
            painter.circle_stroke(xf(10.0, 0.0), 3.0 * zoom, st);
            if button_pressed {
                let on_st = Stroke::new(w * 1.2, Color32::from_rgb(34, 197, 94));
                painter.line_segment([xf(-10.0, -2.0), xf(10.0, -2.0)], on_st);
                painter.line_segment([xf(0.0, -2.0), xf(0.0, -10.0)], on_st);
                painter.line_segment([xf(-7.0, -10.0), xf(7.0, -10.0)], on_st);
            } else {
                painter.line_segment([xf(-10.0, -7.5), xf(10.0, -7.5)], st);
                painter.line_segment([xf(0.0, -7.5), xf(0.0, -15.5)], st);
                painter.line_segment([xf(-7.0, -15.5), xf(7.0, -15.5)], st);
            }
        }
        ComponentKind::BjtNpn => {
            painter.circle_stroke(xf(2.0, 0.0), 17.0 * zoom, st);
            painter.line_segment([xf(-32.0, 0.0), xf(-6.0, 0.0)], st); // Base lead
            painter.line_segment([xf(-6.0, -10.0), xf(-6.0, 10.0)], Stroke::new(w * 1.35, stroke_col)); // Base bar
            painter.line_segment([xf(-6.0, -5.0), xf(16.0, -18.0)], st);
            painter.line_segment([xf(16.0, -18.0), xf(16.0, -28.0)], st); // Collector
            painter.line_segment([xf(-6.0, 5.0), xf(16.0, 18.0)], st);
            painter.line_segment([xf(16.0, 18.0), xf(16.0, 28.0)], st); // Emitter
            let arrow = vec![xf(11.0, 15.0), xf(4.5, 14.5), xf(7.5, 9.0)];
            painter.add(Shape::convex_polygon(arrow, stroke_col, Stroke::NONE));
        }
        ComponentKind::MosfetN | ComponentKind::MosfetP => {
            let is_p = kind == ComponentKind::MosfetP;
            painter.circle_stroke(xf(2.0, 0.0), 17.5 * zoom, Stroke::new(w * 0.85, stroke_col.gamma_multiply(0.65)));
            // Gate
            painter.line_segment([xf(-32.0, 0.0), xf(-9.0, 0.0)], st);
            painter.line_segment([xf(-9.0, -10.0), xf(-9.0, 10.0)], st);
            // Broken enhancement channel bars
            for y0 in [-11.0_f32, -2.5_f32, 6.0_f32] {
                painter.line_segment([xf(-3.5, y0), xf(-3.5, y0 + 5.0)], Stroke::new(w * 1.25, stroke_col));
            }
            // Drain & Source
            painter.line_segment([xf(-3.5, -8.5), xf(16.0, -8.5)], st);
            painter.line_segment([xf(16.0, -8.5), xf(16.0, -28.0)], st);
            painter.line_segment([xf(-3.5, 8.5), xf(16.0, 8.5)], st);
            painter.line_segment([xf(16.0, 8.5), xf(16.0, 28.0)], st);
            // Substrate link
            painter.line_segment([xf(-3.5, 0.0), xf(8.0, 0.0)], st);
            painter.line_segment([xf(8.0, 0.0), xf(8.0, 8.5)], st);
            let arrow = if is_p {
                vec![xf(6.0, 0.0), xf(0.5, -3.5), xf(0.5, 3.5)]
            } else {
                vec![xf(-3.5, 0.0), xf(2.5, -3.5), xf(2.5, 3.5)]
            };
            painter.add(Shape::convex_polygon(arrow, stroke_col, Stroke::NONE));
        }
        ComponentKind::OpAmp => {
            painter.line_segment([xf(-34.0, 12.0), xf(-20.0, 12.0)], st);
            painter.line_segment([xf(-34.0, -12.0), xf(-20.0, -12.0)], st);
            painter.line_segment([xf(22.0, 0.0), xf(34.0, 0.0)], st);
            let tri = vec![xf(-20.0, -24.0), xf(-20.0, 24.0), xf(22.0, 0.0)];
            painter.add(Shape::convex_polygon(tri, fill, st));
            // + and - marks (pin 1 = +, pin 2 = -)
            painter.text(xf(-12.0, 11.5), Align2::CENTER_CENTER, "+", FontId::monospace((11.5 * zoom).max(8.0)), stroke_col);
            painter.text(xf(-12.0, -11.5), Align2::CENTER_CENTER, "−", FontId::monospace((12.0 * zoom).max(8.0)), stroke_col);
        }
        ComponentKind::LogicGate => {
            painter.line_segment([xf(-32.0, -10.0), xf(-16.0, -10.0)], st);
            painter.line_segment([xf(-32.0, 10.0), xf(-16.0, 10.0)], st);
            painter.line_segment([xf(18.0, 0.0), xf(32.0, 0.0)], st);
            let r = Rect::from_center_size(xf(1.0, 0.0), Vec2::new(34.0, 32.0) * zoom);
            painter.rect_filled(r, Rounding::same(4.0 * zoom), fill);
            painter.rect_stroke(r, Rounding::same(4.0 * zoom), st);
            let lbl = match value.to_ascii_uppercase().as_str() {
                "OR" => "≥1",
                "NAND" => "&̄",
                "NOR" => "≥1̄",
                "XOR" => "=1",
                "NOT" | "INV" => "1",
                _ => "&",
            };
            painter.text(xf(1.0, 0.0), Align2::CENTER_CENTER, lbl, FontId::monospace((13.0 * zoom).max(9.0)), stroke_col);
        }
        ComponentKind::Mcu => {
            let tl = xf(-32.0, -36.0);
            let br = xf(32.0, 36.0);
            let body = Rect::from_two_pos(tl, br);
            painter.rect_filled(body, Rounding::same(3.0 * zoom), fill);
            painter.rect_stroke(body, Rounding::same(3.0 * zoom), st);
            // Classic DIP top-center semicircle notch (never overlaps pin labels!)
            painter.circle_stroke(xf(0.0, -36.0), 6.0 * zoom, st);
            painter.rect_filled(
                Rect::from_two_pos(xf(-8.0, -43.0), xf(8.0, -36.5)),
                Rounding::ZERO,
                colors.bg,
            );
            // Subtle pin-1 marker dot at top-right corner (next to PB0)
            painter.circle_filled(xf(26.5, -31.0), 2.0 * zoom, stroke_col);
            // Leads & pin labels
            let fs = (7.8 * zoom).clamp(6.0, 11.5);
            for (_, off, pname) in local_pin_offsets(ComponentKind::Mcu) {
                let left = off.x < 0.0;
                let edge_x = if left { -32.0 } else { 32.0 };
                painter.line_segment([xf(off.x, off.y), xf(edge_x, off.y)], st);
                let align = if left { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER };
                let tx = if left { -27.0 } else { 27.0 };
                painter.text(xf(tx, off.y), align, pname, FontId::monospace(fs), fade(colors.pin_text));
            }
        }
        ComponentKind::DcVoltage => {
            painter.line_segment([xf(0.0, -32.0), xf(0.0, -16.0)], st);
            painter.line_segment([xf(0.0, 16.0), xf(0.0, 32.0)], st);
            painter.circle_filled(xf(0.0, 0.0), 16.0 * zoom, fill);
            painter.circle_stroke(xf(0.0, 0.0), 16.0 * zoom, st);
            // + / -
            painter.line_segment([xf(-4.0, -7.0), xf(4.0, -7.0)], st);
            painter.line_segment([xf(0.0, -11.0), xf(0.0, -3.0)], st);
            painter.line_segment([xf(-4.0, 7.5), xf(4.0, 7.5)], st);
        }
        ComponentKind::PulseVoltage => {
            painter.line_segment([xf(0.0, -32.0), xf(0.0, -16.0)], st);
            painter.line_segment([xf(0.0, 16.0), xf(0.0, 32.0)], st);
            painter.circle_filled(xf(0.0, 0.0), 16.0 * zoom, fill);
            painter.circle_stroke(xf(0.0, 0.0), 16.0 * zoom, st);
            poly(&[(-9.0, 4.0), (-5.0, 4.0), (-5.0, -5.0), (1.0, -5.0), (1.0, 4.0), (6.0, 4.0), (6.0, -5.0), (9.0, -5.0)], false);
        }
        ComponentKind::SineVoltage => {
            painter.line_segment([xf(0.0, -32.0), xf(0.0, -16.0)], st);
            painter.line_segment([xf(0.0, 16.0), xf(0.0, 32.0)], st);
            painter.circle_filled(xf(0.0, 0.0), 16.0 * zoom, fill);
            painter.circle_stroke(xf(0.0, 0.0), 16.0 * zoom, st);
            let pts: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0;
                    (-9.5 + 19.0 * t, -6.5 * (t * std::f32::consts::TAU).sin())
                })
                .collect();
            poly(&pts, false);
        }
        ComponentKind::DcCurrent => {
            painter.line_segment([xf(0.0, -32.0), xf(0.0, -16.0)], st);
            painter.line_segment([xf(0.0, 16.0), xf(0.0, 32.0)], st);
            painter.circle_filled(xf(0.0, 0.0), 16.0 * zoom, fill);
            painter.circle_stroke(xf(0.0, 0.0), 16.0 * zoom, st);
            painter.line_segment([xf(0.0, 9.0), xf(0.0, -9.0)], st);
            painter.line_segment([xf(0.0, -9.0), xf(-4.5, -3.5)], st);
            painter.line_segment([xf(0.0, -9.0), xf(4.5, -3.5)], st);
        }
        ComponentKind::Connector => {
            painter.line_segment([xf(-32.0, 0.0), xf(-18.0, 0.0)], st);
            painter.line_segment([xf(18.0, 0.0), xf(32.0, 0.0)], st);
            let r = Rect::from_two_pos(xf(-18.0, -11.0), xf(18.0, 11.0));
            painter.rect_filled(r, Rounding::same(2.0 * zoom), fill);
            painter.rect_stroke(r, Rounding::same(2.0 * zoom), st);
            painter.circle_stroke(xf(-8.0, 0.0), 3.0 * zoom, st);
            painter.circle_stroke(xf(8.0, 0.0), 3.0 * zoom, st);
        }
        ComponentKind::Ground => {
            painter.line_segment([xf(0.0, -18.0), xf(0.0, 0.0)], st);
            painter.line_segment([xf(-13.0, 0.0), xf(13.0, 0.0)], st);
            painter.line_segment([xf(-8.5, 5.0), xf(8.5, 5.0)], st);
            painter.line_segment([xf(-4.0, 10.0), xf(4.0, 10.0)], st);
        }
        ComponentKind::Junction => {
            painter.circle_filled(xf(0.0, 0.0), 4.0 * zoom, fade(colors.wire));
        }
    }
}

/// Draw RefDes + Value labels positioned cleanly around a schematic symbol.
pub fn paint_component_labels(
    painter: &egui::Painter,
    c: &Component,
    center: Pos2,
    zoom: f32,
    colors: &SchColors,
    extra_note: Option<&str>,
) {
    if matches!(c.kind, ComponentKind::Ground | ComponentKind::Junction) {
        return;
    }
    let fs_id = (11.0 * zoom.clamp(0.7, 1.6)).max(8.5);
    let fs_val = (9.5 * zoom.clamp(0.7, 1.5)).max(7.5);
    let vertical = ((c.angle.round() as i32) % 180) != 0;
    let is_source = matches!(
        c.kind,
        ComponentKind::DcVoltage
            | ComponentKind::PulseVoltage
            | ComponentKind::SineVoltage
            | ComponentKind::DcCurrent
    );
    let disp_val = match c.kind {
        ComponentKind::DcVoltage => format!("{}V", c.value),
        ComponentKind::PulseVoltage => format!("{}V PWM", c.value),
        ComponentKind::SineVoltage => format!("{}V~", c.value),
        ComponentKind::DcCurrent => format!("{}A", c.value),
        _ => c.value.clone(),
    };
    let val_str = if c.dnp {
        format!("{disp_val} [DNP]")
    } else {
        disp_val
    };

    if c.kind == ComponentKind::Mcu {
        painter.text(
            center + Vec2::new(0.0, -40.0 * zoom),
            Align2::CENTER_BOTTOM,
            &c.id,
            FontId::monospace(fs_id),
            colors.refdes,
        );
        painter.text(
            center + Vec2::new(0.0, 40.0 * zoom),
            Align2::CENTER_TOP,
            extra_note.unwrap_or(&val_str),
            FontId::monospace(fs_val),
            colors.value,
        );
    } else if vertical || is_source {
        let ox = if is_source { 21.0 } else { 18.0 } * zoom;
        painter.text(
            center + Vec2::new(ox, -6.0 * zoom),
            Align2::LEFT_CENTER,
            &c.id,
            FontId::monospace(fs_id),
            colors.refdes,
        );
        painter.text(
            center + Vec2::new(ox, 7.0 * zoom),
            Align2::LEFT_CENTER,
            &val_str,
            FontId::monospace(fs_val),
            colors.value,
        );
    } else {
        let dy = match c.kind {
            ComponentKind::OpAmp => 28.0,
            ComponentKind::BjtNpn | ComponentKind::MosfetN | ComponentKind::MosfetP => 24.0,
            _ => 17.0,
        } * zoom;
        painter.text(
            center + Vec2::new(0.0, -dy),
            Align2::CENTER_BOTTOM,
            &c.id,
            FontId::monospace(fs_id),
            colors.refdes,
        );
        painter.text(
            center + Vec2::new(0.0, dy + 1.0 * zoom),
            Align2::CENTER_TOP,
            &val_str,
            FontId::monospace(fs_val),
            colors.value,
        );
    }
}

/// Proteus VSM-style live logic state square dot rendered directly on schematic pins.
pub fn logic_dot_color(v: f64, vdd: f64) -> Color32 {
    let ratio = v / vdd.max(1e-3);
    if ratio >= 0.58 {
        Color32::from_rgb(239, 68, 68) // Logic HIGH = Red (classic Proteus!)
    } else if ratio <= 0.25 {
        Color32::from_rgb(59, 130, 246) // Logic LOW = Blue (classic Proteus!)
    } else {
        Color32::from_rgb(245, 198, 66) // Analog / Transition = Yellow
    }
}

/// Draws the classic engineering sheet frame with zone grid (A-D, 1-6) and title block.
pub fn paint_sheet_frame(
    painter: &egui::Painter,
    sheet_min: Pos2,
    sheet_max: Pos2,
    zoom: f32,
    colors: &SchColors,
    title: &str,
    part_count: usize,
    net_count: usize,
) {
    let outer = Rect::from_min_max(sheet_min, sheet_max);
    let m = 18.0 * zoom;
    let inner = outer.shrink(m);

    painter.rect_stroke(outer, Rounding::ZERO, Stroke::new(1.5_f32, colors.frame));
    painter.rect_stroke(inner, Rounding::ZERO, Stroke::new(1.0_f32, colors.frame));

    let fs = (9.5 * zoom).clamp(7.0, 12.0);
    // Horizontal zone ticks (1..6)
    for i in 0..6 {
        let t0 = i as f32 / 6.0;
        let t1 = (i + 1) as f32 / 6.0;
        let xm = inner.left() + (t0 + t1) * 0.5 * inner.width();
        let xdiv = inner.left() + t1 * inner.width();
        if i < 5 {
            painter.line_segment([Pos2::new(xdiv, outer.top()), Pos2::new(xdiv, inner.top())], Stroke::new(1.0_f32, colors.frame));
            painter.line_segment([Pos2::new(xdiv, inner.bottom()), Pos2::new(xdiv, outer.bottom())], Stroke::new(1.0_f32, colors.frame));
        }
        let lbl = format!("{}", i + 1);
        painter.text(Pos2::new(xm, (outer.top() + inner.top()) * 0.5), Align2::CENTER_CENTER, &lbl, FontId::monospace(fs), colors.frame_text);
        painter.text(Pos2::new(xm, (inner.bottom() + outer.bottom()) * 0.5), Align2::CENTER_CENTER, &lbl, FontId::monospace(fs), colors.frame_text);
    }
    // Vertical zone ticks (A..D)
    for (i, ch) in ['A', 'B', 'C', 'D'].iter().enumerate() {
        let t0 = i as f32 / 4.0;
        let t1 = (i + 1) as f32 / 4.0;
        let ym = inner.top() + (t0 + t1) * 0.5 * inner.height();
        let ydiv = inner.top() + t1 * inner.height();
        if i < 3 {
            painter.line_segment([Pos2::new(outer.left(), ydiv), Pos2::new(inner.left(), ydiv)], Stroke::new(1.0_f32, colors.frame));
            painter.line_segment([Pos2::new(inner.right(), ydiv), Pos2::new(outer.right(), ydiv)], Stroke::new(1.0_f32, colors.frame));
        }
        let lbl = ch.to_string();
        painter.text(Pos2::new((outer.left() + inner.left()) * 0.5, ym), Align2::CENTER_CENTER, &lbl, FontId::monospace(fs), colors.frame_text);
        painter.text(Pos2::new((inner.right() + outer.right()) * 0.5, ym), Align2::CENTER_CENTER, &lbl, FontId::monospace(fs), colors.frame_text);
    }

    // Bottom-right Title Block (Altium/Proteus style)
    let tb_w = 230.0 * zoom;
    let tb_h = 66.0 * zoom;
    let tb = Rect::from_min_max(inner.right_bottom() - Vec2::new(tb_w, tb_h), inner.right_bottom());
    painter.rect_filled(tb, Rounding::ZERO, colors.title_bg);
    painter.rect_stroke(tb, Rounding::ZERO, Stroke::new(1.2_f32, colors.frame));
    let row_y = tb.top() + tb_h * 0.46;
    painter.line_segment([Pos2::new(tb.left(), row_y), Pos2::new(tb.right(), row_y)], Stroke::new(1.0_f32, colors.frame));
    painter.text(
        tb.left_top() + Vec2::new(8.0 * zoom, 7.0 * zoom),
        Align2::LEFT_TOP,
        title,
        FontId::proportional((12.0 * zoom).clamp(8.5, 16.0)),
        colors.refdes,
    );
    painter.text(
        Pos2::new(tb.left() + 8.0 * zoom, row_y + 6.0 * zoom),
        Align2::LEFT_TOP,
        format!("Sheet: Main (1/1)   Parts: {part_count}   Nets: {net_count}"),
        FontId::monospace((8.2 * zoom).clamp(6.0, 11.0)),
        colors.frame_text,
    );
    painter.text(
        Pos2::new(tb.left() + 8.0 * zoom, tb.bottom() - 6.0 * zoom),
        Align2::LEFT_BOTTOM,
        format!("Brodus EDA v{}   Rev 1.0", env!("CARGO_PKG_VERSION")),
        FontId::monospace((8.0 * zoom).clamp(6.0, 10.5)),
        colors.frame_text,
    );
}

/// Renders a crisp symbol preview box for the Proteus-style Device Picker.
pub fn paint_device_preview(ui: &mut egui::Ui, kind: ComponentKind, theme: SchematicTheme) {
    let size = Vec2::new(ui.available_width().max(120.0), 76.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let colors = SchColors::for_theme(theme);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, Rounding::same(3.0), colors.bg);
    p.rect_stroke(rect, Rounding::same(3.0), Stroke::new(1.0_f32, crate::theme::Palette::BORDER));
    let zoom = match kind {
        ComponentKind::Mcu => 0.72,
        ComponentKind::DcVoltage | ComponentKind::PulseVoltage | ComponentKind::SineVoltage | ComponentKind::DcCurrent => 0.85,
        _ => 1.0,
    };
    paint_symbol(
        &p,
        rect.center(),
        zoom,
        kind,
        0.0,
        kind.default_value(),
        &colors,
        false,
        false,
        0.0,
        false,
        1.0,
    );
}

/// Computes schematic pin voltages map from live node voltages + project netlist.
pub fn resolve_pin_voltages(
    pin_to_net: &BTreeMap<String, String>,
    node_voltages: &BTreeMap<String, f64>,
) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    for (pin, net) in pin_to_net {
        if net == "GND" {
            out.insert(pin.clone(), 0.0);
        } else if let Some(&v) = node_voltages.get(net) {
            out.insert(pin.clone(), v);
        }
    }
    out
}

/// Logical category grouping for the Proteus-style Device Picker.
pub fn component_category(kind: ComponentKind) -> &'static str {
    match kind {
        ComponentKind::Resistor | ComponentKind::Capacitor | ComponentKind::Inductor => "Passives",
        ComponentKind::Diode
        | ComponentKind::Led
        | ComponentKind::BjtNpn
        | ComponentKind::MosfetN
        | ComponentKind::MosfetP => "Semiconductors",
        ComponentKind::OpAmp | ComponentKind::LogicGate | ComponentKind::Mcu => "ICs & MCUs",
        ComponentKind::DcVoltage
        | ComponentKind::PulseVoltage
        | ComponentKind::SineVoltage
        | ComponentKind::DcCurrent => "Sources",
        ComponentKind::PushButton
        | ComponentKind::Connector
        | ComponentKind::Ground
        | ComponentKind::Junction => "Power & Misc",
    }
}
