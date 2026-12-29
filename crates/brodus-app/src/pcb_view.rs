//! Altium Designer-class 2D PCB Editor:
//! - Layer stack tab bar at bottom (`F.Cu`, `In1.Cu`, `In2.Cu`, `B.Cu`, `Silk`, `Keepout`)
//! - Single-layer mode (`Shift+S`)
//! - Interactive push-and-shove trace routing using `brodus_pcb::shove_route_segment`
//! - Interactive via placement, keepout & copper pour zones with thermal reliefs
//! - Realistic PTH/SMD pads, silkscreen outlines, pin-1 indicators, net labels inside pads
//! - DRC violation markers directly on canvas with hover tooltips
//! - Zoom-to-cursor, right/middle-drag pan, snap grid, and context menus

use crate::theme::{layer_color, layer_display_name, Palette};
use brodus_core::{CheckFinding, ComponentKind, KeepoutZone, Point, Project, Via};
use brodus_pcb::{shove_route_segment, FilledZone, RatsnestAirwire, ShoveRequest, ShoveStyle};
use eframe::egui::{self, Align2, Color32, FontId, PointerButton, Pos2, Rect, Rounding, Sense, Stroke, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PcbTool {
    Select,
    Route,
    Via,
    Keepout,
}

#[derive(Debug, Clone, Copy)]
pub struct PcbViewport {
    pub pan: Vec2,
    pub zoom: f32,
}

impl Default for PcbViewport {
    fn default() -> Self {
        Self {
            pan: Vec2::new(60.0, 48.0),
            zoom: 8.5,
        }
    }
}

impl PcbViewport {
    pub fn fit_board(&mut self, rect: Rect, board_w: f64, board_h: f64) {
        let pad = 64.0;
        let zx = ((rect.width() - pad * 2.0) / board_w.max(1.0) as f32).max(1.5);
        let zy = ((rect.height() - pad * 2.0) / board_h.max(1.0) as f32).max(1.5);
        self.zoom = zx.min(zy).clamp(1.5, 42.0);
        let bw = board_w as f32 * self.zoom;
        let bh = board_h as f32 * self.zoom;
        self.pan = Vec2::new((rect.width() - bw) * 0.5, (rect.height() - bh) * 0.5);
    }
}

pub struct PcbEditorState {
    pub view: PcbViewport,
    pub tool: PcbTool,
    pub active_layer: String,
    pub single_layer_mode: bool,
    pub visible_layers: Vec<(String, bool)>,
    pub show_ratsnest: bool,
    pub show_silk: bool,
    pub show_keepouts: bool,
    pub show_drc_markers: bool,
    pub grid_mm: f64,
    pub route_width_mm: f64,
    pub route_style: ShoveStyle,
    pub route_start: Option<(Point, String)>,
    pub keepout_start: Option<Point>,
    pub cursor_mm: Option<Point>,
    pub highlighted_net: Option<String>,
    pub selected_trace: Option<usize>,
    pub pending_fit: bool,
}

impl Default for PcbEditorState {
    fn default() -> Self {
        Self {
            view: PcbViewport::default(),
            tool: PcbTool::Select,
            active_layer: "F.Cu".into(),
            single_layer_mode: false,
            visible_layers: vec![
                ("F.Cu".into(), true),
                ("In1.Cu".into(), true),
                ("In2.Cu".into(), true),
                ("B.Cu".into(), true),
            ],
            show_ratsnest: true,
            show_silk: true,
            show_keepouts: true,
            show_drc_markers: true,
            grid_mm: 1.0,
            route_width_mm: 0.4,
            route_style: ShoveStyle::Chamfer45,
            route_start: None,
            keepout_start: None,
            cursor_mm: None,
            highlighted_net: None,
            selected_trace: None,
            pending_fit: true,
        }
    }
}

impl PcbEditorState {
    pub fn sync_layers(&mut self, project_layers: &[String]) {
        let mut next = Vec::new();
        for l in project_layers {
            let vis = self
                .visible_layers
                .iter()
                .find(|(n, _)| n == l)
                .map(|(_, v)| *v)
                .unwrap_or(true);
            next.push((l.clone(), vis));
        }
        self.visible_layers = next;
        if !project_layers.iter().any(|l| l == &self.active_layer) {
            if let Some(first) = project_layers.first() {
                self.active_layer = first.clone();
            }
        }
    }

    pub fn is_layer_visible(&self, layer: &str) -> bool {
        if self.single_layer_mode {
            return layer == self.active_layer;
        }
        self.visible_layers
            .iter()
            .find(|(n, _)| n == layer)
            .map(|(_, v)| *v)
            .unwrap_or(true)
    }

    pub fn set_layer_visible(&mut self, layer: &str, visible: bool) {
        if let Some((_, v)) = self.visible_layers.iter_mut().find(|(n, _)| n == layer) {
            *v = visible;
        }
    }

    pub fn snap(&self, p: Point) -> Point {
        let g = self.grid_mm.max(0.05);
        Point::new((p.x / g).round() * g, (p.y / g).round() * g)
    }

    pub fn center_on(&mut self, rect: Rect, x: f64, y: f64) {
        self.view.pan = Vec2::new(
            rect.width() * 0.5 - x as f32 * self.view.zoom,
            rect.height() * 0.5 - y as f32 * self.view.zoom,
        );
    }
}

pub struct PcbDrawOutcome {
    pub project_mutated: bool,
    pub push_undo: Option<Project>,
    pub selected_component: Option<Option<String>>,
    pub status_msg: Option<String>,
    pub cross_probe_to_sch: bool,
    pub want_autoroute: bool,
}

fn layer_alpha(state: &PcbEditorState, layer: &str) -> u8 {
    if state.single_layer_mode {
        if layer == state.active_layer {
            255
        } else {
            42
        }
    } else if layer == state.active_layer {
        255
    } else {
        165
    }
}

fn nearest_pad(
    project: &Project,
    netlist: &brodus_core::Netlist,
    pt: Point,
    max_dist_mm: f64,
) -> Option<(Point, String, String)> {
    let mut best: Option<(f64, Point, String, String)> = None;
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (pin, p, dia, _) in c.pad_positions() {
            let d = p.dist(pt);
            if d <= max_dist_mm.max(dia * 0.75) {
                let key = format!("{}:{pin}", c.id);
                let net = netlist.pin_to_net.get(&key).cloned().unwrap_or_else(|| "NET1".into());
                if best.as_ref().map(|b| d < b.0).unwrap_or(true) {
                    best = Some((d, p, net, key));
                }
            }
        }
    }
    best.map(|(_, p, net, key)| (p, net, key))
}

