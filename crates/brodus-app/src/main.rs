use brodus_core::{
    default_layers, default_layers_4, CheckFinding, Component, ComponentKind, CopperZone, Project,
    Wire,
};
use brodus_pcb::{
    autoroute_project, compute_ratsnest, export_centroid_csv, export_excellon_drill,
    export_gerber_layer, export_kicad_pcb, generate_zone_fill, run_drc, AutorouteReport,
    FilledZone, RatsnestAirwire,
};
use brodus_sim::mcu::{McuCore, McuSimResult};
use brodus_sim::{
    simulate_ac, simulate_dc, simulate_mixed_signal, simulate_transient, AcResult, DcResult,
    MixedSignalResult, TransientResult,
};
use eframe::egui;
use egui::{Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use std::collections::{BTreeMap, HashMap};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Schematic,
    Pcb,
    Pcb3D,
    Simulation,
    Manufacturing,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum EditorTool {
    Select,
    Wire,
    Place(ComponentKind),
}

#[derive(Clone, Copy)]
struct Viewport2D {
    pan: Vec2,
    zoom: f32,
}

impl Default for Viewport2D {
    fn default() -> Self {
        Self {
            pan: Vec2::new(40.0, 30.0),
            zoom: 1.35,
        }
    }
}

#[derive(Default)]
struct HistoryStack {
    undo: Vec<Project>,
    redo: Vec<Project>,
    drag_snapshot: Option<Project>,
}

impl HistoryStack {
    const MAX_LEN: usize = 64;

    fn push(&mut self, snapshot: Project) {
        self.undo.push(snapshot);
        if self.undo.len() > Self::MAX_LEN {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn undo(&mut self, current: &mut Project) -> bool {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(current.clone());
            *current = prev;
            true
        } else {
            false
        }
    }

    fn redo(&mut self, current: &mut Project) -> bool {
        if let Some(next) = self.redo.pop() {
            self.undo.push(current.clone());
            *current = next;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Vec3 {
    x: f64,
    y: f64,
    z: f64,
}

impl Vec3 {
    fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
}

#[derive(Clone, Copy, Debug)]
struct OrbitCamera3D {
    yaw: f64,
    pitch: f64,
    distance: f64,
    fov_scale: f64,
    target: Vec3,
}

#[derive(Clone, Copy, Debug)]
struct Projected {
    screen: Pos2,
    depth: f64,
}

impl OrbitCamera3D {
    fn for_board(w: f64, h: f64) -> Self {
        Self {
            yaw: 0.62,
            pitch: 0.72,
            distance: (w.hypot(h) * 1.45).max(50.0),
            fov_scale: 520.0,
            target: Vec3::new(w * 0.5, h * 0.5, 0.8),
        }
    }

    fn project(&self, center: Pos2, p: Vec3) -> Option<Projected> {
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
        depth: f64,
    },
}

impl Prim3D {
    fn depth(&self) -> f64 {
        match self {
            Self::Quad { depth, .. } | Self::Line { depth, .. } | Self::Disc { depth, .. } => {
                *depth
            }
        }
    }
}

fn schematic_pin_offsets(c: &Component) -> Vec<(usize, Vec2)> {
    let n = c.kind.pin_count();
    let rad = c.angle.to_radians() as f32;
    let (sin_a, cos_a) = rad.sin_cos();
    let rot = |dx: f32, dy: f32| Vec2::new(dx * cos_a - dy * sin_a, dx * sin_a + dy * cos_a);

    if n == 1 {
        vec![(1, rot(0.0, -16.0))]
    } else if n == 2 {
        vec![(1, rot(-28.0, 0.0)), (2, rot(28.0, 0.0))]
    } else if n == 3 {
        vec![
            (1, rot(-28.0, -10.0)),
            (2, rot(-28.0, 10.0)),
            (3, rot(28.0, 0.0)),
        ]
    } else {
        let mut out = Vec::with_capacity(n);
        for i in 0..4 {
            out.push((i + 1, rot(-30.0, (i as f32 - 1.5) * 12.0)));
        }
        for i in 0..4 {
            out.push((i + 5, rot(30.0, (1.5 - i as f32) * 12.0)));
        }
        out
    }
}

fn delete_component_with_wires(project: &mut Project, id: &str) {
    let prefix = format!("{id}:");
    project.components.retain(|c| c.id != id);
    project
        .wires
        .retain(|w| !w.from.starts_with(&prefix) && !w.to.starts_with(&prefix));
}

struct BrodusApp {
    tab: Tab,
    tool: EditorTool,
    project: Project,
    history: HistoryStack,
    selected_id: Option<String>,
    wire_start_pin: Option<String>,
    sch_view: Viewport2D,
    pcb_view: Viewport2D,
    cam3d: OrbitCamera3D,
    show_front: bool,
    show_back: bool,
    show_ratsnest: bool,
    project_rev: u64,
    cached_ratsnest: Vec<RatsnestAirwire>,
    cached_zones: Vec<FilledZone>,
    erc: Vec<CheckFinding>,
    drc: Vec<CheckFinding>,
    last_route: Option<AutorouteReport>,
    dc_res: Option<DcResult>,
    tran_res: Option<TransientResult>,
    ac_res: Option<AcResult>,
    mcu_res: Option<McuSimResult>,
    mixed_res: Option<MixedSignalResult>,
    hex_editor: String,
    sim_error: Option<String>,
    export_tab: usize,
    cached_export: (usize, u64, String),
    json_import_status: String,
}

impl Default for BrodusApp {
    fn default() -> Self {
        let proj = Project::demo_rc_filter();
        let cam3d = OrbitCamera3D::for_board(proj.width, proj.height);
        let mut app = Self {
            tab: Tab::Schematic,
            tool: EditorTool::Select,
            project: proj,
            history: HistoryStack::default(),
            selected_id: None,
            wire_start_pin: None,
            sch_view: Viewport2D::default(),
            pcb_view: Viewport2D {
                pan: Vec2::new(32.0, 32.0),
                zoom: 8.5,
            },
            cam3d,
            show_front: true,
            show_back: true,
            show_ratsnest: true,
            project_rev: 0,
            cached_ratsnest: Vec::new(),
            cached_zones: Vec::new(),
            erc: Vec::new(),
            drc: Vec::new(),
            last_route: None,
            dc_res: None,
            tran_res: None,
            ac_res: None,
            mcu_res: None,
            mixed_res: None,
            hex_editor: McuCore::demo_avr_hex().to_string(),
            sim_error: None,
            export_tab: 0,
            cached_export: (99, 0, String::new()),
            json_import_status: String::new(),
        };
        app.on_project_changed(true);
        app
    }
}

impl BrodusApp {
    fn load_demo(&mut self, proj: Project) {
        self.history.push(self.project.clone());
        self.project = proj;
        self.cam3d = OrbitCamera3D::for_board(self.project.width, self.project.height);
        self.selected_id = None;
        self.wire_start_pin = None;
        self.last_route = None;
        self.on_project_changed(true);
    }

    fn on_project_changed(&mut self, run_sim: bool) {
        self.project_rev += 1;
        self.erc = self.project.run_erc();
        self.drc = run_drc(&self.project);
        self.cached_ratsnest = compute_ratsnest(&self.project);
        self.cached_zones = self
            .project
            .zones
            .iter()
            .map(|z| generate_zone_fill(&self.project, z, 1.0))
            .collect();
        if run_sim {
            self.run_simulations();
        }
    }

    fn run_simulations(&mut self) {
        self.sim_error = None;
        match simulate_dc(&self.project) {
            Ok(dc) => self.dc_res = Some(dc),
            Err(e) => {
                self.dc_res = None;
                self.sim_error = Some(e.to_string());
            }
        }
        self.tran_res = simulate_transient(&self.project, 10e-6, 2.0e-3).ok();
        self.ac_res = simulate_ac(&self.project, 10.0, 100_000.0, 61).ok();
        match McuCore::from_intel_hex(&self.hex_editor, 100_000.0) {
            Ok(mut mcu) => {
                let mut mcu_copy = mcu.clone();
                self.mcu_res = Some(mcu.run(45, 1));
                if self
                    .project
                    .components
                    .iter()
                    .any(|c| c.kind == ComponentKind::Mcu)
                {
                    self.mixed_res =
                        simulate_mixed_signal(&self.project, &mut mcu_copy, 10e-6, 600e-6).ok();
                } else {
                    self.mixed_res = None;
                }
            }
            Err(e) => {
                self.sim_error = Some(format!("Intel HEX error: {e}"));
                self.mcu_res = None;
                self.mixed_res = None;
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let undo = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Z) && !i.modifiers.shift);
        let redo = ctx.input(|i| {
            i.modifiers.command
                && (i.key_pressed(Key::Y) || (i.key_pressed(Key::Z) && i.modifiers.shift))
        });
        if undo && self.history.undo(&mut self.project) {
            self.on_project_changed(false);
        }
        if redo && self.history.redo(&mut self.project) {
            self.on_project_changed(false);
        }
        if ctx.input(|i| i.key_pressed(Key::W)) {
            self.tool = EditorTool::Wire;
            self.wire_start_pin = None;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.tool = EditorTool::Select;
            self.wire_start_pin = None;
        }
        if ctx.input(|i| i.key_pressed(Key::R)) {
            if let Some(sel) = self.selected_id.clone() {
                self.history.push(self.project.clone());
                if let Some(c) = self.project.components.iter_mut().find(|c| c.id == sel) {
                    if self.tab == Tab::Pcb {
                        c.board_angle = (c.board_angle + 90.0) % 360.0;
                    } else {
                        c.angle = (c.angle + 90.0) % 360.0;
                    }
                }
                self.on_project_changed(false);
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) {
            if let Some(sel) = self.selected_id.take() {
                self.history.push(self.project.clone());
                delete_component_with_wires(&mut self.project, &sel);
                self.on_project_changed(false);
            }
        }
    }

    fn draw_schematic(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size();
        let (response, raw_painter) = ui.allocate_painter(avail, Sense::click_and_drag());
        let rect = response.rect;
        let painter = raw_painter.with_clip_rect(rect);

        // Zoom & middle-mouse pan
        if response.hovered() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() > 0.1 {
                self.sch_view.zoom = (self.sch_view.zoom * (1.0 + scroll * 0.0015)).clamp(0.4, 4.0);
            }
        }
        if response.dragged_by(PointerButton::Middle) {
            self.sch_view.pan += response.drag_delta();
        }

        let to_screen = |x: f64, y: f64, view: Viewport2D| -> Pos2 {
            rect.left_top() + view.pan + Vec2::new(x as f32 * view.zoom, y as f32 * view.zoom)
        };
        let to_world = |p: Pos2, view: Viewport2D| -> (f64, f64) {
            let d = (p - rect.left_top() - view.pan) / view.zoom;
            (((d.x / 10.0).round() * 10.0) as f64, ((d.y / 10.0).round() * 10.0) as f64)
        };

        painter.rect_filled(rect, 0.0, Color32::from_rgb(18, 22, 28));

        // Grid
        let grid_step = (20.0 * self.sch_view.zoom).max(10.0);
        let grid_col = Color32::from_rgb(30, 36, 46);
        let mut gx = rect.left() + (self.sch_view.pan.x % grid_step);
        while gx < rect.right() {
            painter.line_segment([Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())], Stroke::new(1.0_f32, grid_col));
            gx += grid_step;
        }
        let mut gy = rect.top() + (self.sch_view.pan.y % grid_step);
        while gy < rect.bottom() {
            painter.line_segment([Pos2::new(rect.left(), gy), Pos2::new(rect.right(), gy)], Stroke::new(1.0_f32, grid_col));
            gy += grid_step;
        }

        // Compute pin positions
        let mut pin_pos: HashMap<String, Pos2> = HashMap::new();
        for c in &self.project.components {
            let center = to_screen(c.x, c.y, self.sch_view);
            for (p, off) in schematic_pin_offsets(c) {
                pin_pos.insert(format!("{}:{p}", c.id), center + off * (self.sch_view.zoom / 1.35));
            }
        }

        // Handle clicks & drags
        if let Some(pointer) = response.interact_pointer_pos() {
            match self.tool {
                EditorTool::Place(kind) if response.clicked() => {
                    let (wx, wy) = to_world(pointer, self.sch_view);
                    let id = self.project.next_refdes(kind);
                    self.history.push(self.project.clone());
                    self.project.components.push(Component {
                        id: id.clone(),
                        kind,
                        value: kind.default_value().into(),
                        x: wx,
                        y: wy,
                        angle: 0.0,
                        bx: (self.project.width * 0.5).clamp(6.0, self.project.width - 6.0),
                        by: (self.project.height * 0.5).clamp(6.0, self.project.height - 6.0),
                        board_angle: 0.0,
                        sheet: "Main".into(),
                        dnp: false,
                        parameters: BTreeMap::new(),
                    });
                    self.selected_id = Some(id);
                    self.tool = EditorTool::Select;
                    self.on_project_changed(false);
                }
                EditorTool::Wire if response.clicked() => {
                    let hit_pin = pin_pos
                        .iter()
                        .find(|(_, &pt)| pt.distance(pointer) <= 10.0)
                        .map(|(k, _)| k.clone());
                    if let Some(pin) = hit_pin {
                        if let Some(start) = self.wire_start_pin.take() {
                            if start != pin {
                                self.history.push(self.project.clone());
                                self.project.wires.push(Wire {
                                    from: start,
                                    to: pin,
                                    net: None,
                                });
                                self.on_project_changed(false);
                            }
                        } else {
                            self.wire_start_pin = Some(pin);
                        }
                    }
                }
                EditorTool::Select => {
                    if response.clicked() || response.drag_started_by(PointerButton::Primary) {
                        let hit = self.project.components.iter().find(|c| {
                            let ctr = to_screen(c.x, c.y, self.sch_view);
                            Rect::from_center_size(ctr, Vec2::new(56.0, 36.0)).contains(pointer)
                        });
                        self.selected_id = hit.map(|c| c.id.clone());
                        if response.drag_started_by(PointerButton::Primary) && self.selected_id.is_some() {
                            self.history.drag_snapshot = Some(self.project.clone());
                        }
                    }
                    if response.dragged_by(PointerButton::Primary) {
                        if let Some(sel) = &self.selected_id {
                            let delta = response.drag_delta() / self.sch_view.zoom;
                            if let Some(c) = self.project.components.iter_mut().find(|c| &c.id == sel) {
                                c.x += delta.x as f64;
                                c.y += delta.y as f64;
                            }
                        }
                    }
                    if response.drag_stopped_by(PointerButton::Primary) {
                        if let Some(snap) = self.history.drag_snapshot.take() {
                            self.history.push(snap);
                            self.on_project_changed(false);
                        }
                    }
                }
                _ => {}
            }
        }

        // Draw wires
        let wire_stroke = Stroke::new(2.0_f32, Color32::from_rgb(76, 209, 132));
        for w in &self.project.wires {
            if let (Some(&p1), Some(&p2)) = (pin_pos.get(&w.from), pin_pos.get(&w.to)) {
                let mid = Pos2::new(p2.x, p1.y);
                painter.line_segment([p1, mid], wire_stroke);
                painter.line_segment([mid, p2], wire_stroke);
                if let Some(net) = &w.net {
                    let lbl = Pos2::new((p1.x + mid.x) * 0.5, p1.y - 8.0);
                    painter.text(
                        lbl,
                        Align2::CENTER_BOTTOM,
                        net,
                        FontId::monospace(11.0),
                        Color32::from_rgb(130, 230, 175),
                    );
                }
            }
        }

        // Live rubber-band wire preview
        if let (Some(start), Some(hover)) = (&self.wire_start_pin, response.hover_pos()) {
            if let Some(&p1) = pin_pos.get(start) {
                let mid = Pos2::new(hover.x, p1.y);
                let prev_stroke = Stroke::new(1.8_f32, Color32::from_rgb(255, 220, 90));
                painter.line_segment([p1, mid], prev_stroke);
                painter.line_segment([mid, hover], prev_stroke);
            }
        }

        // Draw components
        for c in &self.project.components {
            let center = to_screen(c.x, c.y, self.sch_view);
            let is_sel = self.selected_id.as_deref() == Some(c.id.as_str());
            let body = Rect::from_center_size(center, Vec2::new(54.0, 32.0));
            painter.rect_filled(body, 4.0, Color32::from_rgb(35, 44, 58));
            painter.rect_stroke(
                body,
                4.0,
                Stroke::new(
                    if is_sel { 2.5_f32 } else { 1.5_f32 },
                    if is_sel {
                        Color32::from_rgb(255, 210, 80)
                    } else {
                        Color32::from_rgb(110, 175, 255)
                    },
                ),
            );
            painter.text(
                center + Vec2::new(0.0, -5.0),
                Align2::CENTER_CENTER,
                &c.id,
                FontId::monospace(12.0),
                Color32::WHITE,
            );
            painter.text(
                center + Vec2::new(0.0, 7.0),
                Align2::CENTER_CENTER,
                &c.value,
                FontId::monospace(10.0),
                Color32::from_rgb(255, 214, 102),
            );
            for p in 1..=c.kind.pin_count() {
                if let Some(&pt) = pin_pos.get(&format!("{}:{p}", c.id)) {
                    painter.circle_filled(pt, 3.8, Color32::from_rgb(255, 110, 110));
                }
            }
        }
    }

    fn draw_pcb(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size();
        let (response, raw_painter) = ui.allocate_painter(avail, Sense::click_and_drag());
        let rect = response.rect;
        let painter = raw_painter.with_clip_rect(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(15, 18, 22));

        if response.hovered() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() > 0.1 {
                self.pcb_view.zoom = (self.pcb_view.zoom * (1.0 + scroll * 0.0015)).clamp(2.0, 28.0);
            }
        }
        if response.dragged_by(PointerButton::Middle) {
            self.pcb_view.pan += response.drag_delta();
        }

        let scale = self.pcb_view.zoom;
        let origin = rect.left_top() + self.pcb_view.pan;
        let to_pcb = |x: f64, y: f64| -> Pos2 {
            origin + Vec2::new(x as f32 * scale, y as f32 * scale)
        };

        // Drag components on PCB
        if let Some(pointer) = response.interact_pointer_pos() {
            if response.clicked() || response.drag_started_by(PointerButton::Primary) {
                let hit = self.project.components.iter().find(|c| {
                    c.kind.is_physical() && to_pcb(c.bx, c.by).distance(pointer) <= 22.0
                });
                self.selected_id = hit.map(|c| c.id.clone());
                if response.drag_started_by(PointerButton::Primary) && self.selected_id.is_some() {
                    self.history.drag_snapshot = Some(self.project.clone());
                }
            }
            if response.dragged_by(PointerButton::Primary) {
                if let Some(sel) = &self.selected_id {
                    let delta = response.drag_delta() / scale;
                    let bw = self.project.width;
                    let bh = self.project.height;
                    if let Some(c) = self.project.components.iter_mut().find(|c| &c.id == sel) {
                        c.bx = (c.bx + delta.x as f64).clamp(2.0, bw - 2.0);
                        c.by = (c.by + delta.y as f64).clamp(2.0, bh - 2.0);
                    }
                }
            }
            if response.drag_stopped_by(PointerButton::Primary) {
                if let Some(snap) = self.history.drag_snapshot.take() {
                    self.history.push(snap);
                    self.on_project_changed(false);
                }
            }
        }

        // Board outline
        let board_rect = Rect::from_min_max(
            to_pcb(0.0, 0.0),
            to_pcb(self.project.width, self.project.height),
        );
        painter.rect_filled(board_rect, 2.0, Color32::from_rgb(20, 48, 34));
        painter.rect_stroke(board_rect, 2.0, Stroke::new(2.0_f32, Color32::from_rgb(235, 200, 75)));

        // Copper Pour Zones
        for z in &self.cached_zones {
            let is_front = z.layer == "F.Cu";
            if (is_front && !self.show_front) || (!is_front && !self.show_back) {
                continue;
            }
            let fill = if is_front {
                Color32::from_rgba_unmultiplied(200, 70, 70, 75)
            } else {
                Color32::from_rgba_unmultiplied(65, 130, 225, 75)
            };
            for cell in &z.cells {
                let r = Rect::from_min_max(
                    to_pcb(cell.x, cell.y),
                    to_pcb(cell.x + cell.w, cell.y + cell.h),
                );
                painter.rect_filled(r, 0.0, fill);
            }
        }

        // Traces
        for tr in &self.project.traces {
            let is_front = tr.layer == "F.Cu";
            if (is_front && !self.show_front) || (!is_front && !self.show_back) {
                continue;
            }
            let col = match tr.layer.as_str() {
                "F.Cu" => Color32::from_rgb(235, 82, 82),
                "B.Cu" => Color32::from_rgb(76, 148, 255),
                "In1.Cu" => Color32::from_rgb(230, 170, 60),
                _ => Color32::from_rgb(175, 110, 240),
            };
            let stroke = Stroke::new((tr.width as f32 * scale).max(2.0), col);
            for w in tr.points.windows(2) {
                painter.line_segment([to_pcb(w[0].x, w[0].y), to_pcb(w[1].x, w[1].y)], stroke);
            }
        }

        // Vias
        for v in &self.project.vias {
            let p = to_pcb(v.x, v.y);
            painter.circle_filled(p, (v.diameter as f32 * 0.5 * scale).max(4.0), Color32::from_rgb(210, 210, 220));
            painter.circle_filled(p, (v.drill as f32 * 0.5 * scale).max(2.0), Color32::from_rgb(15, 18, 22));
        }

        // Pads & Silkscreen
        for c in &self.project.components {
            if c.dnp || !c.kind.is_physical() {
                continue;
            }
            let center = to_pcb(c.bx, c.by);
            let is_sel = self.selected_id.as_deref() == Some(c.id.as_str());
            painter.text(
                center + Vec2::new(0.0, -14.0),
                Align2::CENTER_BOTTOM,
                &c.id,
                FontId::monospace(11.0),
                if is_sel { Color32::YELLOW } else { Color32::from_rgb(235, 235, 240) },
            );
            for (_, pt, dia, drill) in c.pad_positions() {
                let p = to_pcb(pt.x, pt.y);
                painter.circle_filled(p, (dia as f32 * 0.5 * scale).max(4.5), Color32::from_rgb(230, 178, 70));
                painter.circle_filled(p, (drill as f32 * 0.5 * scale).max(2.0), Color32::from_rgb(18, 22, 28));
            }
        }

        // Cached Ratsnest airwires
        if self.show_ratsnest {
            let st = Stroke::new(1.2_f32, Color32::from_rgb(180, 220, 255));
            for aw in &self.cached_ratsnest {
                painter.line_segment([to_pcb(aw.from.x, aw.from.y), to_pcb(aw.to.x, aw.to.y)], st);
            }
        }
    }

    fn draw_pcb_3d(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size();
        let (response, raw_painter) = ui.allocate_painter(avail, Sense::click_and_drag());
        let rect = response.rect;
        let painter = raw_painter.with_clip_rect(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(14, 17, 23));

        if response.dragged_by(PointerButton::Primary) {
            let d = response.drag_delta();
            self.cam3d.yaw += d.x as f64 * 0.01;
            self.cam3d.pitch = (self.cam3d.pitch + d.y as f64 * 0.01).clamp(-1.45, 1.45);
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() > 0.1 {
                self.cam3d.distance = (self.cam3d.distance * (1.0 - scroll as f64 * 0.0015)).clamp(25.0, 400.0);
            }
        }
        if response.double_clicked() {
            self.cam3d = OrbitCamera3D::for_board(self.project.width, self.project.height);
        }

        let center = rect.center();
        let mut prims: Vec<Prim3D> = Vec::new();
        let push_box = |prims: &mut Vec<Prim3D>, cam: &OrbitCamera3D, x0: f64, y0: f64, z0: f64, x1: f64, y1: f64, z1: f64, top_col: Color32, side_col: Color32| {
            let corners = [
                Vec3::new(x0, y0, z0), Vec3::new(x1, y0, z0), Vec3::new(x1, y1, z0), Vec3::new(x0, y1, z0),
                Vec3::new(x0, y0, z1), Vec3::new(x1, y0, z1), Vec3::new(x1, y1, z1), Vec3::new(x0, y1, z1),
            ];
            let faces = [
                ([4, 5, 6, 7], top_col),
                ([0, 1, 5, 4], side_col),
                ([1, 2, 6, 5], side_col),
                ([2, 3, 7, 6], side_col),
                ([3, 0, 4, 7], side_col),
            ];
            for (idxs, col) in faces {
                let mut pts = Vec::with_capacity(4);
                let mut d_sum = 0.0;
                let mut ok = true;
                for &idx in &idxs {
                    if let Some(p) = cam.project(center, corners[idx]) {
                        pts.push(p.screen);
                        d_sum += p.depth;
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    prims.push(Prim3D::Quad {
                        pts,
                        fill: col,
                        stroke: Stroke::new(0.8_f32, Color32::from_rgb(18, 22, 26)),
                        depth: d_sum * 0.25,
                    });
                }
            }
        };

        // FR-4 PCB Substrate (z = 0..1.6 mm)
        push_box(
            &mut prims,
            &self.cam3d,
            0.0,
            0.0,
            0.0,
            self.project.width,
            self.project.height,
            1.6,
            Color32::from_rgb(24, 68, 44),
            Color32::from_rgb(135, 122, 72),
        );

        // 3D Copper Traces
        for tr in &self.project.traces {
            let z = if tr.layer == "F.Cu" { 1.65 } else { -0.05 };
            let col = if tr.layer == "F.Cu" {
                Color32::from_rgb(235, 110, 90)
            } else {
                Color32::from_rgb(80, 155, 255)
            };
            for w in tr.points.windows(2) {
                if let (Some(a), Some(b)) = (
                    self.cam3d.project(center, Vec3::new(w[0].x, w[0].y, z)),
                    self.cam3d.project(center, Vec3::new(w[1].x, w[1].y, z)),
                ) {
                    prims.push(Prim3D::Line {
                        a: a.screen,
                        b: b.screen,
                        stroke: Stroke::new(2.2_f32, col),
                        depth: (a.depth + b.depth) * 0.5 - 0.1,
                    });
                }
            }
        }

        // 3D Pads & Extruded Component Bodies
        for c in &self.project.components {
            if c.dnp || !c.kind.is_physical() {
                continue;
            }
            for (_, pt, dia, _) in c.pad_positions() {
                if let Some(p) = self.cam3d.project(center, Vec3::new(pt.x, pt.y, 1.68)) {
                    let r = ((dia * 0.5 * self.cam3d.fov_scale) / p.depth).clamp(2.5, 12.0) as f32;
                    prims.push(Prim3D::Disc {
                        c: p.screen,
                        r,
                        fill: Color32::from_rgb(235, 185, 70),
                        depth: p.depth - 0.15,
                    });
                }
            }
            let (hw, hh, h_mm, top_col, side_col) = match c.kind {
                ComponentKind::Mcu => (4.5, 5.2, 4.2, Color32::from_rgb(42, 46, 54), Color32::from_rgb(28, 32, 38)),
                ComponentKind::OpAmp => (3.2, 2.5, 3.2, Color32::from_rgb(48, 52, 62), Color32::from_rgb(32, 36, 44)),
                ComponentKind::Capacitor => (2.0, 2.0, 4.5, Color32::from_rgb(60, 120, 195), Color32::from_rgb(40, 88, 150)),
                ComponentKind::Diode => (2.5, 1.3, 2.4, Color32::from_rgb(195, 75, 55), Color32::from_rgb(140, 50, 38)),
                _ => (3.0, 1.4, 2.2, Color32::from_rgb(198, 168, 118), Color32::from_rgb(155, 128, 86)),
            };
            push_box(
                &mut prims,
                &self.cam3d,
                c.bx - hw,
                c.by - hh,
                1.65,
                c.bx + hw,
                c.by + hh,
                1.65 + h_mm,
                top_col,
                side_col,
            );
        }

        // Painter's algorithm: farthest depth first
        prims.sort_by(|a, b| b.depth().partial_cmp(&a.depth()).unwrap_or(std::cmp::Ordering::Equal));
        for p in prims {
            match p {
                Prim3D::Quad { pts, fill, stroke, .. } => {
                    painter.add(Shape::convex_polygon(pts, fill, stroke));
                }
                Prim3D::Line { a, b, stroke, .. } => {
                    painter.line_segment([a, b], stroke);
                }
                Prim3D::Disc { c, r, fill, .. } => {
                    painter.circle_filled(c, r, fill);
                }
            }
        }

        painter.text(
            rect.left_top() + Vec2::new(12.0, 12.0),
            Align2::LEFT_TOP,
            "3D PCB Viewer — Drag to orbit, Scroll to zoom, Double-click to reset",
            FontId::monospace(12.0),
            Color32::from_rgb(190, 205, 225),
        );
    }

    fn draw_simulation(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            if let Some(err) = &self.sim_error {
                ui.colored_label(Color32::LIGHT_RED, format!("Simulation Error: {err}"));
            }

            if let Some(dc) = &self.dc_res {
                ui.heading("DC Operating Point (Newton-Raphson MNA)");
                ui.label(format!(
                    "Converged in {} iterations (residual {:.2e})",
                    dc.iterations, dc.residual
                ));
                egui::Grid::new("dc_grid").striped(true).show(ui, |ui| {
                    ui.strong("Node");
                    ui.strong("Voltage (V)");
                    ui.end_row();
                    for (node, v) in &dc.node_voltages {
                        ui.monospace(node);
                        ui.monospace(format!("{v:.4} V"));
                        ui.end_row();
                    }
                });
                ui.add_space(10.0);
            }

            // Oscilloscope (prefers mixed-signal traces if an MCU is present, else SPICE transient)
            let scope_data: Option<(&str, &Vec<f64>, &BTreeMap<String, Vec<f64>>)> =
                if let Some(mx) = &self.mixed_res {
                    Some(("Mixed-Signal AVR + SPICE Oscilloscope", &mx.time, &mx.traces))
                } else if let Some(tr) = &self.tran_res {
                    Some(("Transient Oscilloscope (Backward-Euler SPICE)", &tr.time, &tr.traces))
                } else {
                    None
                };

            if let Some((title, time, traces)) = scope_data {
                ui.heading(title);
                let (resp, raw_painter) =
                    ui.allocate_painter(Vec2::new(ui.available_width(), 200.0), Sense::hover());
                let rect = resp.rect;
                let painter = raw_painter.with_clip_rect(rect);
                painter.rect_filled(rect, 4.0, Color32::from_rgb(14, 18, 22));
                painter.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, Color32::from_rgb(60, 72, 90)));

                let t_max = time.last().copied().unwrap_or(1.0).max(1e-9);
                let mut v_min = f64::INFINITY;
                let mut v_max = f64::NEG_INFINITY;
                for vals in traces.values() {
                    for &v in vals {
                        v_min = v_min.min(v);
                        v_max = v_max.max(v);
                    }
                }
                if !v_min.is_finite() || !v_max.is_finite() {
                    v_min = 0.0;
                    v_max = 5.0;
                }
                let pad = ((v_max - v_min) * 0.08).max(0.2);
                v_min -= pad;
                v_max += pad;
                let span = (v_max - v_min).max(1e-3);

                let palette = [
                    Color32::from_rgb(90, 220, 140),
                    Color32::from_rgb(255, 200, 80),
                    Color32::from_rgb(100, 175, 255),
                    Color32::from_rgb(255, 110, 160),
                ];
                for (idx, (name, vals)) in traces.iter().enumerate() {
                    let col = palette[idx % palette.len()];
                    let row = idx / 4;
                    let col_i = idx % 4;
                    painter.text(
                        rect.left_top() + Vec2::new(10.0 + col_i as f32 * 95.0, 8.0 + row as f32 * 14.0),
                        Align2::LEFT_TOP,
                        name,
                        FontId::monospace(11.0),
                        col,
                    );
                    let stroke = Stroke::new(1.8_f32, col);
                    let len = vals.len().min(time.len());
                    for i in 1..len {
                        let x0 = rect.left() + (time[i - 1] / t_max) as f32 * rect.width();
                        let x1 = rect.left() + (time[i] / t_max) as f32 * rect.width();
                        let y0 = rect.bottom() - ((vals[i - 1] - v_min) / span) as f32 * (rect.height() - 28.0) - 8.0;
                        let y1 = rect.bottom() - ((vals[i] - v_min) / span) as f32 * (rect.height() - 28.0) - 8.0;
                        painter.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], stroke);
                    }
                }
                ui.add_space(10.0);
            }

            if let Some(ac) = &self.ac_res {
                ui.heading("AC Frequency Sweep (DC-Linearized Small-Signal)");
                ui.label(format!(
                    "Swept {} log-spaced points from {:.1} Hz to {:.0} Hz",
                    ac.frequencies.len(),
                    ac.frequencies.first().copied().unwrap_or(0.0),
                    ac.frequencies.last().copied().unwrap_or(0.0)
                ));
                ui.add_space(10.0);
            }

            ui.heading("Virtual AVR8 MCU — Intel HEX Firmware & UART Console");
            ui.add(
                egui::TextEdit::multiline(&mut self.hex_editor)
                    .code_editor()
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            if ui.button("Load HEX & Re-Run AVR Co-Sim").clicked() {
                self.run_simulations();
            }
            if let Some(mcu) = &self.mcu_res {
                ui.monospace(format!("UART TX Monitor: {:?}", mcu.uart_output));
                let bits: String = mcu
                    .samples
                    .iter()
                    .map(|s| if (s.port_b & 1) != 0 { 'H' } else { '_' })
                    .collect();
                ui.monospace(format!(
                    "PORTB.0 Logic Trace: [{bits}] ({} instructions)",
                    mcu.total_ticks
                ));
            }
        });
    }

    fn draw_manufacturing(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.export_tab, 0, "BOM (CSV)");
            ui.selectable_value(&mut self.export_tab, 1, "SPICE (.cir)");
            ui.selectable_value(&mut self.export_tab, 2, "KiCad (.kicad_pcb)");
            ui.selectable_value(&mut self.export_tab, 3, "Gerber (F.Cu)");
            ui.selectable_value(&mut self.export_tab, 4, "Excellon (.drl)");
            ui.selectable_value(&mut self.export_tab, 5, "Centroid (PnP)");
            ui.selectable_value(&mut self.export_tab, 6, "Project JSON");
        });
        ui.separator();

        if self.cached_export.0 != self.export_tab || self.cached_export.1 != self.project_rev {
            let text = match self.export_tab {
                0 => self.project.export_bom_csv(),
                1 => self.project.export_spice(),
                2 => export_kicad_pcb(&self.project),
                3 => export_gerber_layer(&self.project, "F.Cu"),
                4 => export_excellon_drill(&self.project),
                5 => export_centroid_csv(&self.project),
                _ => serde_json::to_string_pretty(&self.project).unwrap_or_default(),
            };
            self.cached_export = (self.export_tab, self.project_rev, text);
        }

        if self.export_tab == 6 {
            if ui.button("Import Edited Project JSON").clicked() {
                match serde_json::from_str::<Project>(&self.cached_export.2) {
                    Ok(p) => {
                        self.load_demo(p);
                        self.json_import_status = "Project JSON imported cleanly.".into();
                    }
                    Err(e) => {
                        self.json_import_status = format!("JSON error: {e}");
                    }
                }
            }
            if !self.json_import_status.is_empty() {
                ui.small(&self.json_import_status);
            }
        }

        egui::ScrollArea::both().show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.cached_export.2)
                    .code_editor()
                    .desired_width(f32::INFINITY),
            );
        });
    }
}

