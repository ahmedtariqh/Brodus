//! Fixed, physically Z-layered 3D PCB Viewer with live mixed-signal simulation overlay.
//!
//! Fixes the critical painter-order bug where the giant 80x50mm FR-4 substrate quad
//! was centroid-sorted against 2mm component boxes and traces, swallowing parts & copper!
//! Now renders strictly in physical layer order (backface-culled board core -> solder mask
//! -> copper pours -> traces -> pads/vias -> silkscreen -> depth-sorted extruded 3D bodies
//! with metallic leads, IC pin-1 dimples, resistor color bands, glowing LED domes, and
//! clickable tactile push buttons).

use crate::theme::{Palette, SolderMask};
use brodus_core::{ComponentKind, Project};
use brodus_pcb::FilledZone;
use brodus_sim::mcu_multi::McuArch;
use eframe::egui::{self, Align2, Color32, FontId, PointerButton, Pos2, Rect, Rounding, Sense, Shape, Stroke, Vec2};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Copy, Debug)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct OrbitCamera3D {
    pub yaw: f64,
    pub pitch: f64,
    pub distance: f64,
    pub fov_scale: f64,
    pub target: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct Projected {
    pub screen: Pos2,
    pub depth: f64,
}

impl OrbitCamera3D {
    pub fn for_board(w: f64, h: f64) -> Self {
        Self {
            yaw: 0.48,
            pitch: 0.78,
            distance: (w.hypot(h) * 1.15).max(52.0),
            fov_scale: 680.0,
            target: Vec3::new(w * 0.5, h * 0.5, 0.8),
        }
    }

    pub fn set_preset_top(&mut self, w: f64, h: f64) {
        self.yaw = 0.0;
        self.pitch = 1.50;
        self.distance = (w.hypot(h) * 1.08).max(52.0);
        self.target = Vec3::new(w * 0.5, h * 0.5, 0.8);
    }

    pub fn set_preset_bottom(&mut self, w: f64, h: f64) {
        self.yaw = 0.0;
        self.pitch = -1.50;
        self.distance = (w.hypot(h) * 1.08).max(52.0);
        self.target = Vec3::new(w * 0.5, h * 0.5, 0.8);
    }

    pub fn set_preset_front(&mut self, w: f64, h: f64) {
        self.yaw = 0.0;
        self.pitch = 0.22;
        self.distance = (w.hypot(h) * 1.12).max(52.0);
        self.target = Vec3::new(w * 0.5, h * 0.5, 1.5);
    }

    /// True when the camera is looking down on the top (F.Cu) face of the PCB.
    pub fn viewing_top(&self) -> bool {
        self.pitch >= 0.0
    }

    pub fn project(&self, center: Pos2, p: Vec3) -> Option<Projected> {
        let dx = p.x - self.target.x;
        let dy = p.y - self.target.y;
        let dz = p.z - self.target.z;
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let x1 = dx * cy - dy * sy;
        let y1 = dx * sy + dy * cy;
        let y2 = y1 * cp - dz * sp;
        let z2 = y1 * sp + dz * cp + self.distance;
        if z2 <= 1.0 {
            return None;
        }
        let inv = self.fov_scale / z2;
        Some(Projected {
            screen: Pos2::new(center.x + (x1 * inv) as f32, center.y - (y2 * inv) as f32),
            depth: z2,
        })
    }
}

/// Maps a node voltage in `[0, vdd]` to a live 3D heat-map color:
/// 0V cool blue -> mid-rail teal/yellow -> Vdd bright orange-red.
pub fn voltage_to_color(v: f64, vdd: f64) -> Color32 {
    let t = (v / vdd.max(1e-3)).clamp(0.0, 1.0);
    if t <= 0.5 {
        let u = (t * 2.0) as f32;
        Color32::from_rgb(
            (48.0 + (240.0 - 48.0) * u) as u8,
            (136.0 + (225.0 - 136.0) * u) as u8,
            (255.0 + (75.0 - 255.0) * u) as u8,
        )
    } else {
        let u = ((t - 0.5) * 2.0) as f32;
        Color32::from_rgb(
            (240.0 + (255.0 - 240.0) * u) as u8,
            (225.0 + (76.0 - 225.0) * u) as u8,
            (75.0 + (50.0 - 75.0) * u) as u8,
        )
    }
}

/// Hit-tests a 2D pointer position against projected 3D push-button caps.
pub fn hit_test_3d_button(pointer: Pos2, buttons: &[(String, Pos2, f32)]) -> Option<String> {
    buttons
        .iter()
        .filter(|(_, c, r)| pointer.distance(*c) <= *r)
        .min_by(|a, b| {
            pointer
                .distance(a.1)
                .partial_cmp(&pointer.distance(b.1))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(id, _, _)| id.clone())
}

pub struct View3DOptions {
    pub solder_mask: SolderMask,
    pub show_heatmap: bool,
    pub show_pulses: bool,
    pub show_labels: bool,
    pub show_silk: bool,
    pub scope_net: String,
}

impl Default for View3DOptions {
    fn default() -> Self {
        Self {
            solder_mask: SolderMask::Green,
            show_heatmap: true,
            show_pulses: true,
            show_labels: true,
            show_silk: true,
            scope_net: "PB0_OUT".into(),
        }
    }
}

enum Prim3D {
    Quad {
        pts: Vec<Pos2>,
        fill: Color32,
        stroke: Stroke,
        depth: f64,
    },
    Line {
        a: Pos2,
        b: Pos2,
        stroke: Stroke,
        depth: f64,
    },
    Disc {
        c: Pos2,
        r: f32,
        fill: Color32,
        stroke: Stroke,
        depth: f64,
    },
}

impl Prim3D {
    fn depth(&self) -> f64 {
        match self {
            Self::Quad { depth, .. } | Self::Line { depth, .. } | Self::Disc { depth, .. } => *depth,
        }
    }
}

fn push_quad(
    prims: &mut Vec<Prim3D>,
    cam: &OrbitCamera3D,
    center: Pos2,
    corners: [Vec3; 4],
    fill: Color32,
    stroke: Stroke,
    depth_bias: f64,
) {
    let mut pts = Vec::with_capacity(4);
    let mut d_sum = 0.0;
    for c in corners {
        if let Some(p) = cam.project(center, c) {
            pts.push(p.screen);
            d_sum += p.depth;
        } else {
            return;
        }
    }
    prims.push(Prim3D::Quad {
        pts,
        fill,
        stroke,
        depth: d_sum * 0.25 + depth_bias,
    });
}

fn signed_area(pts: &[Pos2]) -> f32 {
    let mut a = 0.0_f32;
    for i in 0..pts.len() {
        let p = pts[i];
        let q = pts[(i + 1) % pts.len()];
        a += p.x * q.y - q.x * p.y;
    }
    a
}

/// Pushes an extruded box with screen-space front-face shading and no centroid overlap bug.
fn push_shaded_box(
    prims: &mut Vec<Prim3D>,
    cam: &OrbitCamera3D,
    center: Pos2,
    x0: f64,
    y0: f64,
    z0: f64,
    x1: f64,
    y1: f64,
    z1: f64,
    top_col: Color32,
    side_col: Color32,
    edge_col: Color32,
    selected: bool,
) {
    let c = [
        Vec3::new(x0, y0, z0),
        Vec3::new(x1, y0, z0),
        Vec3::new(x1, y1, z0),
        Vec3::new(x0, y1, z0),
        Vec3::new(x0, y0, z1),
        Vec3::new(x1, y0, z1),
        Vec3::new(x1, y1, z1),
        Vec3::new(x0, y1, z1),
    ];
    let stroke = if selected {
        Stroke::new(1.5_f32, Palette::ACCENT_HI)
    } else {
        Stroke::new(0.7_f32, edge_col)
    };
    let dark_side = Color32::from_rgb(
        (side_col.r() as f32 * 0.78) as u8,
        (side_col.g() as f32 * 0.78) as u8,
        (side_col.b() as f32 * 0.78) as u8,
    );
    let faces = [
        ([4, 5, 6, 7], top_col, -0.05),
        ([0, 1, 5, 4], side_col, 0.0),
        ([1, 2, 6, 5], dark_side, 0.0),
        ([2, 3, 7, 6], side_col, 0.0),
        ([3, 0, 4, 7], dark_side, 0.0),
    ];
    for (idxs, col, bias) in faces {
        push_quad(
            prims,
            cam,
            center,
            [c[idxs[0]], c[idxs[1]], c[idxs[2]], c[idxs[3]]],
            col,
            stroke,
            bias,
        );
    }
}

pub struct LiveSnapshot3D<'a> {
    pub arch: McuArch,
    pub anim_phase: f32,
    pub node_voltages: &'a BTreeMap<String, f64>,
    pub led_currents_a: &'a BTreeMap<String, f64>,
    pub button_states: &'a BTreeMap<String, bool>,
    pub gpio_dir: u8,
    pub gpio_out: u8,
    pub gpio_in: u8,
    pub uart_log: &'a str,
    pub last_error: Option<&'a str>,
    pub scope_values: &'a VecDeque<BTreeMap<String, f64>>,
}

pub fn draw_3d_viewport(
    ui: &mut egui::Ui,
    project: &Project,
    zones: &[FilledZone],
    cam: &mut OrbitCamera3D,
    opts: &mut View3DOptions,
    selected_id: Option<&str>,
    snap: &LiveSnapshot3D<'_>,
    hit_buttons: &mut Vec<(String, Pos2, f32)>,
) -> Option<String> {
    let mut toggled_button: Option<String> = None;

    let avail = ui.available_size();
    let footer_h = 84.0;
    let canvas_h = (avail.y - footer_h).max(200.0);
    let (response, raw_painter) =
        ui.allocate_painter(Vec2::new(avail.x, canvas_h), Sense::click_and_drag());
    let rect = response.rect;
    let painter = raw_painter.with_clip_rect(rect);

    // Subtle studio gradient background (Altium 3D slate vignette)
    painter.rect_filled(rect, Rounding::ZERO, Color32::from_rgb(16, 20, 27));
    painter.rect_filled(
        Rect::from_min_max(rect.left_top(), Pos2::new(rect.right(), rect.top() + rect.height() * 0.45)),
        Rounding::ZERO,
        Color32::from_rgb(20, 25, 34),
    );

    // Clickable 3D push-button precedence before orbit drag
    let mut clicked_btn = false;
    if response.clicked() {
        if let Some(ptr) = response.interact_pointer_pos() {
            if let Some(btn_id) = hit_test_3d_button(ptr, hit_buttons) {
                toggled_button = Some(btn_id);
                clicked_btn = true;
            }
        }
    }
    if !clicked_btn && response.dragged_by(PointerButton::Primary) {
        let d = response.drag_delta();
        cam.yaw += d.x as f64 * 0.009;
        cam.pitch = (cam.pitch + d.y as f64 * 0.009).clamp(-1.52, 1.52);
    }
    if response.dragged_by(PointerButton::Middle) || response.dragged_by(PointerButton::Secondary) {
        let d = response.drag_delta();
        let (sy, cy) = cam.yaw.sin_cos();
        let k = (cam.distance / cam.fov_scale) * 0.85;
        cam.target.x -= (d.x as f64 * cy - d.y as f64 * sy) * k;
        cam.target.y -= (-d.x as f64 * sy - d.y as f64 * cy) * k;
    }
    if response.hovered() {
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        if scroll.abs() > 0.1 {
            cam.distance = (cam.distance * (1.0 - scroll as f64 * 0.0016)).clamp(20.0, 420.0);
        }
    }
    if response.double_clicked() {
        *cam = OrbitCamera3D::for_board(project.width, project.height);
    }

    let center = rect.center();
    let vdd = snap.arch.vdd();
    let (mask_top, mask_bot, fr4_edge) = opts.solder_mask.colors();
    let board_top_z = 1.6;
    let viewing_top = cam.viewing_top();
    hit_buttons.clear();

    // =========================================================================
    // LAYER 1: FR-4 Substrate (ALWAYS drawn strictly BEHIND top copper & parts!)
    // =========================================================================
    let mut board_prims: Vec<Prim3D> = Vec::new();
    let bw = project.width;
    let bh = project.height;

    // Soft drop shadow plane slightly below PCB
    if viewing_top {
        push_quad(
            &mut board_prims,
            cam,
            center,
            [
                Vec3::new(-1.5, -1.5, -2.2),
                Vec3::new(bw + 2.0, -1.5, -2.2),
                Vec3::new(bw + 2.0, bh + 2.0, -2.2),
                Vec3::new(-1.5, bh + 2.0, -2.2),
            ],
            Color32::from_rgba_unmultiplied(0, 0, 0, 85),
            Stroke::NONE,
            100.0,
        );
    }

    // 4 board edges
    let side_light = fr4_edge;
    let side_dark = Color32::from_rgb(
        (fr4_edge.r() as f32 * 0.72) as u8,
        (fr4_edge.g() as f32 * 0.72) as u8,
        (fr4_edge.b() as f32 * 0.72) as u8,
    );
    let edge_st = Stroke::new(0.8_f32, Color32::from_rgb(24, 28, 34));
    let edges = [
        ([Vec3::new(0.0, 0.0, 0.0), Vec3::new(bw, 0.0, 0.0), Vec3::new(bw, 0.0, board_top_z), Vec3::new(0.0, 0.0, board_top_z)], side_light),
        ([Vec3::new(bw, 0.0, 0.0), Vec3::new(bw, bh, 0.0), Vec3::new(bw, bh, board_top_z), Vec3::new(bw, 0.0, board_top_z)], side_dark),
        ([Vec3::new(bw, bh, 0.0), Vec3::new(0.0, bh, 0.0), Vec3::new(0.0, bh, board_top_z), Vec3::new(bw, bh, board_top_z)], side_light),
        ([Vec3::new(0.0, bh, 0.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, board_top_z), Vec3::new(0.0, bh, board_top_z)], side_dark),
    ];
    for (quad, col) in edges {
        push_quad(&mut board_prims, cam, center, quad, col, edge_st, 0.0);
    }
    board_prims.sort_by(|a, b| b.depth().partial_cmp(&a.depth()).unwrap_or(std::cmp::Ordering::Equal));
    for bp in board_prims {
        if let Prim3D::Quad { pts, fill, stroke, .. } = bp {
            if signed_area(&pts).abs() > 1.0 {
                painter.add(Shape::convex_polygon(pts, fill, stroke));
            }
        }
    }

    // Active board face (top or bottom) painted directly next — guaranteed NEVER to cover copper/parts
    let face_z = if viewing_top { board_top_z } else { 0.0 };
    let face_col = if viewing_top { mask_top } else { mask_bot };
    let face_corners = [
        Vec3::new(0.0, 0.0, face_z),
        Vec3::new(bw, 0.0, face_z),
        Vec3::new(bw, bh, face_z),
        Vec3::new(0.0, bh, face_z),
    ];
    let face_pts: Option<Vec<Pos2>> = face_corners
        .iter()
        .map(|&p| cam.project(center, p).map(|pr| pr.screen))
        .collect();
    if let Some(pts) = face_pts {
        painter.add(Shape::convex_polygon(
            pts,
            face_col,
            Stroke::new(1.2_f32, fr4_edge),
        ));
    }

    // Subtle silkscreen border & corner mounting holes
    let silk_col = if opts.solder_mask == SolderMask::White {
        Color32::from_rgb(35, 42, 52)
    } else {
        Color32::from_rgba_unmultiplied(235, 238, 244, 195)
    };
    if opts.show_silk {
        let m = 1.2;
        let sb = [
            Vec3::new(m, m, face_z),
            Vec3::new(bw - m, m, face_z),
            Vec3::new(bw - m, bh - m, face_z),
            Vec3::new(m, bh - m, face_z),
        ];
        for i in 0..4 {
            if let (Some(a), Some(b)) = (cam.project(center, sb[i]), cam.project(center, sb[(i + 1) % 4])) {
                painter.line_segment([a.screen, b.screen], Stroke::new(1.0_f32, silk_col.gamma_multiply(0.5)));
            }
        }
        // Mounting holes at 4 corners
        for (hx, hy) in [(3.5, 3.5), (bw - 3.5, 3.5), (bw - 3.5, bh - 3.5), (3.5, bh - 3.5)] {
            if let Some(p) = cam.project(center, Vec3::new(hx, hy, face_z)) {
                let r = ((1.8 * cam.fov_scale) / p.depth).clamp(3.0, 12.0) as f32;
                painter.circle_filled(p.screen, r, Color32::from_rgb(200, 170, 82));
                painter.circle_filled(p.screen, r * 0.58, Color32::from_rgb(16, 20, 27));
            }
        }
    }

    // =========================================================================
    // LAYER 2: Copper Pour, Traces, Animated Pulses & Pads on active face
    // =========================================================================
    let active_layer_name = if viewing_top { "F.Cu" } else { "B.Cu" };
    let z_cu = if viewing_top { board_top_z + 0.04 } else { -0.04 };

    for z in zones {
        if z.layer != active_layer_name {
            continue;
        }
        let zcol = if opts.show_heatmap {
            let v = snap.node_voltages.get(&z.net).copied().unwrap_or(0.0);
            let vc = voltage_to_color(v, vdd);
            Color32::from_rgba_unmultiplied(vc.r(), vc.g(), vc.b(), 62)
        } else {
            Color32::from_rgba_unmultiplied(212, 168, 72, 62)
        };
        for cell in &z.cells {
            let pts: Option<Vec<Pos2>> = [
                Vec3::new(cell.x, cell.y, z_cu),
                Vec3::new(cell.x + cell.w, cell.y, z_cu),
                Vec3::new(cell.x + cell.w, cell.y + cell.h, z_cu),
                Vec3::new(cell.x, cell.y + cell.h, z_cu),
            ]
            .iter()
            .map(|&p| cam.project(center, p).map(|pr| pr.screen))
            .collect();
            if let Some(pts) = pts {
                painter.add(Shape::convex_polygon(pts, zcol, Stroke::NONE));
            }
        }
    }

    // Copper traces (active face solid, opposite face faintly ghosted)
    for tr in &project.traces {
        let on_face = tr.layer == active_layer_name;
        let v_net = snap.node_voltages.get(&tr.net).copied().unwrap_or(0.0);
        let base_col = if opts.show_heatmap && !snap.node_voltages.is_empty() {
            voltage_to_color(v_net, vdd)
        } else if tr.layer == "F.Cu" {
            Color32::from_rgb(232, 128, 92)
        } else {
            Color32::from_rgb(92, 168, 240)
        };
        let col = if on_face {
            base_col
        } else {
            Color32::from_rgba_unmultiplied(base_col.r(), base_col.g(), base_col.b(), 58)
        };
        for w in tr.points.windows(2) {
            if let (Some(a), Some(b)) = (
                cam.project(center, Vec3::new(w[0].x, w[0].y, z_cu)),
                cam.project(center, Vec3::new(w[1].x, w[1].y, z_cu)),
            ) {
                let lw = ((tr.width * cam.fov_scale) / ((a.depth + b.depth) * 0.5)).clamp(1.8, 12.0) as f32;
                painter.line_segment([a.screen, b.screen], Stroke::new(lw, col));
                if on_face && opts.show_pulses && v_net.abs() > 0.25 {
                    for k in 0..2 {
                        let u = ((snap.anim_phase + k as f32 * 0.5).fract()) as f64;
                        let px = w[0].x + (w[1].x - w[0].x) * u;
                        let py = w[0].y + (w[1].y - w[0].y) * u;
                        if let Some(pp) = cam.project(center, Vec3::new(px, py, z_cu + 0.02)) {
                            painter.circle_filled(
                                pp.screen,
                                2.8,
                                Color32::from_rgba_unmultiplied(255, 252, 200, 235),
                            );
                        }
                    }
                }
            }
        }
    }

    // Plated through-hole Vias
    for v in &project.vias {
        if let Some(p) = cam.project(center, Vec3::new(v.x, v.y, z_cu)) {
            let r = ((v.diameter * 0.5 * cam.fov_scale) / p.depth).clamp(2.5, 11.0) as f32;
            painter.circle_filled(p.screen, r, Color32::from_rgb(208, 212, 220));
            painter.circle_filled(p.screen, r * 0.48, Color32::from_rgb(16, 20, 27));
        }
    }

    // Gold/ENIG Pads + Drills on active face
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (_, pt, dia, drill) in c.pad_positions() {
            if let Some(p) = cam.project(center, Vec3::new(pt.x, pt.y, z_cu)) {
                let r = ((dia * 0.5 * cam.fov_scale) / p.depth).clamp(3.0, 14.0) as f32;
                let dr = ((drill * 0.5 * cam.fov_scale) / p.depth).clamp(1.2, 6.5) as f32;
                painter.circle_filled(p.screen, r, Palette::PAD_GOLD);
                painter.circle_filled(p.screen, dr, Color32::from_rgb(18, 22, 28));
            }
        }
    }

    // =========================================================================
    // LAYER 3: Extruded 3D Component Bodies (only depth-sorted against each other!)
    // =========================================================================
    let mut part_prims: Vec<Prim3D> = Vec::new();
    let mut probe_labels: Vec<(Pos2, String, Color32)> = Vec::new();

    if viewing_top {
        for c in &project.components {
            if c.dnp || !c.kind.is_physical() {
                continue;
            }
            let is_sel = selected_id == Some(c.id.as_str());
            let pressed = snap.button_states.get(&c.id).copied().unwrap_or(false);
            let led_ma = snap.led_currents_a.get(&c.id).copied().unwrap_or(0.0) * 1000.0;
            let led_bright = (led_ma / 15.0).clamp(0.0, 1.0) as f32;
            let z0 = board_top_z + 0.08;

            match c.kind {
                ComponentKind::Mcu => {
                    let (hw, hh, h) = (4.6, 5.4, 3.6);
                    // IC metallic gull-wing / DIP leads
                    for bit in 0..8u8 {
                        let left = bit < 4;
                        let i_side = if left { bit as f64 } else { (7 - bit) as f64 };
                        let lx0 = if left { c.bx - hw - 1.1 } else { c.bx + hw };
                        let lx1 = if left { c.bx - hw } else { c.bx + hw + 1.1 };
                        let ly = c.by + (i_side - 1.5) * 2.54;
                        push_shaded_box(
                            &mut part_prims,
                            cam,
                            center,
                            lx0,
                            ly - 0.35,
                            board_top_z,
                            lx1,
                            ly + 0.35,
                            z0 + 1.1,
                            Color32::from_rgb(205, 212, 222),
                            Color32::from_rgb(160, 168, 180),
                            Color32::from_rgb(60, 68, 78),
                            false,
                        );
                    }
                    // Matte black epoxy DIP/QFP package
                    push_shaded_box(
                        &mut part_prims,
                        cam,
                        center,
                        c.bx - hw,
                        c.by - hh,
                        z0 + 0.3,
                        c.bx + hw,
                        c.by + hh,
                        z0 + h,
                        Color32::from_rgb(44, 48, 56),
                        Color32::from_rgb(28, 32, 38),
                        Color32::from_rgb(16, 18, 22),
                        is_sel,
                    );
                    // Pin-1 dimple
                    if let Some(p1) = cam.project(center, Vec3::new(c.bx - hw + 1.5, c.by - hh + 1.5, z0 + h + 0.08)) {
                        part_prims.push(Prim3D::Disc {
                            c: p1.screen,
                            r: 2.6,
                            fill: Color32::from_rgb(170, 180, 195),
                            stroke: Stroke::NONE,
                            depth: p1.depth - 0.3,
                        });
                    }
                    // Live GPIO pin indicator dots
                    for bit in 0..8u8 {
                        let left = bit < 4;
                        let i_side = if left { bit as f64 } else { (7 - bit) as f64 };
                        let px = if left { c.bx - hw - 1.35 } else { c.bx + hw + 1.35 };
                        let py = c.by + (i_side - 1.5) * 2.54;
                        let mask = 1u8 << bit;
                        let pin_col = if (snap.gpio_dir & mask) != 0 {
                            if (snap.gpio_out & mask) != 0 {
                                Color32::from_rgb(70, 255, 115)
                            } else {
                                Color32::from_rgb(60, 115, 215)
                            }
                        } else if (snap.gpio_in & mask) != 0 {
                            Color32::from_rgb(90, 230, 250)
                        } else {
                            Color32::from_rgb(165, 170, 180)
                        };
                        if let Some(pp) = cam.project(center, Vec3::new(px, py, z0 + 1.35)) {
                            part_prims.push(Prim3D::Disc {
                                c: pp.screen,
                                r: 3.8,
                                fill: pin_col,
                                stroke: Stroke::new(0.8_f32, Color32::from_rgb(15, 20, 26)),
                                depth: pp.depth - 0.35,
                            });
                        }
                    }
                    if opts.show_labels {
                        if let Some(p) = cam.project(center, Vec3::new(c.bx, c.by, z0 + h + 1.4)) {
                            let short = snap.arch.display_name().split(' ').next().unwrap_or("MCU");
                            probe_labels.push((p.screen, format!("{} ({short})", c.id), Color32::from_rgb(140, 225, 255)));
                        }
                    }
                }
                ComponentKind::Resistor => {
                    // Axial silver leads
                    for sx in [-3.8_f64, 3.8_f64] {
                        if let (Some(a), Some(b)) = (
                            cam.project(center, Vec3::new(c.bx + sx, c.by, board_top_z)),
                            cam.project(center, Vec3::new(c.bx + sx * 0.68, c.by, z0 + 1.3)),
                        ) {
                            part_prims.push(Prim3D::Line {
                                a: a.screen,
                                b: b.screen,
                                stroke: Stroke::new(2.2_f32, Color32::from_rgb(200, 208, 218)),
                                depth: (a.depth + b.depth) * 0.5,
                            });
                        }
                    }
                    // Beige resistor body
                    push_shaded_box(
                        &mut part_prims,
                        cam,
                        center,
                        c.bx - 2.6,
                        c.by - 1.1,
                        z0 + 0.3,
                        c.bx + 2.6,
                        c.by + 1.1,
                        z0 + 2.2,
                        Color32::from_rgb(212, 184, 134),
                        Color32::from_rgb(168, 140, 96),
                        Color32::from_rgb(90, 72, 46),
                        is_sel,
                    );
                    // Color code bands
                    for (bx_off, col) in [
                        (-1.5, Color32::from_rgb(185, 42, 32)),
                        (-0.5, Color32::from_rgb(185, 42, 32)),
                        (0.5, Color32::from_rgb(120, 65, 28)),
                        (1.6, Color32::from_rgb(212, 175, 55)),
                    ] {
                        push_quad(
                            &mut part_prims,
                            cam,
                            center,
                            [
                                Vec3::new(c.bx + bx_off - 0.18, c.by - 1.12, z0 + 2.22),
                                Vec3::new(c.bx + bx_off + 0.18, c.by - 1.12, z0 + 2.22),
                                Vec3::new(c.bx + bx_off + 0.18, c.by + 1.12, z0 + 2.22),
                                Vec3::new(c.bx + bx_off - 0.18, c.by + 1.12, z0 + 2.22),
                            ],
                            col,
                            Stroke::NONE,
                            -0.12,
                        );
                    }
                    if opts.show_labels {
                        if let Some(p) = cam.project(center, Vec3::new(c.bx, c.by, z0 + 3.0)) {
                            probe_labels.push((p.screen, format!("{} {}", c.id, c.value), Color32::from_rgb(225, 215, 195)));
                        }
                    }
                }
                ComponentKind::Led => {
                    let base_top = Color32::from_rgb(
                        (135.0 + 120.0 * led_bright) as u8,
                        (28.0 + 95.0 * led_bright) as u8,
                        (28.0 + 35.0 * led_bright) as u8,
                    );
                    push_shaded_box(
                        &mut part_prims,
                        cam,
                        center,
                        c.bx - 2.1,
                        c.by - 2.1,
                        z0,
                        c.bx + 2.1,
                        c.by + 2.1,
                        z0 + 1.3,
                        base_top,
                        Color32::from_rgb(105, 28, 28),
                        Color32::from_rgb(56, 16, 16),
                        is_sel,
                    );
                    if let Some(p) = cam.project(center, Vec3::new(c.bx, c.by, z0 + 2.8)) {
                        let r = ((2.1 * cam.fov_scale) / p.depth).clamp(5.0, 22.0) as f32;
                        if led_bright > 0.04 {
                            for (mult, alpha) in [(2.6, 30.0), (1.9, 68.0), (1.35, 125.0)] {
                                part_prims.push(Prim3D::Disc {
                                    c: p.screen,
                                    r: r * mult * (0.85 + 0.35 * led_bright),
                                    fill: Color32::from_rgba_unmultiplied(
                                        255,
                                        (90.0 + 110.0 * led_bright) as u8,
                                        60,
                                        (alpha * led_bright) as u8,
                                    ),
                                    stroke: Stroke::NONE,
                                    depth: p.depth - 0.5,
                                });
                            }
                        }
                        part_prims.push(Prim3D::Disc {
                            c: p.screen,
                            r,
                            fill: base_top,
                            stroke: Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 220, 200, 160)),
                            depth: p.depth - 0.35,
                        });
                        // Specular highlight
                        part_prims.push(Prim3D::Disc {
                            c: p.screen + Vec2::new(-r * 0.28, -r * 0.28),
                            r: r * 0.28,
                            fill: Color32::from_rgba_unmultiplied(255, 255, 255, 180),
                            stroke: Stroke::NONE,
                            depth: p.depth - 0.45,
                        });
                        if opts.show_labels {
                            probe_labels.push((
                                p.screen + Vec2::new(0.0, -r - 10.0),
                                format!("{}: {:.1}mA", c.id, led_ma),
                                Color32::from_rgb(255, 195, 120),
                            ));
                        }
                    }
                }
                ComponentKind::PushButton => {
                    // Metallic housing + bezel
                    push_shaded_box(
                        &mut part_prims,
                        cam,
                        center,
                        c.bx - 3.0,
                        c.by - 3.0,
                        z0,
                        c.bx + 3.0,
                        c.by + 3.0,
                        z0 + 1.8,
                        Color32::from_rgb(165, 172, 182),
                        Color32::from_rgb(82, 88, 98),
                        Color32::from_rgb(40, 44, 52),
                        is_sel,
                    );
                    let cap_h = if pressed { 2.3 } else { 3.3 };
                    let cap_col = if pressed {
                        Color32::from_rgb(56, 214, 128)
                    } else {
                        Color32::from_rgb(222, 82, 72)
                    };
                    if let Some(p) = cam.project(center, Vec3::new(c.bx, c.by, z0 + cap_h)) {
                        let r = ((1.9 * cam.fov_scale) / p.depth).clamp(7.0, 22.0) as f32;
                        part_prims.push(Prim3D::Disc {
                            c: p.screen,
                            r,
                            fill: cap_col,
                            stroke: Stroke::new(1.2_f32, Color32::from_rgb(35, 38, 44)),
                            depth: p.depth - 0.35,
                        });
                        hit_buttons.push((c.id.clone(), p.screen, (r * 1.4).max(16.0)));
                        if opts.show_labels {
                            probe_labels.push((
                                p.screen + Vec2::new(0.0, -r - 9.0),
                                format!("{} [{}]", c.id, if pressed { "PRESSED" } else { "CLICK" }),
                                if pressed { Palette::OK } else { Color32::from_rgb(255, 208, 120) },
                            ));
                        }
                    }
                }
                ComponentKind::Capacitor => {
                    push_shaded_box(
                        &mut part_prims,
                        cam,
                        center,
                        c.bx - 2.0,
                        c.by - 2.0,
                        z0,
                        c.bx + 2.0,
                        c.by + 2.0,
                        z0 + 4.4,
                        Color32::from_rgb(198, 208, 222), // Top aluminum cap
                        Color32::from_rgb(42, 98, 178),   // Blue electrolytic sleeve
                        Color32::from_rgb(24, 58, 112),
                        is_sel,
                    );
                    if opts.show_labels {
                        if let Some(p) = cam.project(center, Vec3::new(c.bx, c.by, z0 + 5.2)) {
                            probe_labels.push((p.screen, format!("{} {}", c.id, c.value), Color32::from_rgb(175, 215, 255)));
                        }
                    }
                }
                _ => {
                    let (hw, hh, h, top_c, side_c) = match c.kind {
                        ComponentKind::OpAmp => (3.4, 2.8, 2.8, Color32::from_rgb(48, 52, 62), Color32::from_rgb(30, 34, 42)),
                        ComponentKind::MosfetN | ComponentKind::MosfetP | ComponentKind::BjtNpn => {
                            (2.8, 2.4, 3.6, Color32::from_rgb(56, 60, 70), Color32::from_rgb(34, 38, 46))
                        }
                        ComponentKind::Diode => (2.5, 1.3, 2.1, Color32::from_rgb(185, 72, 52), Color32::from_rgb(130, 46, 34)),
                        _ => (2.8, 1.6, 2.4, Color32::from_rgb(165, 152, 128), Color32::from_rgb(122, 110, 90)),
                    };
                    push_shaded_box(
                        &mut part_prims,
                        cam,
                        center,
                        c.bx - hw,
                        c.by - hh,
                        z0,
                        c.bx + hw,
                        c.by + hh,
                        z0 + h,
                        top_c,
                        side_c,
                        Color32::from_rgb(18, 22, 28),
                        is_sel,
                    );
                    if opts.show_labels {
                        if let Some(p) = cam.project(center, Vec3::new(c.bx, c.by, z0 + h + 1.0)) {
                            probe_labels.push((p.screen, c.id.clone(), Palette::TEXT));
                        }
                    }
                }
            }
        }
    }

    // Painter sort ONLY component geometry against other components
    part_prims.sort_by(|a, b| b.depth().partial_cmp(&a.depth()).unwrap_or(std::cmp::Ordering::Equal));
    for p in part_prims {
        match p {
            Prim3D::Quad { pts, fill, stroke, .. } => {
                painter.add(Shape::convex_polygon(pts, fill, stroke));
            }
            Prim3D::Line { a, b, stroke, .. } => {
                painter.line_segment([a, b], stroke);
            }
            Prim3D::Disc { c, r, fill, stroke, .. } => {
                painter.circle_filled(c, r, fill);
                if stroke.width > 0.0 {
                    painter.circle_stroke(c, r, stroke);
                }
            }
        }
    }

    // Floating 3D Probe Badges
    for (pos, label, col) in probe_labels {
        let w = (label.len() as f32 * 6.3 + 10.0).max(52.0);
        let badge = Rect::from_center_size(pos, Vec2::new(w, 15.0));
        painter.rect_filled(badge, Rounding::same(3.0), Color32::from_rgba_unmultiplied(15, 19, 26, 215));
        painter.rect_stroke(badge, Rounding::same(3.0), Stroke::new(0.8_f32, col.gamma_multiply(0.55)));
        painter.text(pos, Align2::CENTER_CENTER, label, FontId::monospace(9.5), col);
    }

    // Voltage Color-Scale Legend (bottom-left of 3D viewport)
    if opts.show_heatmap {
        let leg = Rect::from_min_size(Pos2::new(rect.left() + 12.0, rect.bottom() - 42.0), Vec2::new(150.0, 28.0));
        painter.rect_filled(leg, Rounding::same(3.0), Color32::from_rgba_unmultiplied(18, 22, 28, 220));
        painter.rect_stroke(leg, Rounding::same(3.0), Stroke::new(1.0_f32, Palette::BORDER));
        let steps = 20;
        let bar_x = leg.left() + 8.0;
        let bar_w = leg.width() - 16.0;
        let sw = bar_w / steps as f32;
        for i in 0..steps {
            let v = vdd * (i as f64 / (steps - 1) as f64);
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(bar_x + i as f32 * sw, leg.top() + 6.0), Vec2::new(sw + 0.5, 7.0)),
                Rounding::ZERO,
                voltage_to_color(v, vdd),
            );
        }
        painter.text(Pos2::new(bar_x, leg.bottom() - 3.0), Align2::LEFT_BOTTOM, "0.0V", FontId::monospace(8.5), Palette::TEXT_SEC);
        painter.text(Pos2::new(bar_x + bar_w * 0.5, leg.bottom() - 3.0), Align2::CENTER_BOTTOM, format!("{:.1}V", vdd * 0.5), FontId::monospace(8.5), Palette::TEXT_SEC);
        painter.text(Pos2::new(bar_x + bar_w, leg.bottom() - 3.0), Align2::RIGHT_BOTTOM, format!("{vdd:.1}V"), FontId::monospace(8.5), Palette::TEXT_SEC);
    }

    // Minimal viewport hint overlay (top-left)
    let side_lbl = if viewing_top { "TOP (F.Cu)" } else { "BOTTOM (B.Cu)" };
    painter.text(
        rect.left_top() + Vec2::new(12.0, 9.0),
        Align2::LEFT_TOP,
        format!("{side_lbl}  ·  Left-drag: Orbit  ·  Right-drag: Pan  ·  Scroll: Zoom  ·  Click 3D Buttons  ·  Dbl-click: Fit"),
        FontId::monospace(10.0),
        Palette::TEXT_MUTED,
    );

    // Docked Live Mini-Oscilloscope + UART Console footer
    ui.painter().line_segment(
        [Pos2::new(rect.left(), rect.bottom()), Pos2::new(rect.right(), rect.bottom())],
        Stroke::new(1.0_f32, Palette::BORDER),
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        // Gridded live oscilloscope
        let (scope_resp, sp) = ui.allocate_painter(Vec2::new(320.0, 70.0), Sense::hover());
        let sr = scope_resp.rect;
        sp.rect_filled(sr, Rounding::same(3.0), Color32::from_rgb(12, 16, 21));
        sp.rect_stroke(sr, Rounding::same(3.0), Stroke::new(1.0_f32, Palette::BORDER));
        // Graticule grid
        let gc = Color32::from_rgb(28, 38, 48);
        for gx in 1..8 {
            let x = sr.left() + sr.width() * gx as f32 / 8.0;
            sp.line_segment([Pos2::new(x, sr.top()), Pos2::new(x, sr.bottom())], Stroke::new(0.8_f32, gc));
        }
        for gy in 1..4 {
            let y = sr.top() + sr.height() * gy as f32 / 4.0;
            sp.line_segment([Pos2::new(sr.left(), y), Pos2::new(sr.right(), y)], Stroke::new(0.8_f32, gc));
        }

        let avail_nets: Vec<String> = snap.node_voltages.keys().filter(|k| *k != "GND").cloned().collect();
        if !avail_nets.contains(&opts.scope_net) {
            if let Some(first) = avail_nets.first() {
                opts.scope_net = first.clone();
            }
        }
        let probe_net = opts.scope_net.as_str();
        if snap.scope_values.len() >= 2 {
            let n = snap.scope_values.len();
            let mut pts = Vec::with_capacity(n);
            for (i, sample) in snap.scope_values.iter().enumerate() {
                let v = sample.get(probe_net).copied().unwrap_or(0.0);
                let x = sr.left() + 4.0 + (i as f32 / (n - 1) as f32) * (sr.width() - 8.0);
                let y = sr.bottom() - 6.0 - ((v / vdd.max(1.0)).clamp(0.0, 1.0) as f32) * (sr.height() - 18.0);
                pts.push(Pos2::new(x, y));
            }
            for w in pts.windows(2) {
                sp.line_segment([w[0], w[1]], Stroke::new(1.7_f32, Palette::OK));
            }
        }
        let live_v = snap.node_voltages.get(probe_net).copied().unwrap_or(0.0);
        sp.text(
            sr.left_top() + Vec2::new(6.0, 4.0),
            Align2::LEFT_TOP,
            format!("CH1 {probe_net}: {live_v:.2} V"),
            FontId::monospace(9.5),
            Palette::OK,
        );

        ui.separator();
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.strong("Scope Probe:");
                egui::ComboBox::from_id_salt("pcb3d_scope_net")
                    .selected_text(&opts.scope_net)
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for n in &avail_nets {
                            ui.selectable_value(&mut opts.scope_net, n.clone(), n);
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.small("UART TX:");
                let tail: String = snap
                    .uart_log
                    .lines()
                    .rev()
                    .take(2)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("  |  ");
                ui.monospace(if tail.is_empty() { "(waiting for TX...)" } else { &tail });
            });
            if let Some(err) = snap.last_error {
                ui.colored_label(Palette::ERR, err);
            }
        });
    });

    toggled_button
}