fn drc_point_from_message(project: &Project, msg: &str) -> Option<Point> {
    // Best-effort extraction: locate component ID mentioned in finding message
    for c in &project.components {
        if c.kind.is_physical() && msg.contains(&c.id) {
            return Some(Point::new(c.bx, c.by));
        }
    }
    // Or `(x, y)` coordinates if present
    if let Some(idx) = msg.find('(') {
        let rest = &msg[idx + 1..];
        if let Some(end) = rest.find(')') {
            let parts: Vec<&str> = rest[..end].split(',').collect();
            if parts.len() == 2 {
                if let (Ok(x), Ok(y)) = (parts[0].trim().parse::<f64>(), parts[1].trim().parse::<f64>()) {
                    return Some(Point::new(x, y));
                }
            }
        }
    }
    None
}

pub fn draw_pcb_workspace(
    ui: &mut egui::Ui,
    project: &mut Project,
    state: &mut PcbEditorState,
    selected_id: &mut Option<String>,
    ratsnest: &[RatsnestAirwire],
    zones: &[FilledZone],
    drc: &[CheckFinding],
    drag_snapshot: &mut Option<Project>,
) -> PcbDrawOutcome {
    state.sync_layers(&project.layers);
    let mut outcome = PcbDrawOutcome {
        project_mutated: false,
        push_undo: None,
        selected_component: None,
        status_msg: None,
        cross_probe_to_sch: false,
        want_autoroute: false,
    };

    let avail = ui.available_size();
    let tab_bar_h = 30.0;
    let canvas_h = (avail.y - tab_bar_h).max(160.0);

    let (response, raw_painter) =
        ui.allocate_painter(Vec2::new(avail.x, canvas_h), Sense::click_and_drag());
    let rect = response.rect;
    let painter = raw_painter.with_clip_rect(rect);

    if state.pending_fit {
        state.view.fit_board(rect, project.width, project.height);
        state.pending_fit = false;
    }

    // Background (Altium PCB workspace deep matte graphite)
    painter.rect_filled(rect, Rounding::ZERO, Color32::from_rgb(18, 21, 26));

    // Zoom-to-cursor
    if response.hovered() {
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        if scroll.abs() > 0.1 {
            let old_z = state.view.zoom;
            let new_z = (old_z * (1.0 + scroll * 0.0016)).clamp(1.5, 48.0);
            if let Some(hp) = response.hover_pos() {
                let local = hp - rect.left_top();
                let world = (local - state.view.pan) / old_z;
                state.view.pan = local - world * new_z;
            }
            state.view.zoom = new_z;
        }
    }
    // Pan with Middle or Right drag
    if response.dragged_by(PointerButton::Middle) || response.dragged_by(PointerButton::Secondary) {
        state.view.pan += response.drag_delta();
    }

    let scale = state.view.zoom;
    let origin = rect.left_top() + state.view.pan;
    let to_screen = |x: f64, y: f64| -> Pos2 { origin + Vec2::new(x as f32 * scale, y as f32 * scale) };
    let to_world_raw = |p: Pos2| -> Point {
        Point::new(((p.x - origin.x) / scale) as f64, ((p.y - origin.y) / scale) as f64)
    };

    if let Some(hp) = response.hover_pos() {
        state.cursor_mm = Some(state.snap(to_world_raw(hp)));
    }

    // World dot grid (Altium millimeter snap grid)
    let step_px = (state.grid_mm as f32 * scale).max(1.0);
    let draw_step = if step_px < 10.0 {
        state.grid_mm * (10.0 / step_px).ceil() as f64
    } else {
        state.grid_mm
    };
    let grid_min = to_world_raw(rect.left_top());
    let grid_max = to_world_raw(rect.right_bottom());
    let gx0 = (grid_min.x / draw_step).floor() as i64;
    let gx1 = (grid_max.x / draw_step).ceil() as i64;
    let gy0 = (grid_min.y / draw_step).floor() as i64;
    let gy1 = (grid_max.y / draw_step).ceil() as i64;
    if (gx1 - gx0) * (gy1 - gy0) < 9000 {
        let dot_col = Color32::from_rgb(44, 52, 64);
        for gx in gx0..=gx1 {
            for gy in gy0..=gy1 {
                let sp = to_screen(gx as f64 * draw_step, gy as f64 * draw_step);
                if (gx % 5 == 0) && (gy % 5 == 0) {
                    painter.circle_filled(sp, 1.35, Color32::from_rgb(66, 78, 96));
                } else {
                    painter.circle_filled(sp, 0.9, dot_col);
                }
            }
        }
    }

    // Compute netlist once for pad nets & routing
    let netlist = project.build_netlist();

    // Board outline & FR-4 substrate fill
    let board_rect = Rect::from_min_max(to_screen(0.0, 0.0), to_screen(project.width, project.height));
    painter.rect_filled(board_rect, Rounding::same(2.0), Color32::from_rgb(20, 44, 34));
    painter.rect_stroke(board_rect, Rounding::same(2.0), Stroke::new(1.8_f32, Color32::from_rgb(235, 200, 82)));

    // Dimension callouts outside board outline (Altium Mechanical style)
    let dim_col = Palette::TEXT_MUTED;
    let dim_st = Stroke::new(1.0_f32, dim_col);
    let dy_top = board_rect.top() - 14.0;
    painter.line_segment([Pos2::new(board_rect.left(), dy_top), Pos2::new(board_rect.right(), dy_top)], dim_st);
    painter.line_segment([Pos2::new(board_rect.left(), board_rect.top() - 4.0), Pos2::new(board_rect.left(), dy_top - 4.0)], dim_st);
    painter.line_segment([Pos2::new(board_rect.right(), board_rect.top() - 4.0), Pos2::new(board_rect.right(), dy_top - 4.0)], dim_st);
    painter.text(
        Pos2::new(board_rect.center().x, dy_top - 3.0),
        Align2::CENTER_BOTTOM,
        format!("{:.1} mm", project.width),
        FontId::monospace(10.0),
        Palette::TEXT_SEC,
    );
    let dx_left = board_rect.left() - 14.0;
    painter.line_segment([Pos2::new(dx_left, board_rect.top()), Pos2::new(dx_left, board_rect.bottom())], dim_st);
    painter.line_segment([Pos2::new(board_rect.left() - 4.0, board_rect.top()), Pos2::new(dx_left - 4.0, board_rect.top())], dim_st);
    painter.line_segment([Pos2::new(board_rect.left() - 4.0, board_rect.bottom()), Pos2::new(dx_left - 4.0, board_rect.bottom())], dim_st);
    painter.text(
        Pos2::new(dx_left - 4.0, board_rect.center().y),
        Align2::RIGHT_CENTER,
        format!("{:.1} mm", project.height),
        FontId::monospace(10.0),
        Palette::TEXT_SEC,
    );

    // Subtle origin crosshair (0,0)
    let orig = to_screen(0.0, 0.0);
    painter.line_segment([orig + Vec2::new(-8.0, 0.0), orig + Vec2::new(8.0, 0.0)], Stroke::new(1.0_f32, Palette::WARN));
    painter.line_segment([orig + Vec2::new(0.0, -8.0), orig + Vec2::new(0.0, 8.0)], Stroke::new(1.0_f32, Palette::WARN));

    // Handle interactions
    if let Some(pointer) = response.interact_pointer_pos() {
        let raw_pt = to_world_raw(pointer);
        let snapped = state.snap(raw_pt);

        match state.tool {
            PcbTool::Select => {
                if response.clicked() || response.drag_started_by(PointerButton::Primary) {
                    let hit = project.components.iter().find(|c| {
                        c.kind.is_physical() && to_screen(c.bx, c.by).distance(pointer) <= (4.8 * scale).max(20.0)
                    });
                    if let Some(c) = hit {
                        *selected_id = Some(c.id.clone());
                        state.selected_trace = None;
                        outcome.selected_component = Some(Some(c.id.clone()));
                        if response.drag_started_by(PointerButton::Primary) {
                            *drag_snapshot = Some(project.clone());
                        }
                    } else if response.clicked() {
                        // Try selecting a trace segment
                        let mut hit_tr = None;
                        for (ti, tr) in project.traces.iter().enumerate() {
                            if !state.is_layer_visible(&tr.layer) {
                                continue;
                            }
                            for w in tr.points.windows(2) {
                                let a = to_screen(w[0].x, w[0].y);
                                let b = to_screen(w[1].x, w[1].y);
                                let ab = b - a;
                                let len2 = ab.length_sq().max(1.0);
                                let t = ((pointer - a).dot(ab) / len2).clamp(0.0, 1.0);
                                let proj = a + ab * t;
                                if proj.distance(pointer) <= (tr.width as f32 * scale * 0.5).max(5.0) {
                                    hit_tr = Some((ti, tr.net.clone()));
                                    break;
                                }
                            }
                            if hit_tr.is_some() {
                                break;
                            }
                        }
                        if let Some((ti, net)) = hit_tr {
                            state.selected_trace = Some(ti);
                            state.highlighted_net = Some(net.clone());
                            *selected_id = None;
                            outcome.status_msg = Some(format!("Selected trace #{ti} (net {net})"));
                        } else {
                            *selected_id = None;
                            state.selected_trace = None;
                            state.highlighted_net = None;
                            outcome.selected_component = Some(None);
                        }
                    }
                }
                if response.dragged_by(PointerButton::Primary) {
                    if let Some(sel) = selected_id.as_ref() {
                        let delta = response.drag_delta() / scale;
                        let bw = project.width;
                        let bh = project.height;
                        if let Some(c) = project.components.iter_mut().find(|c| &c.id == sel) {
                            c.bx = (c.bx + delta.x as f64).clamp(2.0, bw - 2.0);
                            c.by = (c.by + delta.y as f64).clamp(2.0, bh - 2.0);
                        }
                    }
                }
                if response.drag_stopped_by(PointerButton::Primary) {
                    if let Some(snap) = drag_snapshot.take() {
                        if let Some(sel) = selected_id.as_ref() {
                            if let Some(c) = project.components.iter_mut().find(|c| &c.id == sel) {
                                let sp = state.snap(Point::new(c.bx, c.by));
                                c.bx = sp.x.clamp(2.0, project.width - 2.0);
                                c.by = sp.y.clamp(2.0, project.height - 2.0);
                            }
                        }
                        outcome.push_undo = Some(snap);
                        outcome.project_mutated = true;
                    }
                }
            }
            PcbTool::Route if response.clicked() => {
                let pad_hit = nearest_pad(project, &netlist, raw_pt, 2.2);
                let target_pt = pad_hit.as_ref().map(|(p, _, _)| *p).unwrap_or(snapped);
                if let Some((start_pt, net)) = state.route_start.take() {
                    if start_pt.dist(target_pt) > 0.1 {
                        let snapshot = project.clone();
                        let rep = shove_route_segment(
                            project,
                            &ShoveRequest {
                                net: net.clone(),
                                layer: state.active_layer.clone(),
                                width: state.route_width_mm,
                                start: start_pt,
                                end: target_pt,
                                style: state.route_style,
                                max_displacement_mm: Some(6.0),
                                max_cascade_depth: 2,
                            },
                        );
                        if rep.applied {
                            outcome.push_undo = Some(snapshot);
                            outcome.project_mutated = true;
                            outcome.status_msg = Some(format!(
                                "Routed {net} on {} (shoved {} trace(s), max {:.2} mm)",
                                state.active_layer, rep.shoved_trace_count, rep.max_displacement_mm
                            ));
                            // Continue chaining unless user snapped onto a destination pad
                            if pad_hit.is_none() {
                                state.route_start = Some((target_pt, net));
                            }
                        } else {
                            outcome.status_msg = Some(format!(
                                "Route blocked: {:?}",
                                rep.blocked_reason
                            ));
                            state.route_start = Some((start_pt, net));
                        }
                    }
                } else {
                    let net = pad_hit
                        .map(|(_, n, _)| n)
                        .or_else(|| state.highlighted_net.clone())
                        .unwrap_or_else(|| "NET1".into());
                    state.highlighted_net = Some(net.clone());
                    state.route_start = Some((target_pt, net.clone()));
                    outcome.status_msg = Some(format!(
                        "Routing {net} on {} — click endpoint (Esc to cancel)",
                        state.active_layer
                    ));
                }
            }
            PcbTool::Via if response.clicked() => {
                let net = state
                    .highlighted_net
                    .clone()
                    .or_else(|| nearest_pad(project, &netlist, raw_pt, 3.0).map(|(_, n, _)| n))
                    .unwrap_or_else(|| "GND".into());
                outcome.push_undo = Some(project.clone());
                project.vias.push(Via {
                    net: net.clone(),
                    x: snapped.x.clamp(1.0, project.width - 1.0),
                    y: snapped.y.clamp(1.0, project.height - 1.0),
                    diameter: 0.9,
                    drill: 0.45,
                });
                outcome.project_mutated = true;
                outcome.status_msg = Some(format!("Placed via ({net}) at {:.2}, {:.2} mm", snapped.x, snapped.y));
            }
            PcbTool::Keepout if response.clicked() => {
                if let Some(p0) = state.keepout_start.take() {
                    let x = p0.x.min(snapped.x);
                    let y = p0.y.min(snapped.y);
                    let w = (p0.x - snapped.x).abs();
                    let h = (p0.y - snapped.y).abs();
                    if w >= 0.5 && h >= 0.5 {
                        outcome.push_undo = Some(project.clone());
                        project.rules.keepouts.push(KeepoutZone {
                            x,
                            y,
                            width: w,
                            height: h,
                            layer: if state.single_layer_mode {
                                Some(state.active_layer.clone())
                            } else {
                                None
                            },
                        });
                        outcome.project_mutated = true;
                        outcome.status_msg = Some(format!("Added keepout ({w:.1}x{h:.1} mm)"));
                    }
                } else {
                    state.keepout_start = Some(snapped);
                    outcome.status_msg = Some("Keepout — click opposite corner".into());
                }
            }
            _ => {}
        }
    }

    // Keepout zones
    if state.show_keepouts {
        for z in &project.rules.keepouts {
            let kr = Rect::from_min_max(to_screen(z.x, z.y), to_screen(z.x + z.width, z.y + z.height));
            painter.rect_filled(kr, Rounding::ZERO, Color32::from_rgba_unmultiplied(217, 119, 182, 36));
            painter.rect_stroke(kr, Rounding::ZERO, Stroke::new(1.2_f32, Palette::KEEPOUT));
            painter.line_segment([kr.left_top(), kr.right_bottom()], Stroke::new(0.8_f32, Palette::KEEPOUT.gamma_multiply(0.5)));
            painter.line_segment([kr.right_top(), kr.left_bottom()], Stroke::new(0.8_f32, Palette::KEEPOUT.gamma_multiply(0.5)));
        }
    }

    // Draw inactive layers first, then active layer on top (Altium painter order!)
    let mut ordered_layers: Vec<String> = project
        .layers
        .iter()
        .filter(|l| l.as_str() != state.active_layer)
        .cloned()
        .collect();
    ordered_layers.push(state.active_layer.clone());

    for layer in &ordered_layers {
        if !state.is_layer_visible(layer) {
            continue;
        }
        let base_col = layer_color(layer);
        let alpha = layer_alpha(state, layer);

        // Filled copper pour zones on this layer
        for z in zones {
            if &z.layer != layer {
                continue;
            }
            let zfill = Color32::from_rgba_unmultiplied(
                base_col.r(),
                base_col.g(),
                base_col.b(),
                ((alpha as f32) * 0.25) as u8,
            );
            for cell in &z.cells {
                let r = Rect::from_min_max(
                    to_screen(cell.x, cell.y),
                    to_screen(cell.x + cell.w, cell.y + cell.h),
                );
                painter.rect_filled(r, Rounding::ZERO, zfill);
            }
            // Thermal relief spokes
            for &(p1, p2, w_mm) in &z.thermals {
                let st = Stroke::new((w_mm as f32 * scale).max(1.0), zfill);
                painter.line_segment([to_screen(p1.x, p1.y), to_screen(p2.x, p2.y)], st);
            }
        }

        // Copper traces on this layer
        for (ti, tr) in project.traces.iter().enumerate() {
            if &tr.layer != layer {
                continue;
            }
            let is_hi = state.selected_trace == Some(ti)
                || state.highlighted_net.as_deref() == Some(tr.net.as_str());
            let col = if is_hi {
                Color32::from_rgb(255, 224, 120)
            } else {
                Color32::from_rgba_unmultiplied(base_col.r(), base_col.g(), base_col.b(), alpha)
            };
            let w_px = (tr.width as f32 * scale).max(1.8);
            let stroke = Stroke::new(w_px, col);
            for seg in tr.points.windows(2) {
                let a = to_screen(seg[0].x, seg[0].y);
                let b = to_screen(seg[1].x, seg[1].y);
                painter.line_segment([a, b], stroke);
                painter.circle_filled(a, w_px * 0.5, col);
                painter.circle_filled(b, w_px * 0.5, col);
                if scale > 10.0 && a.distance(b) > 48.0 {
                    let mid = Pos2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
                    painter.text(mid, Align2::CENTER_CENTER, &tr.net, FontId::monospace(8.5), Color32::from_rgb(16, 20, 26));
                }
            }
        }
    }

    // Live interactive route preview (45° chamfer or orthogonal)
    if state.tool == PcbTool::Route {
        if let (Some((start, net)), Some(cur)) = (&state.route_start, state.cursor_mm) {
            let p0 = to_screen(start.x, start.y);
            let p1 = to_screen(cur.x, cur.y);
            let mid_pt = match state.route_style {
                ShoveStyle::Orthogonal => to_screen(cur.x, start.y),
                ShoveStyle::Chamfer45 => {
                    let dx = cur.x - start.x;
                    let dy = cur.y - start.y;
                    let diag = dx.abs().min(dy.abs());
                    if dx.abs() > dy.abs() {
                        to_screen(cur.x - dx.signum() * diag, start.y)
                    } else {
                        to_screen(start.x, cur.y - dy.signum() * diag)
                    }
                }
            };
            let prev_col = layer_color(&state.active_layer);
            let st = Stroke::new((state.route_width_mm as f32 * scale).max(2.0), prev_col);
            painter.line_segment([p0, mid_pt], st);
            painter.line_segment([mid_pt, p1], st);
            painter.circle_stroke(p1, 5.0, Stroke::new(1.5_f32, Palette::WARN));
            painter.text(
                p1 + Vec2::new(10.0, -10.0),
                Align2::LEFT_BOTTOM,
                format!("{net} · {:.2} mm", start.dist(cur)),
                FontId::monospace(9.5),
                Palette::WARN,
            );
        }
    }

    // Live keepout preview rectangle
    if state.tool == PcbTool::Keepout {
        if let (Some(p0), Some(cur)) = (state.keepout_start, state.cursor_mm) {
            let r = Rect::from_two_pos(to_screen(p0.x, p0.y), to_screen(cur.x, cur.y));
            painter.rect_filled(r, Rounding::ZERO, Color32::from_rgba_unmultiplied(217, 119, 182, 55));
            painter.rect_stroke(r, Rounding::ZERO, Stroke::new(1.4_f32, Palette::KEEPOUT));
        }
    }

    // Vias (plated ring + drill)
    for v in &project.vias {
        let p = to_screen(v.x, v.y);
        let hi = state.highlighted_net.as_deref() == Some(v.net.as_str());
        let outer_r = (v.diameter as f32 * 0.5 * scale).max(4.0);
        let drill_r = (v.drill as f32 * 0.5 * scale).max(1.8);
        painter.circle_filled(p, outer_r, if hi { Color32::from_rgb(255, 224, 120) } else { Color32::from_rgb(206, 212, 220) });
        painter.circle_filled(p, drill_r, Color32::from_rgb(16, 20, 24));
    }

    // Footprints: courtyard + silkscreen + pin-1 chamfer/marker + pads
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        let pads = c.pad_positions();
        let is_sel = selected_id.as_deref() == Some(c.id.as_str());

        if state.show_silk || is_sel {
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
            for (_, pt, dia, _) in &pads {
                min_x = min_x.min(pt.x - dia * 0.65);
                min_y = min_y.min(pt.y - dia * 0.65);
                max_x = max_x.max(pt.x + dia * 0.65);
                max_y = max_y.max(pt.y + dia * 0.65);
            }
            if min_x.is_finite() {
                let silk_r = Rect::from_min_max(to_screen(min_x - 0.5, min_y - 0.5), to_screen(max_x + 0.5, max_y + 0.5));
                if is_sel {
                    painter.rect_filled(silk_r.expand(2.5), Rounding::same(2.0), Color32::from_rgba_unmultiplied(96, 165, 250, 38));
                }
                painter.rect_stroke(
                    silk_r,
                    Rounding::same(1.5),
                    Stroke::new(
                        if is_sel { 1.8_f32 } else { 1.1_f32 },
                        if is_sel { Palette::ACCENT_HI } else { Palette::SILK.gamma_multiply(0.75) },
                    ),
                );
                // IC pin-1 dot on silkscreen
                if c.kind == ComponentKind::Mcu {
                    painter.circle_filled(silk_r.left_top() + Vec2::new(5.0, 5.0), 2.5, Palette::SILK);
                }
                let center = to_screen(c.bx, c.by);
                painter.text(
                    Pos2::new(center.x, silk_r.top() - 3.0),
                    Align2::CENTER_BOTTOM,
                    &c.id,
                    FontId::monospace((10.0 * (scale / 9.0).clamp(0.8, 1.35)).max(8.5)),
                    if is_sel { Color32::from_rgb(255, 224, 120) } else { Palette::SILK },
                );
                if scale >= 8.0 {
                    painter.text(
                        Pos2::new(center.x, silk_r.bottom() + 2.0),
                        Align2::CENTER_TOP,
                        &c.value,
                        FontId::monospace(8.5),
                        Palette::TEXT_SEC,
                    );
                }
            }
        }

        for (pin, pt, dia, drill) in pads {
            let p = to_screen(pt.x, pt.y);
            let net = netlist.pin_to_net.get(&format!("{}:{pin}", c.id)).map(String::as_str).unwrap_or("");
            let hi = !net.is_empty() && state.highlighted_net.as_deref() == Some(net);
            let pad_col = if hi {
                Color32::from_rgb(255, 232, 140)
            } else {
                Palette::PAD_GOLD
            };
            let pr = (dia as f32 * 0.5 * scale).max(4.5);
            let dr = (drill as f32 * 0.5 * scale).max(1.8);
            if pin == 1 {
                // Classic rounded-square Pin 1 pad indicator
                painter.rect_filled(Rect::from_center_size(p, Vec2::splat(pr * 2.0)), Rounding::same(2.0), pad_col);
            } else {
                painter.circle_filled(p, pr, pad_col);
            }
            painter.circle_filled(p, dr, Color32::from_rgb(16, 20, 24));
            if scale >= 12.0 && !net.is_empty() {
                painter.text(p + Vec2::new(0.0, -pr - 2.0), Align2::CENTER_BOTTOM, net, FontId::monospace(7.5), Color32::from_rgb(220, 235, 255));
            }
        }
    }

    // Ratsnest airwires
    if state.show_ratsnest {
        for aw in ratsnest {
            let hi = state.highlighted_net.as_deref() == Some(aw.net.as_str());
            let st = Stroke::new(
                if hi { 1.6_f32 } else { 1.0_f32 },
                if hi { Palette::WARN } else { Palette::RATSNEST.gamma_multiply(0.7) },
            );
            let a = to_screen(aw.from.x, aw.from.y);
            let b = to_screen(aw.to.x, aw.to.y);
            painter.line_segment([a, b], st);
        }
    }

    // DRC violation markers on canvas
    if state.show_drc_markers {
        for f in drc {
            if let Some(pt) = drc_point_from_message(project, &f.message) {
                let p = to_screen(pt.x, pt.y);
                let col = if f.severity == "error" { Palette::ERR } else { Palette::WARN };
                let r = 9.0;
                painter.circle_stroke(p, r, Stroke::new(1.8_f32, col));
                painter.line_segment([p + Vec2::new(-5.5, -5.5), p + Vec2::new(5.5, 5.5)], Stroke::new(1.5_f32, col));
                painter.line_segment([p + Vec2::new(5.5, -5.5), p + Vec2::new(-5.5, 5.5)], Stroke::new(1.5_f32, col));
            }
        }
    }

    // Right-click context menu on PCB canvas
    response.context_menu(|ui| {
        if ui.button("Select Tool (Esc)").clicked() {
            state.tool = PcbTool::Select;
            state.route_start = None;
            ui.close_menu();
        }
        if ui.button("Interactive Route / Push-Shove (T)").clicked() {
            state.tool = PcbTool::Route;
            ui.close_menu();
        }
        if ui.button("Place Via (V)").clicked() {
            state.tool = PcbTool::Via;
            ui.close_menu();
        }
        if ui.button("Place Keepout Zone").clicked() {
            state.tool = PcbTool::Keepout;
            ui.close_menu();
        }
        ui.separator();
        if ui.button("Autoroute All Nets").clicked() {
            outcome.want_autoroute = true;
            ui.close_menu();
        }
        if ui.button(if state.single_layer_mode { "Exit Single-Layer Mode (Shift+S)" } else { "Single-Layer Mode (Shift+S)" }).clicked() {
            state.single_layer_mode = !state.single_layer_mode;
            ui.close_menu();
        }
        if let Some(ti) = state.selected_trace.take() {
            if ti < project.traces.len() && ui.button("Delete Selected Trace").clicked() {
                outcome.push_undo = Some(project.clone());
                project.traces.remove(ti);
                outcome.project_mutated = true;
                ui.close_menu();
            }
        }
        if selected_id.is_some() {
            if ui.button("Cross-Probe to Schematic").clicked() {
                outcome.cross_probe_to_sch = true;
                ui.close_menu();
            }
        }
        ui.separator();
        if ui.button("Fit Board (F)").clicked() {
            state.view.fit_board(rect, project.width, project.height);
            ui.close_menu();
        }
    });

    // Bottom Altium-style Layer Stack Tab Bar
    ui.allocate_ui_with_layout(
        Vec2::new(avail.x, tab_bar_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let bar_rect = ui.max_rect();
            ui.painter().rect_filled(bar_rect, Rounding::ZERO, Palette::CHROME_BG);
            ui.painter().line_segment([bar_rect.left_top(), bar_rect.right_top()], Stroke::new(1.0_f32, Palette::BORDER));
            ui.add_space(6.0);
            for l in &project.layers {
                let col = layer_color(l);
                let active = state.active_layer == *l;
                let (trect, tresp) = ui.allocate_exact_size(Vec2::new(98.0, 20.0), Sense::click());
                let fill = if active {
                    Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 65)
                } else {
                    Palette::TOOLBAR_BG
                };
                let p = ui.painter();
                p.rect_filled(trect, Rounding::same(2.0), fill);
                p.rect_stroke(
                    trect,
                    Rounding::same(2.0),
                    Stroke::new(1.0_f32, if active { col } else { Palette::BORDER }),
                );
                // Active underline strip
                p.line_segment(
                    [trect.left_bottom() + Vec2::new(2.0, -1.5), trect.right_bottom() + Vec2::new(-2.0, -1.5)],
                    Stroke::new(if active { 2.5_f32 } else { 1.2_f32 }, col),
                );
                p.text(
                    trect.center() - Vec2::new(0.0, 1.0),
                    Align2::CENTER_CENTER,
                    layer_display_name(l),
                    FontId::proportional(10.5),
                    if active { Color32::WHITE } else { Palette::TEXT_SEC },
                );
                if tresp.clicked() {
                    state.active_layer = l.clone();
                    state.set_layer_visible(l, true);
                }
            }
            ui.separator();
            ui.toggle_value(&mut state.show_silk, "Overlay");
            ui.toggle_value(&mut state.show_keepouts, "Keep-Out");
            ui.toggle_value(&mut state.show_ratsnest, "Ratsnest");
            ui.toggle_value(&mut state.show_drc_markers, "DRC");
            ui.toggle_value(&mut state.single_layer_mode, "Single Layer");
        },
    );

    outcome
}
