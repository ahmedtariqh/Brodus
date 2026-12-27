mod panels;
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
use brodus_ai::{AiCommand, AiEvent, ChatMessage, ChatRole, ToolCall, ToolResult};
use brodus_ide::{build_project, check_project, run_tests, scaffold_project, LibraryRegistry, LibrarySpec};
use brodus_sim::mcu_multi::{McuArch, MultiMcu};
use brodus_sim::registers::{find_register, generate_register_code, registers_for_arch};
use panels::{AiPanelState, IdePanelState, RegPanelState};
use serde_json::{json, Value};
use brodus_sim::{
    simulate_ac, simulate_dc, simulate_mixed_signal,
    simulate_transient, AcResult, DcResult, MixedSignalResult, MixedSignalSession, TransientResult,
};
use std::collections::VecDeque;
use eframe::egui;
use egui::{Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use std::collections::{BTreeMap, HashMap};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Schematic,
    Pcb,
    Pcb3D,
    Simulation,
    Registers,
    EmbeddedIde,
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


/// Maps a node voltage in `[0, vdd]` to a live 3D heat-map color:
/// 0V cool blue -> mid-rail teal/yellow -> Vdd bright orange-red.
fn voltage_to_color(v: f64, vdd: f64) -> Color32 {
    let t = (v / vdd.max(1e-3)).clamp(0.0, 1.0);
    if t <= 0.5 {
        let u = (t * 2.0) as f32;
        let r = (40.0 + (235.0 - 40.0) * u) as u8;
        let g = (130.0 + (225.0 - 130.0) * u) as u8;
        let b = (255.0 + (70.0 - 255.0) * u) as u8;
        Color32::from_rgb(r, g, b)
    } else {
        let u = ((t - 0.5) * 2.0) as f32;
        let r = (235.0 + (255.0 - 235.0) * u) as u8;
        let g = (225.0 + (72.0 - 225.0) * u) as u8;
        let b = (70.0 + (48.0 - 70.0) * u) as u8;
        Color32::from_rgb(r, g, b)
    }
}

/// Hit-tests a 2D pointer position against projected 3D push-button caps, returning the closest match.
fn hit_test_3d_button(pointer: Pos2, buttons: &[(String, Pos2, f32)]) -> Option<String> {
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

#[derive(Clone, Debug)]
struct ProbeSample {
    _t_s: f64,
    values: BTreeMap<String, f64>,
}

struct LiveSimEngine {
    playing: bool,
    speed_multiplier: f32,
    arch: McuArch,
    session: Option<MixedSignalSession>,
    mcu: Option<MultiMcu>,
    sim_time_s: f64,
    step_s: f64,
    max_microsteps_per_frame: usize,
    max_wall_budget_ms: f64,
    anim_phase: f32,
    node_voltages: BTreeMap<String, f64>,
    led_currents_a: BTreeMap<String, f64>,
    button_states: BTreeMap<String, bool>,
    scope_ring: VecDeque<ProbeSample>,
    uart_log: String,
    last_error: Option<String>,
    hit_buttons: Vec<(String, Pos2, f32)>,
}

impl Default for LiveSimEngine {
    fn default() -> Self {
        Self {
            playing: true,
            speed_multiplier: 1.0,
            arch: McuArch::Avr8,
            session: None,
            mcu: None,
            sim_time_s: 0.0,
            step_s: 10e-6,
            max_microsteps_per_frame: 24,
            max_wall_budget_ms: 6.0,
            anim_phase: 0.0,
            node_voltages: BTreeMap::new(),
            led_currents_a: BTreeMap::new(),
            button_states: BTreeMap::new(),
            scope_ring: VecDeque::with_capacity(240),
            uart_log: String::new(),
            last_error: None,
            hit_buttons: Vec::new(),
        }
    }
}

impl LiveSimEngine {
    fn reset(&mut self, project: &Project, program_text: &str) {
        self.sim_time_s = 0.0;
        self.scope_ring.clear();
        self.uart_log.clear();
        self.node_voltages.clear();
        self.led_currents_a.clear();
        self.last_error = None;

        match MultiMcu::from_arch_and_input(self.arch, Some(program_text), 1_000_000.0) {
            Ok(mcu) => self.mcu = Some(mcu),
            Err(e) => {
                self.last_error = Some(e);
                self.mcu = MultiMcu::from_arch_and_input(self.arch, None, 1_000_000.0).ok();
            }
        }
        match MixedSignalSession::new(project, self.step_s) {
            Ok(sess) => self.session = Some(sess),
            Err(e) => {
                self.session = None;
                self.last_error = Some(e.to_string());
            }
        }
    }

    fn switch_arch(&mut self, arch: McuArch, project: &Project) {
        self.arch = arch;
        self.reset(project, arch.default_program());
    }

    fn toggle_button(&mut self, comp_id: &str) {
        let entry = self.button_states.entry(comp_id.to_string()).or_insert(false);
        *entry = !*entry;
        let pressed = *entry;
        if let Some(sess) = &mut self.session {
            sess.set_button_pressed(comp_id, pressed);
        }
        if let Some(mcu) = &mut self.mcu {
            mcu.set_external_pin(1, pressed);
        }
    }

    fn step_once(&mut self) {
        let (Some(sess), Some(mcu)) = (&mut self.session, &mut self.mcu) else {
            return;
        };
        for (bid, &pressed) in &self.button_states {
            sess.set_button_pressed(bid, pressed);
            mcu.set_external_pin(1, pressed);
        }
        match sess.step_multi(mcu) {
            Ok(voltages) => {
                self.sim_time_s = sess.t_s;
                self.led_currents_a = sess.led_currents();
                self.node_voltages = voltages.clone();
                self.scope_ring.push_back(ProbeSample {
                    _t_s: sess.t_s,
                    values: voltages,
                });
                if self.scope_ring.len() > 240 {
                    self.scope_ring.pop_front();
                }
                let raw_uart = mcu.uart_string();
                self.uart_log = if raw_uart.len() > 1024 {
                    raw_uart[raw_uart.len() - 1024..].to_string()
                } else {
                    raw_uart
                };
            }
            Err(e) => {
                self.last_error = Some(e.to_string());
                self.playing = false;
            }
        }
    }

    fn tick_frame(&mut self, dt_s: f32, ctx: &egui::Context) {
        if !self.playing {
            return;
        }
        let start = std::time::Instant::now();
        self.anim_phase = (self.anim_phase + dt_s * 0.65 * self.speed_multiplier.sqrt()).fract();
        let target_steps = ((self.speed_multiplier * 4.0).round() as usize)
            .clamp(1, self.max_microsteps_per_frame);
        for _ in 0..target_steps {
            if start.elapsed().as_secs_f64() * 1000.0 >= self.max_wall_budget_ms {
                break;
            }
            self.step_once();
        }
        ctx.request_repaint();
    }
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
    live_sim: LiveSimEngine,
    reg_panel: RegPanelState,
    ide_panel: IdePanelState,
    ai_panel: AiPanelState,
}

impl Default for BrodusApp {
    fn default() -> Self {
        let proj = Project::demo_mcu_3d_live();
        let cam3d = OrbitCamera3D::for_board(proj.width, proj.height);
        let mut app = Self {
            tab: Tab::Pcb3D,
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
            live_sim: LiveSimEngine::default(),
            reg_panel: RegPanelState::default(),
            ide_panel: IdePanelState::default(),
            ai_panel: AiPanelState::default(),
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
        self.live_sim.reset(&self.project, &self.hex_editor);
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
        // Live 3D Simulation Transport & Multi-MCU Architecture Bar
        ui.horizontal_wrapped(|ui| {
            let play_label = if self.live_sim.playing { "⏸ Pause 3D" } else { "▶ Play Live 3D" };
            if ui.button(play_label).clicked() {
                self.live_sim.playing = !self.live_sim.playing;
            }
            if ui.button("⏭ Step").clicked() {
                self.live_sim.playing = false;
                self.live_sim.step_once();
            }
            if ui.button("↺ Reset").clicked() {
                self.live_sim.reset(&self.project, &self.hex_editor);
            }
            ui.add(
                egui::Slider::new(&mut self.live_sim.speed_multiplier, 0.1..=10.0)
                    .logarithmic(true)
                    .text("Speed"),
            );
            ui.separator();
            let prev_arch = self.live_sim.arch;
            egui::ComboBox::from_id_salt("live_3d_arch")
                .selected_text(self.live_sim.arch.display_name())
                .show_ui(ui, |ui| {
                    for &a in McuArch::all() {
                        ui.selectable_value(&mut self.live_sim.arch, a, a.display_name());
                    }
                });
            if self.live_sim.arch != prev_arch {
                self.hex_editor = self.live_sim.arch.default_program().to_string();
                self.live_sim.reset(&self.project, &self.hex_editor);
            }
            ui.separator();
            let ticks = self.live_sim.mcu.as_ref().map(|m| m.ticks()).unwrap_or(0);
            ui.monospace(format!(
                "t={:.2}ms | ticks={} | Vdd={:.1}V",
                self.live_sim.sim_time_s * 1e3,
                ticks,
                self.live_sim.arch.vdd()
            ));
        });

        let avail = ui.available_size();
        let canvas_h = (avail.y - 86.0).max(220.0);
        let (response, raw_painter) =
            ui.allocate_painter(Vec2::new(avail.x, canvas_h), Sense::click_and_drag());
        let rect = response.rect;
        let painter = raw_painter.with_clip_rect(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(12, 16, 22));

        // Interactive 3D Push-Button click precedence before orbit drag
        let mut clicked_button = false;
        if response.clicked() {
            if let Some(ptr) = response.interact_pointer_pos() {
                if let Some(btn_id) = hit_test_3d_button(ptr, &self.live_sim.hit_buttons) {
                    self.live_sim.toggle_button(&btn_id);
                    clicked_button = true;
                }
            }
        }
        if !clicked_button && response.dragged_by(PointerButton::Primary) {
            let d = response.drag_delta();
            self.cam3d.yaw += d.x as f64 * 0.01;
            self.cam3d.pitch = (self.cam3d.pitch + d.y as f64 * 0.01).clamp(-1.45, 1.45);
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() > 0.1 {
                self.cam3d.distance =
                    (self.cam3d.distance * (1.0 - scroll as f64 * 0.0015)).clamp(25.0, 400.0);
            }
        }
        if response.double_clicked() {
            self.cam3d = OrbitCamera3D::for_board(self.project.width, self.project.height);
        }

        let center = rect.center();
        let vdd = self.live_sim.arch.vdd();
        let mut prims: Vec<Prim3D> = Vec::new();
        self.live_sim.hit_buttons.clear();

        let push_box = |prims: &mut Vec<Prim3D>,
                        cam: &OrbitCamera3D,
                        x0: f64,
                        y0: f64,
                        z0: f64,
                        x1: f64,
                        y1: f64,
                        z1: f64,
                        top_col: Color32,
                        side_col: Color32| {
            let corners = [
                Vec3::new(x0, y0, z0),
                Vec3::new(x1, y0, z0),
                Vec3::new(x1, y1, z0),
                Vec3::new(x0, y1, z0),
                Vec3::new(x0, y0, z1),
                Vec3::new(x1, y0, z1),
                Vec3::new(x1, y1, z1),
                Vec3::new(x0, y1, z1),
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
            Color32::from_rgb(20, 62, 40),
            Color32::from_rgb(130, 118, 68),
        );

        // Live 3D Copper Traces with Voltage Heat-Map & Animated Current-Flow Pulses
        for tr in &self.project.traces {
            let z = if tr.layer == "F.Cu" { 1.66 } else { -0.05 };
            let v_net = self.live_sim.node_voltages.get(&tr.net).copied().unwrap_or(0.0);
            let col = if self.live_sim.node_voltages.is_empty() {
                if tr.layer == "F.Cu" {
                    Color32::from_rgb(235, 110, 90)
                } else {
                    Color32::from_rgb(80, 155, 255)
                }
            } else {
                voltage_to_color(v_net, vdd)
            };
            for w in tr.points.windows(2) {
                if let (Some(a), Some(b)) = (
                    self.cam3d.project(center, Vec3::new(w[0].x, w[0].y, z)),
                    self.cam3d.project(center, Vec3::new(w[1].x, w[1].y, z)),
                ) {
                    prims.push(Prim3D::Line {
                        a: a.screen,
                        b: b.screen,
                        stroke: Stroke::new(2.6_f32, col),
                        depth: (a.depth + b.depth) * 0.5 - 0.1,
                    });
                    // Animated current-flow pulse dots along energized traces
                    if v_net.abs() > 0.25 {
                        for k in 0..2 {
                            let u = ((self.live_sim.anim_phase + k as f32 * 0.5).fract()) as f64;
                            let px = w[0].x + (w[1].x - w[0].x) * u;
                            let py = w[0].y + (w[1].y - w[0].y) * u;
                            if let Some(pp) = self.cam3d.project(center, Vec3::new(px, py, z + 0.06)) {
                                prims.push(Prim3D::Disc {
                                    c: pp.screen,
                                    r: 3.0_f32,
                                    fill: Color32::from_rgba_unmultiplied(255, 250, 195, 220),
                                    depth: pp.depth - 0.16,
                                });
                            }
                        }
                    }
                }
            }
        }

        // 3D Pads, Extruded Component Bodies, Live Glowing LEDs, MCU Pin Indicators & Clickable Push-Buttons
        let mut probe_labels: Vec<(Pos2, String, Color32)> = Vec::new();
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

            let pressed = self.live_sim.button_states.get(&c.id).copied().unwrap_or(false);
            let led_ma = self.live_sim.led_currents_a.get(&c.id).copied().unwrap_or(0.0) * 1000.0;
            let led_bright = (led_ma / 15.0).clamp(0.0, 1.0) as f32;

            let (hw, hh, h_mm, top_col, side_col) = match c.kind {
                ComponentKind::Mcu => (
                    4.5,
                    5.2,
                    4.2,
                    Color32::from_rgb(40, 44, 52),
                    Color32::from_rgb(26, 30, 36),
                ),
                ComponentKind::Led => {
                    let r = (120.0 + 135.0 * led_bright) as u8;
                    let g = (30.0 + 90.0 * led_bright) as u8;
                    let b = (30.0 + 30.0 * led_bright) as u8;
                    (2.2, 2.2, 3.6, Color32::from_rgb(r, g, b), Color32::from_rgb(95, 28, 28))
                }
                ComponentKind::PushButton => {
                    let h = if pressed { 2.4 } else { 3.3 };
                    let cap = if pressed {
                        Color32::from_rgb(75, 225, 145)
                    } else {
                        Color32::from_rgb(220, 85, 75)
                    };
                    (3.0, 3.0, h, cap, Color32::from_rgb(70, 76, 86))
                }
                ComponentKind::OpAmp => (
                    3.2,
                    2.5,
                    3.2,
                    Color32::from_rgb(48, 52, 62),
                    Color32::from_rgb(32, 36, 44),
                ),
                ComponentKind::Capacitor => (
                    2.0,
                    2.0,
                    4.5,
                    Color32::from_rgb(60, 120, 195),
                    Color32::from_rgb(40, 88, 150),
                ),
                ComponentKind::MosfetN | ComponentKind::MosfetP | ComponentKind::BjtNpn => (
                    2.6,
                    2.2,
                    3.8,
                    Color32::from_rgb(56, 60, 70),
                    Color32::from_rgb(36, 40, 48),
                ),
                ComponentKind::Diode => (
                    2.5,
                    1.3,
                    2.4,
                    Color32::from_rgb(195, 75, 55),
                    Color32::from_rgb(140, 50, 38),
                ),
                _ => (
                    3.0,
                    1.4,
                    2.2,
                    Color32::from_rgb(198, 168, 118),
                    Color32::from_rgb(155, 128, 86),
                ),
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

            // Live 3D LED Radial Glow Halo
            if c.kind == ComponentKind::Led {
                if let Some(p) = self.cam3d.project(center, Vec3::new(c.bx, c.by, 1.65 + h_mm + 0.2)) {
                    if led_bright > 0.05 {
                        let base_r = ((2.4 * self.cam3d.fov_scale) / p.depth).clamp(4.0, 20.0) as f32;
                        for (scale, alpha) in [(1.2 + led_bright * 1.1, 130u8), (1.7 + led_bright * 1.9, 65u8), (2.2 + led_bright * 2.8, 28u8)] {
                            prims.push(Prim3D::Disc {
                                c: p.screen,
                                r: base_r * scale,
                                fill: Color32::from_rgba_unmultiplied(
                                    255,
                                    (90.0 + 110.0 * led_bright) as u8,
                                    60,
                                    (alpha as f32 * led_bright) as u8,
                                ),
                                depth: p.depth - 0.4,
                            });
                        }
                    }
                    probe_labels.push((
                        p.screen + Vec2::new(0.0, -18.0),
                        format!("{}: {:.1}mA", c.id, led_ma),
                        Color32::from_rgb(255, 190, 120),
                    ));
                }
            }

            // Live 3D MCU Package Pin State Dots (GPIO 0..7)
            if c.kind == ComponentKind::Mcu {
                let (dir, out, inp) = self
                    .live_sim
                    .mcu
                    .as_ref()
                    .map(|m| (m.gpio_dir(), m.gpio_out(), m.gpio_in()))
                    .unwrap_or((0, 0, 0));
                for bit in 0..8u8 {
                    let left = bit < 4;
                    let idx_side = if left { bit as f64 } else { (7 - bit) as f64 };
                    let px = if left { c.bx - hw - 0.5 } else { c.bx + hw + 0.5 };
                    let py = c.by + (idx_side - 1.5) * 2.4;
                    let mask = 1u8 << bit;
                    let pin_col = if (dir & mask) != 0 {
                        if (out & mask) != 0 {
                            Color32::from_rgb(70, 255, 115) // Output HIGH
                        } else {
                            Color32::from_rgb(55, 95, 165) // Output LOW
                        }
                    } else if (inp & mask) != 0 {
                        Color32::from_rgb(90, 225, 245) // Input HIGH
                    } else {
                        Color32::from_rgb(165, 170, 180) // Hi-Z
                    };
                    if let Some(pp) = self.cam3d.project(center, Vec3::new(px, py, 1.85)) {
                        prims.push(Prim3D::Disc {
                            c: pp.screen,
                            r: 4.0_f32,
                            fill: pin_col,
                            depth: pp.depth - 0.25,
                        });
                    }
                }
                if let Some(p) = self.cam3d.project(center, Vec3::new(c.bx, c.by, 1.65 + h_mm + 1.8)) {
                    probe_labels.push((
                        p.screen + Vec2::new(0.0, -14.0),
                        format!("{} ({})", c.id, self.live_sim.arch.display_name().split(' ').next().unwrap_or("MCU")),
                        Color32::from_rgb(140, 225, 255),
                    ));
                }
            }

            // Register clickable 3D Push-Button hit-circle
            if c.kind == ComponentKind::PushButton {
                if let Some(p) = self.cam3d.project(center, Vec3::new(c.bx, c.by, 1.65 + h_mm)) {
                    let hit_r = ((3.4 * self.cam3d.fov_scale) / p.depth).clamp(14.0, 32.0) as f32;
                    self.live_sim.hit_buttons.push((c.id.clone(), p.screen, hit_r));
                    probe_labels.push((
                        p.screen + Vec2::new(0.0, -16.0),
                        format!("{} [{}]", c.id, if pressed { "PRESSED" } else { "CLICK" }),
                        if pressed { Color32::LIGHT_GREEN } else { Color32::from_rgb(245, 200, 110) },
                    ));
                }
            }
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

        // Floating 3D Probe Badges
        for (pos, label, col) in probe_labels {
            let badge_rect = Rect::from_center_size(pos, Vec2::new((label.len() as f32 * 6.8).max(60.0), 16.0));
            painter.rect_filled(badge_rect, 3.0, Color32::from_rgba_unmultiplied(15, 20, 28, 210));
            painter.text(pos, Align2::CENTER_CENTER, label, FontId::monospace(10.5), col);
        }

        painter.text(
            rect.left_top() + Vec2::new(10.0, 8.0),
            Align2::LEFT_TOP,
            "Live 3D PCB Sim — Drag to orbit | Scroll to zoom | Click 3D buttons | Double-click reset",
            FontId::monospace(11.5),
            Color32::from_rgb(190, 210, 230),
        );

        // Live Footer Strip: Mini-Oscilloscope + Live UART Console
        ui.separator();
        ui.horizontal(|ui| {
            // Mini live oscilloscope
            let (scope_resp, scope_painter) =
                ui.allocate_painter(Vec2::new(260.0, 68.0), Sense::hover());
            let sr = scope_resp.rect;
            scope_painter.rect_filled(sr, 3.0, Color32::from_rgb(10, 14, 18));
            scope_painter.rect_stroke(sr, 3.0, Stroke::new(1.0_f32, Color32::from_rgb(55, 68, 84)));
            if self.live_sim.scope_ring.len() >= 2 {
                let n = self.live_sim.scope_ring.len();
                let mut pts = Vec::with_capacity(n);
                let probe_net = if self.live_sim.node_voltages.contains_key("PB0_OUT") {
                    "PB0_OUT"
                } else {
                    self.live_sim.node_voltages.keys().find(|k| *k != "GND").map(String::as_str).unwrap_or("GND")
                };
                for (i, sample) in self.live_sim.scope_ring.iter().enumerate() {
                    let v = sample.values.get(probe_net).copied().unwrap_or(0.0);
                    let x = sr.left() + 4.0 + (i as f32 / (n - 1) as f32) * (sr.width() - 8.0);
                    let y = sr.bottom() - 6.0 - ((v / vdd.max(1.0)).clamp(0.0, 1.0) as f32) * (sr.height() - 16.0);
                    pts.push(Pos2::new(x, y));
                }
                for w in pts.windows(2) {
                    scope_painter.line_segment([w[0], w[1]], Stroke::new(1.6_f32, Color32::from_rgb(80, 240, 150)));
                }
                scope_painter.text(
                    sr.left_top() + Vec2::new(6.0, 4.0),
                    Align2::LEFT_TOP,
                    format!("LIVE {probe_net}: {:.2}V", self.live_sim.node_voltages.get(probe_net).copied().unwrap_or(0.0)),
                    FontId::monospace(10.0),
                    Color32::from_rgb(160, 245, 190),
                );
            }
            ui.separator();
            ui.vertical(|ui| {
                ui.strong("Live MCU UART Output");
                let tail: String = self
                    .live_sim
                    .uart_log
                    .lines()
                    .rev()
                    .take(3)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join(" | ");
                ui.monospace(if tail.is_empty() { "(waiting for UART...)" } else { &tail });
                if let Some(err) = &self.live_sim.last_error {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
            });
        });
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

    fn ai_context_snapshot(&self) -> String {
        let tab_name = match self.tab {
            Tab::Schematic => "Schematic",
            Tab::Pcb => "PCB Layout",
            Tab::Pcb3D => "Live 3D PCB",
            Tab::Simulation => "Simulation & MCU",
            Tab::Registers => "Animated Registers",
            Tab::EmbeddedIde => "PlatformIO Embedded IDE",
            Tab::Manufacturing => "Manufacturing",
        };
        format!(
            "- Project: {} ({} components, {} wires, {} traces, {} ERC, {} DRC)\n             - Active Tab: {}\n             - Live 3D Sim: {} (playing={}, ticks={}, UART={:?})\n             - IDE Project: {} [env:{}] (active file: {})",
            self.project.title,
            self.project.components.len(),
            self.project.wires.len(),
            self.project.traces.len(),
            self.erc.len(),
            self.drc.len(),
            tab_name,
            self.live_sim.arch.display_name(),
            self.live_sim.playing,
            self.live_sim.mcu.as_ref().map(|m| m.ticks()).unwrap_or(0),
            self.live_sim.mcu.as_ref().map(|m| m.uart_string()).unwrap_or_default(),
            self.ide_panel.project.name,
            self.ide_panel.project.active_env,
            self.ide_panel.active_file
        )
    }

    fn execute_ai_tool(&mut self, call: &ToolCall) -> ToolResult {
        let res: Result<Value, String> = (|| -> Result<Value, String> { match call.name.as_str() {
            "project_inspect" => Ok(json!({
                "title": self.project.title,
                "components": self.project.components.iter().map(|c| json!({"id": c.id, "kind": c.kind.display_name(), "value": c.value})).collect::<Vec<_>>(),
                "wires": self.project.wires.len(),
                "traces": self.project.traces.len(),
                "erc_count": self.erc.len(),
                "drc_count": self.drc.len(),
                "active_mcu": self.live_sim.arch.display_name(),
                "ide_env": self.ide_panel.project.active_env,
            })),
            "project_load_demo" => {
                let demo = call.arguments.get("demo").and_then(|v| v.as_str()).unwrap_or("mcu_3d_live");
                let proj = match demo {
                    "rc_filter" => Project::demo_rc_filter(),
                    "diode_rectifier" => Project::demo_diode_rectifier(),
                    "opamp_inverter" => Project::demo_opamp_inverter(),
                    "mcu_blink_rc" => Project::demo_mcu_blink_rc(),
                    "mosfet_switch" => Project::demo_mosfet_switch(),
                    _ => Project::demo_mcu_3d_live(),
                };
                self.load_demo(proj);
                Ok(json!({ "loaded": demo, "components": self.project.components.len() }))
            }
            "component_add" => {
                let id = call.arguments.get("id").and_then(|v| v.as_str()).unwrap_or("U99").to_string();
                let kind_str = call.arguments.get("kind").and_then(|v| v.as_str()).unwrap_or("resistor");
                let kind = match kind_str.to_ascii_lowercase().as_str() {
                    "r" | "resistor" => ComponentKind::Resistor,
                    "c" | "capacitor" => ComponentKind::Capacitor,
                    "l" | "inductor" => ComponentKind::Inductor,
                    "d" | "diode" => ComponentKind::Diode,
                    "led" => ComponentKind::Led,
                    "sw" | "push_button" | "button" => ComponentKind::PushButton,
                    "bjt" | "bjt_npn" | "npn" => ComponentKind::BjtNpn,
                    "mosfet" | "mosfet_n" | "nmos" => ComponentKind::MosfetN,
                    "mosfet_p" | "pmos" => ComponentKind::MosfetP,
                    "opamp" => ComponentKind::OpAmp,
                    "mcu" => ComponentKind::Mcu,
                    "vsource" | "v" => ComponentKind::DcVoltage,
                    "pulse" => ComponentKind::PulseVoltage,
                    "gnd" | "ground" => ComponentKind::Ground,
                    _ => ComponentKind::Resistor,
                };
                let value = call.arguments.get("value").and_then(|v| v.as_str()).unwrap_or("1k").to_string();
                let x = call.arguments.get("x").and_then(|v| v.as_f64()).unwrap_or(200.0);
                let y = call.arguments.get("y").and_then(|v| v.as_f64()).unwrap_or(160.0);
                let comp = Component {
                    id: id.clone(),
                    kind,
                    value: value.clone(),
                    x,
                    y,
                    angle: 0.0,
                    bx: (x * 0.15).clamp(8.0, self.project.width - 8.0),
                    by: (y * 0.15).clamp(8.0, self.project.height - 8.0),
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                };
                self.history.push(self.project.clone());
                self.project.components.push(comp);
                self.on_project_changed(false);
                Ok(json!({ "added": id, "kind": kind.display_name(), "value": value }))
            }
            "wire_add" => {
                let from = call.arguments.get("from").and_then(|v| v.as_str()).ok_or("Missing 'from'")?.to_string();
                let to = call.arguments.get("to").and_then(|v| v.as_str()).ok_or("Missing 'to'")?.to_string();
                let net = call.arguments.get("net").and_then(|v| v.as_str()).unwrap_or("").to_string();
                self.history.push(self.project.clone());
                let net_opt = if net.is_empty() { None } else { Some(net.clone()) };
                self.project.wires.push(Wire { from: from.clone(), to: to.clone(), net: net_opt });
                self.on_project_changed(false);
                Ok(json!({ "connected": format!("{from} -> {to}"), "net": net }))
            }
            "sim_run_dc" => {
                let dc = simulate_dc(&self.project).map_err(|e| e.to_string())?;
                self.dc_res = Some(dc.clone());
                Ok(json!({ "iterations": dc.iterations, "node_voltages": dc.node_voltages }))
            }
            "sim_live_control" => {
                let action = call.arguments.get("action").and_then(|v| v.as_str()).unwrap_or("play");
                match action {
                    "play" => { self.live_sim.playing = true; self.tab = Tab::Pcb3D; }
                    "pause" => { self.live_sim.playing = false; }
                    "step" => {
                        self.live_sim.step_once();
                    }
                    "reset" => { self.live_sim.reset(&self.project, &self.hex_editor); }
                    "switch_mcu" => {
                        let arch_str = call.arguments.get("arch").and_then(|v| v.as_str()).unwrap_or("arm_cortex_m");
                        let arch = McuArch::from_name(arch_str)?;
                        self.live_sim.switch_arch(arch, &self.project);
                    }
                    "toggle_button" => {
                        let btn = call.arguments.get("button_id").and_then(|v| v.as_str()).unwrap_or("SW1");
                        self.live_sim.toggle_button(btn);
                    }
                    other => return Err(format!("Unknown action '{other}'")),
                }
                Ok(json!({
                    "action": action,
                    "arch": self.live_sim.arch.display_name(),
                    "playing": self.live_sim.playing,
                    "gpio_out": self.live_sim.mcu.as_ref().map(|m| m.gpio_out()).unwrap_or(0),
                    "uart": self.live_sim.mcu.as_ref().map(|m| m.uart_string()).unwrap_or_default(),
                }))
            }
            "pcb_autoroute_and_drc" => {
                let autoroute = call.arguments.get("autoroute").and_then(|v| v.as_bool()).unwrap_or(true);
                if autoroute {
                    self.history.push(self.project.clone());
                    self.last_route = Some(autoroute_project(&mut self.project, 1.0));
                }
                self.on_project_changed(false);
                Ok(json!({
                    "drc_findings": self.drc.len(),
                    "traces": self.project.traces.len(),
                    "routed_nets": self.last_route.as_ref().map(|r| r.routed_nets).unwrap_or(0),
                }))
            }
            "reg_list" => {
                let arch = self.live_sim.arch;
                let regs: Vec<Value> = registers_for_arch(arch)
                    .iter()
                    .map(|r| {
                        let val = self.live_sim.mcu.as_ref().map(|m| m.peek_register(r.addr)).unwrap_or(r.reset_value);
                        json!({"name": r.name, "addr": format!("0x{:08X}", r.addr), "hex": format!("0x{:08X}", val), "category": r.category.label()})
                    })
                    .collect();
                Ok(json!({ "arch": arch.display_name(), "registers": regs }))
            }
            "reg_write" => {
                let target = call.arguments.get("target").and_then(|v| v.as_str()).ok_or("Missing 'target'")?;
                let val = call.arguments.get("value").and_then(|v| v.as_u64()).ok_or("Missing 'value'")? as u32;
                let arch = self.live_sim.arch;
                let reg = find_register(arch, target).ok_or_else(|| format!("Register '{target}' not found for {}", arch.display_name()))?;
                if let Some(mcu) = &mut self.live_sim.mcu {
                    mcu.write_register(reg.addr, val);
                }
                self.live_sim.step_once();
                let mut code_opt = None;
                if call.arguments.get("inject_code").and_then(|v| v.as_bool()).unwrap_or(false) {
                    let snippet = generate_register_code(arch, reg, val);
                    self.ide_panel.insert_code_snippet(&snippet);
                    code_opt = Some(snippet);
                }
                Ok(json!({
                    "register": reg.name,
                    "new_hex": format!("0x{:08X}", self.live_sim.mcu.as_ref().map(|m| m.peek_register(reg.addr)).unwrap_or(0)),
                    "gpio_out": self.live_sim.mcu.as_ref().map(|m| m.gpio_out()).unwrap_or(0),
                    "injected_code": code_opt,
                }))
            }
            "ide_action" => {
                let action = call.arguments.get("action").and_then(|v| v.as_str()).unwrap_or("build");
                match action {
                    "init_board" => {
                        let board = call.arguments.get("board").and_then(|v| v.as_str()).unwrap_or("disco_f407vg");
                        let fw = call.arguments.get("framework").and_then(|v| v.as_str());
                        let proj = scaffold_project(&self.ide_panel.project.name, board, fw, Some(115200))?;
                        self.ide_panel.active_file = if proj.files.contains_key("src/main.cpp") { "src/main.cpp".into() } else { "src/main.c".into() };
                        self.ide_panel.project = proj;
                        self.tab = Tab::EmbeddedIde;
                        Ok(json!({ "initialized_board": board, "env": self.ide_panel.project.active_env }))
                    }
                    "build" => {
                        let b = build_project(&self.ide_panel.project, None);
                        self.ide_panel.last_build = Some(b.clone());
                        Ok(serde_json::to_value(&b).map_err(|e| e.to_string())?)
                    }
                    "check" => {
                        let findings = check_project(&self.ide_panel.project);
                        self.ide_panel.check_findings = findings.clone();
                        Ok(json!({ "count": findings.len(), "findings": findings }))
                    }
                    "test" => {
                        let rep = run_tests(&self.ide_panel.project);
                        self.ide_panel.last_tests = Some(rep.clone());
                        Ok(serde_json::to_value(&rep).map_err(|e| e.to_string())?)
                    }
                    "add_lib" => {
                        let lib = call.arguments.get("lib").and_then(|v| v.as_str()).ok_or("Missing 'lib'")?;
                        let spec = LibrarySpec::parse(lib)?;
                        let env = self.ide_panel.project.active_env.clone();
                        LibraryRegistry::add_to_config(&mut self.ide_panel.project.config, &env, &spec)?;
                        self.ide_panel.project.sync_ini_from_config();
                        Ok(json!({ "added_lib": spec.to_ini_string() }))
                    }
                    "write_file" => {
                        let file = call.arguments.get("file").and_then(|v| v.as_str()).unwrap_or("src/main.c").to_string();
                        let content = call.arguments.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        self.ide_panel.project.files.insert(file.clone(), content);
                        self.ide_panel.active_file = file.clone();
                        Ok(json!({ "written": file }))
                    }
                    other => Err(format!("Unknown ide_action '{other}'")),
                }
            }
            "datasheet_lookup" => {
                let part = call.arguments.get("part").and_then(|v| v.as_str()).ok_or("Missing 'part'")?;
                let pull_live = call.arguments.get("pull_live").and_then(|v| v.as_bool()).unwrap_or(false);
                let url = call.arguments.get("url").and_then(|v| v.as_str());
                let ds = self.ai_panel.datasheets.lookup(part, pull_live, url)?;
                self.ai_panel.ds_selected = Some(ds.clone());
                Ok(serde_json::to_value(&ds).map_err(|e| e.to_string())?)
            }
            "ui_switch_tab" => {
                let t = call.arguments.get("tab").and_then(|v| v.as_str()).unwrap_or("pcb3d");
                self.tab = match t.to_ascii_lowercase().as_str() {
                    "schematic" => Tab::Schematic,
                    "pcb" => Tab::Pcb,
                    "pcb3d" | "3d" => Tab::Pcb3D,
                    "simulation" | "sim" => Tab::Simulation,
                    "registers" | "reg" => Tab::Registers,
                    "ide" | "platformio" => Tab::EmbeddedIde,
                    "manufacturing" | "mfg" => Tab::Manufacturing,
                    _ => Tab::Pcb3D,
                };
                Ok(json!({ "active_tab": t }))
            }
            other => Err(format!("Unknown AI tool '{other}'")),
        } })();

        match res {
            Ok(v) => ToolResult {
                call_id: call.id.clone(),
                name: call.name.clone(),
                output: v,
                is_error: false,
            },
            Err(err) => ToolResult {
                call_id: call.id.clone(),
                name: call.name.clone(),
                output: json!({ "error": err }),
                is_error: true,
            },
        }
    }

    fn poll_ai_worker(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        while let Ok(ev) = self.ai_panel.worker.rx.try_recv() {
            events.push(ev);
        }
        if !events.is_empty() {
            ctx.request_repaint();
        }
        for ev in events {
            match ev {
                AiEvent::Status(st) => {
                    self.ai_panel.status_line = st;
                }
                AiEvent::AssistantText(txt) => {
                    self.ai_panel.messages.push(ChatMessage {
                        role: ChatRole::Assistant,
                        text: txt,
                    });
                }
                AiEvent::RequestTools(calls) => {
                    let mut results = Vec::new();
                    for c in calls {
                        let r = self.execute_ai_tool(&c);
                        let summary = format!(
                            "Executed `{}` -> {}",
                            c.name,
                            if r.is_error { "error" } else { "ok" }
                        );
                        self.ai_panel.messages.push(ChatMessage {
                            role: ChatRole::ToolLog,
                            text: summary,
                        });
                        results.push(r);
                    }
                    let _ = self.ai_panel.worker.tx.send(AiCommand::ToolReply(results));
                }
                AiEvent::Error(err) => {
                    self.ai_panel.messages.push(ChatMessage {
                        role: ChatRole::SystemError,
                        text: err,
                    });
                    self.ai_panel.status_line = "Error — check Provider/BYOK settings.".into();
                }
                AiEvent::TurnFinished => {
                    self.ai_panel.busy = false;
                    self.ai_panel.status_line = "Ready".into();
                }
            }
        }
    }
}

impl eframe::App for BrodusApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_shortcuts(ctx);
        self.poll_ai_worker(ctx);
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);
        if matches!(self.tab, Tab::Pcb3D | Tab::Registers | Tab::EmbeddedIde) {
            self.live_sim.tick_frame(dt, ctx);
        }

        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("BRODUS RUST EDA v{}", env!("CARGO_PKG_VERSION")));
                ui.separator();
                ui.selectable_value(&mut self.tab, Tab::Schematic, "Schematic");
                ui.selectable_value(&mut self.tab, Tab::Pcb, "PCB Layout");
                ui.selectable_value(&mut self.tab, Tab::Pcb3D, "3D PCB View");
                ui.selectable_value(&mut self.tab, Tab::Simulation, "Simulation & MCU");
                ui.selectable_value(&mut self.tab, Tab::Registers, "Registers");
                ui.selectable_value(&mut self.tab, Tab::EmbeddedIde, "Embedded IDE");
                ui.selectable_value(&mut self.tab, Tab::Manufacturing, "Manufacturing");
                ui.separator();
                if ui.button("Live 3D MCU").clicked() {
                    self.load_demo(Project::demo_mcu_3d_live());
                    self.tab = Tab::Pcb3D;
                    self.live_sim.playing = true;
                }
                if ui.button("MOSFET").clicked() {
                    self.load_demo(Project::demo_mosfet_switch());
                }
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
                ui.separator();
                if ui.selectable_label(self.ai_panel.open, "🤖 AI Assistant").clicked() {
                    self.ai_panel.open = !self.ai_panel.open;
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

        if self.ai_panel.open {
            let snapshot = self.ai_context_snapshot();
            egui::SidePanel::right("ai_copilot_dock")
                .resizable(true)
                .default_width(340.0)
                .min_width(280.0)
                .show(ctx, |ui| {
                    self.ai_panel.draw_ui(ui, snapshot);
                });
        }

        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            Tab::Schematic => self.draw_schematic(ui),
            Tab::Pcb => self.draw_pcb(ui),
            Tab::Pcb3D => self.draw_pcb_3d(ui),
            Tab::Simulation => self.draw_simulation(ui),
            Tab::Registers => {
                let mut mutated = false;
                let mut injected = None;
                if let Some(mcu) = &mut self.live_sim.mcu {
                    let out = self.reg_panel.draw(ui, ctx, mcu, dt, false);
                    mutated = out.register_mutated;
                    injected = out.injected_code;
                } else {
                    ui.label("No active MCU session — click 'Live 3D MCU' to initialize.");
                }
                if mutated {
                    self.live_sim.step_once();
                }
                if let Some(code) = injected {
                    self.ide_panel.insert_code_snippet(&code);
                    self.tab = Tab::EmbeddedIde;
                }
            }
            Tab::EmbeddedIde => {
                let mut flash_req = None;
                if let Some(mcu) = &mut self.live_sim.mcu {
                    let out = self.ide_panel.draw(ui, ctx, &mut self.reg_panel, mcu, dt);
                    flash_req = out.flash_to_sim;
                } else {
                    ui.label("No active MCU session — click 'Live 3D MCU' to initialize.");
                }
                let out = panels::IdePanelOutcome { flash_to_sim: flash_req };
                if let Some((arch, prog)) = out.flash_to_sim {
                    self.hex_editor = prog;
                    self.live_sim.arch = arch;
                    self.live_sim.reset(&self.project, &self.hex_editor);
                    self.live_sim.playing = true;
                    self.tab = Tab::Pcb3D;
                }
            }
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

    #[test]
    fn live_3d_voltage_heatmap_and_button_hit_test() {
        let lo = voltage_to_color(0.0, 5.0);
        let hi = voltage_to_color(5.0, 5.0);
        assert!(lo.b() > lo.r(), "0V should be cool blue");
        assert!(hi.r() > hi.b(), "5V should be warm orange-red");

        let btns = vec![
            ("SW1".to_string(), Pos2::new(100.0, 100.0), 18.0_f32),
            ("SW2".to_string(), Pos2::new(112.0, 100.0), 18.0_f32),
        ];
        assert!(hit_test_3d_button(Pos2::new(200.0, 200.0), &btns).is_none());
        assert_eq!(hit_test_3d_button(Pos2::new(102.0, 100.0), &btns).as_deref(), Some("SW1"));
        assert_eq!(hit_test_3d_button(Pos2::new(111.0, 100.0), &btns).as_deref(), Some("SW2"));
    }

    #[test]
    fn live_sim_engine_steps_across_architectures_and_toggles_button() {
        let proj = Project::demo_mcu_3d_live();
        let mut eng = LiveSimEngine::default();
        eng.arch = McuArch::Esp32Rv32;
        eng.reset(&proj, McuArch::Esp32Rv32.default_program());
        for _ in 0..30 {
            eng.step_once();
        }
        assert!(eng.sim_time_s > 0.0);
        assert!(eng.uart_log.contains("ESP\n"));
        assert!(!eng.scope_ring.is_empty());
        eng.toggle_button("SW1");
        assert_eq!(eng.button_states.get("SW1"), Some(&true));
    }

    #[test]
    fn ai_tool_bridge_controls_registers_ide_and_datasheets() {
        let mut app = BrodusApp::default();
        app.live_sim.switch_arch(McuArch::ArmCortexM, &app.project);

        // Toggle GPIOA_MODER + GPIOA_ODR via AI tool and inject C code
        let r1 = app.execute_ai_tool(&ToolCall {
            id: "c1".into(),
            name: "reg_write".into(),
            arguments: json!({"target": "GPIOA_ODR", "value": 1, "inject_code": true}),
        });
        assert!(!r1.is_error);
        assert_eq!(app.live_sim.mcu.as_ref().unwrap().gpio_out() & 1, 1);

        // Run PlatformIO IDE build via AI tool
        let r2 = app.execute_ai_tool(&ToolCall {
            id: "c2".into(),
            name: "ide_action".into(),
            arguments: json!({"action": "build"}),
        });
        assert!(!r2.is_error);
        assert_eq!(r2.output["ok"], true);

        // Pull built-in datasheet via AI tool
        let r3 = app.execute_ai_tool(&ToolCall {
            id: "c3".into(),
            name: "datasheet_lookup".into(),
            arguments: json!({"part": "ESP32-C3", "pull_live": false}),
        });
        assert!(!r3.is_error);
        assert_eq!(r3.output["manufacturer"], "Espressif");

        // Bit animation decay sanity
        let mut anim = panels::BitAnimState::default();
        anim.sample(false);
        anim.sample(true);
        assert_eq!(anim.flip_progress, 1.0);
        assert!(anim.tick(0.016));
        assert!(anim.flip_progress < 1.0);
    }

}