impl eframe::App for BrodusApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_shortcuts(ctx);

        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("BRODUS RUST EDA v{}", env!("CARGO_PKG_VERSION")));
                ui.separator();
                ui.selectable_value(&mut self.tab, Tab::Schematic, "Schematic");
                ui.selectable_value(&mut self.tab, Tab::Pcb, "PCB Layout");
                ui.selectable_value(&mut self.tab, Tab::Pcb3D, "3D PCB View");
                ui.selectable_value(&mut self.tab, Tab::Simulation, "Simulation & MCU");
                ui.selectable_value(&mut self.tab, Tab::Manufacturing, "Manufacturing");
                ui.separator();
                if ui.button("RC Filter").clicked() {
                    self.load_demo(Project::demo_rc_filter());
                }
                if ui.button("Diode").clicked() {
                    self.load_demo(Project::demo_diode_rectifier());
                }
                if ui.button("Op-Amp").clicked() {
                    self.load_demo(Project::demo_opamp_inverter());
                }
                if ui.button("AVR MCU").clicked() {
                    self.load_demo(Project::demo_mcu_blink_rc());
                }
                ui.separator();
                if ui.button("Autoroute").clicked() {
                    self.history.push(self.project.clone());
                    self.last_route = Some(autoroute_project(&mut self.project, 1.0));
                    self.on_project_changed(false);
                    self.tab = Tab::Pcb;
                }
                if ui.button("GND Pour").clicked() {
                    self.history.push(self.project.clone());
                    self.project.zones.push(CopperZone {
                        net: "GND".into(),
                        layer: "B.Cu".into(),
                        x: self.project.clearance,
                        y: self.project.clearance,
                        width: (self.project.width - 2.0 * self.project.clearance).max(1.0),
                        height: (self.project.height - 2.0 * self.project.clearance).max(1.0),
                        clearance: 0.3,
                        thermal_gap: 0.3,
                        thermal_spoke_width: 0.4,
                        hatch_step_mm: None,
                    });
                    self.on_project_changed(false);
                    self.tab = Tab::Pcb;
                }
                if ui.button("Run Sim").clicked() {
                    self.run_simulations();
                    self.tab = Tab::Simulation;
                }
            });
        });

        if self.tab == Tab::Schematic || self.tab == Tab::Pcb {
            egui::SidePanel::left("palette").min_width(140.0).show(ctx, |ui| {
                ui.strong("Tools");
                ui.selectable_value(&mut self.tool, EditorTool::Select, "Select / Drag");
                ui.selectable_value(&mut self.tool, EditorTool::Wire, "Wire (W)");
                ui.horizontal(|ui| {
                    if ui.button("Undo").clicked() && self.history.undo(&mut self.project) {
                        self.on_project_changed(false);
                    }
                    if ui.button("Redo").clicked() && self.history.redo(&mut self.project) {
                        self.on_project_changed(false);
                    }
                });
                ui.separator();
                ui.strong("Parts Palette");
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for &kind in ComponentKind::all() {
                        if ui
                            .selectable_label(
                                self.tool == EditorTool::Place(kind),
                                kind.display_name(),
                            )
                            .clicked()
                        {
                            self.tool = EditorTool::Place(kind);
                            self.tab = Tab::Schematic;
                        }
                    }
                });
            });
        }

        egui::SidePanel::right("inspector").min_width(240.0).show(ctx, |ui| {
            ui.heading(&self.project.title);
            ui.label(format!(
                "Stackup: {}L | {:.0}x{:.0} mm | Parts: {} | Traces: {} | Vias: {}",
                self.project.layers.len(),
                self.project.width,
                self.project.height,
                self.project.components.len(),
                self.project.traces.len(),
                self.project.vias.len()
            ));
            ui.horizontal(|ui| {
                if ui.button("2-Layer").clicked() {
                    self.project.layers = default_layers();
                    self.on_project_changed(false);
                }
                if ui.button("4-Layer").clicked() {
                    self.project.layers = default_layers_4();
                    self.on_project_changed(false);
                }
            });
            if let Some(sel) = self.selected_id.clone() {
                ui.separator();
                ui.strong(format!("Selected: {sel}"));
                ui.horizontal(|ui| {
                    if ui.button("Rotate (R)").clicked() {
                        self.history.push(self.project.clone());
                        if let Some(c) = self.project.components.iter_mut().find(|c| c.id == sel) {
                            if self.tab == Tab::Pcb {
                                c.board_angle = (c.board_angle + 90.0) % 360.0;
                            } else {
                                c.angle = (c.angle + 90.0) % 360.0;
                            }
                        }
                        self.on_project_changed(false);
                    }
                    if ui.button("Delete").clicked() {
                        self.history.push(self.project.clone());
                        delete_component_with_wires(&mut self.project, &sel);
                        self.selected_id = None;
                        self.on_project_changed(false);
                    }
                });
            }
            if let Some(rep) = &self.last_route {
                ui.colored_label(
                    Color32::LIGHT_GREEN,
                    format!(
                        "Routed {} net(s), {} unrouted, {:.1} mm copper",
                        rep.routed_nets, rep.unrouted_nets, rep.total_length_mm
                    ),
                );
            }
            if self.tab == Tab::Pcb {
                ui.separator();
                ui.checkbox(&mut self.show_front, "Show F.Cu (Front)");
                ui.checkbox(&mut self.show_back, "Show B.Cu (Back)");
                ui.checkbox(&mut self.show_ratsnest, "Show Ratsnest");
            }
            ui.separator();
            ui.strong(format!("ERC Findings ({})", self.erc.len()));
            for f in &self.erc {
                ui.small(format!("[{}] {}", f.code, f.message));
            }
            ui.separator();
            ui.strong(format!("DRC Findings ({})", self.drc.len()));
            for f in &self.drc {
                ui.small(format!("[{}] {}", f.code, f.message));
            }
        });

        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            Tab::Schematic => self.draw_schematic(ui),
            Tab::Pcb => self.draw_pcb(ui),
            Tab::Pcb3D => self.draw_pcb_3d(ui),
            Tab::Simulation => self.draw_simulation(ui),
            Tab::Manufacturing => self.draw_manufacturing(ui),
        });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "Brodus Rust EDA Workbench",
        options,
        Box::new(|_cc| Ok(Box::new(BrodusApp::default()))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit_3d_projection_center_and_near_plane_cull() {
        let cam = OrbitCamera3D::for_board(60.0, 40.0);
        let center = Pos2::new(400.0, 300.0);
        let p = cam.project(center, cam.target).unwrap();
        assert!((p.screen.x - center.x).abs() < 1e-3);
        assert!((p.screen.y - center.y).abs() < 1e-3);
        // Point far behind camera returns None
        let behind = Vec3::new(cam.target.x, cam.target.y, -500.0);
        let cam_down = OrbitCamera3D { pitch: 0.0, ..cam };
        assert!(cam_down.project(center, behind).is_none());
    }

    #[test]
    fn history_undo_redo_and_delete_cascade() {
        let mut proj = Project::demo_rc_filter();
        let orig_wires = proj.wires.len();
        let mut hist = HistoryStack::default();

        hist.push(proj.clone());
        delete_component_with_wires(&mut proj, "R1");
        assert!(proj.wires.len() < orig_wires);

        assert!(hist.undo(&mut proj));
        assert_eq!(proj.wires.len(), orig_wires);
        assert!(proj.components.iter().any(|c| c.id == "R1"));

        assert!(hist.redo(&mut proj));
        assert!(!proj.components.iter().any(|c| c.id == "R1"));

        // Bounded history cap check
        for _ in 0..80 {
            hist.push(proj.clone());
        }
        assert!(hist.undo.len() <= HistoryStack::MAX_LEN);
    }
}
