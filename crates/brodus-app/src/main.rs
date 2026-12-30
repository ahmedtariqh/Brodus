mod panels;
mod panels_v09;
mod pcb_3d;
mod pcb_view;
mod sim_view;
mod symbols;
mod theme;

use brodus_ai::{AiCommand, AiEvent, ChatMessage, ChatRole, ToolCall, ToolResult};
use brodus_core::{
    default_layers, default_layers_4, CheckFinding, Component, ComponentKind, CopperZone, Project,
    Wire,
};
use brodus_ide::{build_project, check_project, run_tests, scaffold_project, LibraryRegistry, LibrarySpec};
use brodus_pcb::{
    autoroute_project, compute_net_lengths, compute_ratsnest, export_centroid_csv,
    export_excellon_drill, export_gerber_layer, export_kicad_pcb, generate_zone_fill, run_drc,
    AutorouteReport, FilledZone, RatsnestAirwire, ShoveStyle,
};
use brodus_sim::mcu::{McuCore, McuSimResult};
use brodus_sim::mcu_multi::{McuArch, MultiMcu};
use brodus_sim::registers::{find_register, generate_register_code, registers_for_arch};
use brodus_sim::{
    simulate_ac, simulate_dc, simulate_mixed_signal, simulate_transient, AcResult, DcResult,
    MixedSignalResult, MixedSignalSession, TransientResult,
};
use eframe::egui::{
    self, Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Rounding, Sense, Stroke, Vec2,
};
use panels::{AiPanelState, IdePanelState, RegPanelState};
use pcb_3d::{draw_3d_viewport, LiveSnapshot3D, OrbitCamera3D, View3DOptions};
use pcb_view::{draw_pcb_workspace, PcbEditorState, PcbTool};
use serde_json::{json, Value};
use sim_view::{draw_simulation_view, SimData, SimViewState};
use std::collections::{BTreeMap, HashMap, VecDeque};
use symbols::{
    component_category, component_hit_half_size, logic_dot_color, paint_component_labels,
    paint_device_preview, paint_sheet_frame, paint_symbol, resolve_pin_voltages,
    schematic_pin_offsets, SchColors,
};
use theme::{
    app_icon_rgba, apply_theme, badge_chip, icon_button, layer_color, CadIcon, Palette,
    SchematicTheme, SolderMask,
};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Schematic,
    Pcb,
    Pcb3D,
    Simulation,
    Registers,
    EmbeddedIde,
    SaturnPcb,
    RtosSim,
    Manufacturing,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum EditorTool {
    Select,
    Wire,
    Place(ComponentKind),
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum LeftTab {
    Project,
    Devices,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum BottomTab {
    Messages,
    Erc,
    Drc,
    Uart,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Units {
    Mm,
    Mil,
}

impl Units {
    fn label(self) -> &'static str {
        match self {
            Self::Mm => "mm",
            Self::Mil => "mil",
        }
    }

    fn fmt(self, mm: f64) -> String {
        match self {
            Self::Mm => format!("{mm:.2} mm"),
            Self::Mil => format!("{:.1} mil", mm * 39.3701),
        }
    }
}

#[derive(Clone, Copy)]
struct Viewport2D {
    pan: Vec2,
    zoom: f32,
}

impl Default for Viewport2D {
    fn default() -> Self {
        Self {
            pan: Vec2::new(120.0, 90.0),
            zoom: 1.5,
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

fn delete_component_with_wires(project: &mut Project, id: &str) {
    let prefix = format!("{id}:");
    project.components.retain(|c| c.id != id);
    project
        .wires
        .retain(|w| !w.from.starts_with(&prefix) && !w.to.starts_with(&prefix));
}

fn rename_component_with_wires(project: &mut Project, old_id: &str, new_id: &str) -> bool {
    let trimmed = new_id.trim();
    if trimmed.is_empty()
        || trimmed == old_id
        || project.components.iter().any(|c| c.id == trimmed)
    {
        return false;
    }
    let old_prefix = format!("{old_id}:");
    let new_prefix = format!("{trimmed}:");
    if let Some(c) = project.components.iter_mut().find(|c| c.id == old_id) {
        c.id = trimmed.to_string();
    } else {
        return false;
    }
    for w in &mut project.wires {
        if let Some(rest) = w.from.strip_prefix(&old_prefix) {
            w.from = format!("{new_prefix}{rest}");
        }
        if let Some(rest) = w.to.strip_prefix(&old_prefix) {
            w.to = format!("{new_prefix}{rest}");
        }
    }
    true
}

#[derive(Clone, Debug)]
struct ProbeSample {
    _t_s: f64,
    _values: BTreeMap<String, f64>,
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
    scope_values_cache: VecDeque<BTreeMap<String, f64>>,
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
            max_wall_budget_ms: 5.0,
            anim_phase: 0.0,
            node_voltages: BTreeMap::new(),
            led_currents_a: BTreeMap::new(),
            button_states: BTreeMap::new(),
            scope_ring: VecDeque::with_capacity(240),
            scope_values_cache: VecDeque::with_capacity(240),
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
        self.scope_values_cache.clear();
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
                    _values: voltages.clone(),
                });
                self.scope_values_cache.push_back(voltages);
                if self.scope_ring.len() > 240 {
                    self.scope_ring.pop_front();
                }
                if self.scope_values_cache.len() > 240 {
                    self.scope_values_cache.pop_front();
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
    sch_theme: SchematicTheme,
    show_pin_probes: bool,
    sch_grid: f64,
    sch_pending_fit: bool,
    place_angle: f64,
    sch_cursor_world: Option<(f64, f64)>,
    active_sheet: String,
    custom_sheets: Vec<String>,

    left_open: bool,
    left_tab: LeftTab,
    right_open: bool,
    bottom_open: bool,
    bottom_tab: BottomTab,
    units: Units,

    nav_filter: String,
    device_search: String,
    device_category: String,
    device_preview_kind: ComponentKind,

    project: Project,
    history: HistoryStack,
    selected_id: Option<String>,
    selected_wire: Option<usize>,
    rename_buf: String,
    rename_for: String,
    wire_start_pin: Option<String>,
    new_param_key: String,
    new_param_val: String,

    sch_view: Viewport2D,
    pcb_state: PcbEditorState,
    cam3d: OrbitCamera3D,
    opts3d: View3DOptions,
    sim_state: SimViewState,

    project_rev: u64,
    cached_ratsnest: Vec<RatsnestAirwire>,
    cached_zones: Vec<FilledZone>,
    cached_net_lengths: BTreeMap<String, f64>,
    erc: Vec<CheckFinding>,
    drc: Vec<CheckFinding>,
    last_route: Option<AutorouteReport>,
    messages: Vec<(String, String)>, // (severity, text)
    status_line: String,

    dc_res: Option<DcResult>,
    tran_res: Option<TransientResult>,
    ac_res: Option<AcResult>,
    mcu_res: Option<McuSimResult>,
    mixed_res: Option<MixedSignalResult>,
    hex_editor: String,
    sim_error: Option<String>,

    export_kind: usize,
    export_gerber_layer: String,
    cached_export: (usize, String, u64, String),
    json_import_status: String,

    show_file_modal: Option<bool>, // Some(true)=Save, Some(false)=Open
    file_path_buf: String,
    show_shortcuts_modal: bool,
    show_about_modal: bool,

    live_sim: LiveSimEngine,
    reg_panel: RegPanelState,
    ide_panel: IdePanelState,
    ai_panel: AiPanelState,
    saturn_panel: panels_v09::SaturnPanelState,
    rtos_panel: panels_v09::RtosPanelState,
}

impl Default for BrodusApp {
    fn default() -> Self {
        let proj = Project::demo_mcu_3d_live();
        let cam3d = OrbitCamera3D::for_board(proj.width, proj.height);
        let default_path = std::env::current_dir()
            .map(|p| p.join("brodus_project.json").display().to_string())
            .unwrap_or_else(|_| "brodus_project.json".into());
        let mut app = Self {
            tab: Tab::Schematic,
            tool: EditorTool::Select,
            sch_theme: SchematicTheme::AltiumDark,
            show_pin_probes: true,
            sch_grid: 10.0,
            sch_pending_fit: true,
            place_angle: 0.0,
            sch_cursor_world: None,
            active_sheet: "Main".into(),
            custom_sheets: vec!["Main".into()],

            left_open: true,
            left_tab: LeftTab::Project,
            right_open: true,
            bottom_open: true,
            bottom_tab: BottomTab::Messages,
            units: Units::Mm,

            nav_filter: String::new(),
            device_search: String::new(),
            device_category: "All".into(),
            device_preview_kind: ComponentKind::Resistor,

            project: proj,
            history: HistoryStack::default(),
            selected_id: None,
            selected_wire: None,
            rename_buf: String::new(),
            rename_for: String::new(),
            wire_start_pin: None,
            new_param_key: String::new(),
            new_param_val: String::new(),

            sch_view: Viewport2D::default(),
            pcb_state: PcbEditorState::default(),
            cam3d,
            opts3d: View3DOptions::default(),
            sim_state: SimViewState::default(),

            project_rev: 0,
            cached_ratsnest: Vec::new(),
            cached_zones: Vec::new(),
            cached_net_lengths: BTreeMap::new(),
            erc: Vec::new(),
            drc: Vec::new(),
            last_route: None,
            messages: Vec::new(),
            status_line: "Ready — F1 Schematic, 2 PCB, 3 3D View, 4 Instruments, F12 Play/Pause Live Sim".into(),

            dc_res: None,
            tran_res: None,
            ac_res: None,
            mcu_res: None,
            mixed_res: None,
            hex_editor: McuCore::demo_avr_hex().to_string(),
            sim_error: None,

            export_kind: 0,
            export_gerber_layer: "F.Cu".into(),
            cached_export: (99, String::new(), 0, String::new()),
            json_import_status: String::new(),

            show_file_modal: None,
            file_path_buf: default_path,
            show_shortcuts_modal: false,
            show_about_modal: false,

            live_sim: LiveSimEngine::default(),
            reg_panel: RegPanelState::default(),
            ide_panel: IdePanelState::default(),
            ai_panel: AiPanelState::default(),
            saturn_panel: panels_v09::SaturnPanelState::default(),
            rtos_panel: panels_v09::RtosPanelState::default(),
        };
        app.log_msg("info", "Loaded demo project: Multi-MCU Live 3D Board (4-layer PCB + AVR8 MCU).");
        app.on_project_changed(true);
        app
    }
}

impl BrodusApp {
    fn log_msg(&mut self, sev: &str, text: impl Into<String>) {
        let msg = text.into();
        self.status_line = msg.clone();
        self.messages.push((sev.to_string(), msg));
        if self.messages.len() > 200 {
            self.messages.remove(0);
        }
    }

    fn new_empty_project(&mut self) {
        self.history.push(self.project.clone());
        self.project = Project {
            version: 2,
            title: "Untitled Board".into(),
            width: 60.0,
            height: 40.0,
            clearance: 0.25,
            min_width: 0.25,
            layers: default_layers(),
            components: vec![Component {
                id: "G1".into(),
                kind: ComponentKind::Ground,
                value: String::new(),
                x: 240.0,
                y: 260.0,
                angle: 0.0,
                bx: 10.0,
                by: 30.0,
                board_angle: 0.0,
                sheet: "Main".into(),
                dnp: false,
                parameters: BTreeMap::new(),
            }],
            wires: vec![],
            traces: vec![],
            vias: vec![],
            zones: vec![],
            rules: Default::default(),
        };
        self.reset_after_load("Created new empty project.");
    }

    fn load_demo(&mut self, proj: Project) {
        let title = proj.title.clone();
        self.history.push(self.project.clone());
        self.project = proj;
        self.reset_after_load(&format!("Loaded project: {title}"));
    }

    fn reset_after_load(&mut self, msg: &str) {
        self.cam3d = OrbitCamera3D::for_board(self.project.width, self.project.height);
        self.pcb_state.sync_layers(&self.project.layers);
        self.pcb_state.pending_fit = true;
        self.pcb_state.selected_trace = None;
        self.pcb_state.route_start = None;
        self.pcb_state.highlighted_net = None;
        self.sch_pending_fit = true;
        self.active_sheet = "Main".into();
        self.custom_sheets = vec!["Main".into()];
        self.selected_id = None;
        self.selected_wire = None;
        self.wire_start_pin = None;
        self.last_route = None;
        self.log_msg("info", msg);
        self.on_project_changed(true);
    }

    fn on_project_changed(&mut self, run_sim: bool) {
        self.project_rev += 1;
        self.erc = self.project.run_erc();
        self.drc = run_drc(&self.project);
        self.cached_ratsnest = compute_ratsnest(&self.project);
        self.cached_net_lengths = compute_net_lengths(&self.project);
        self.cached_zones = self
            .project
            .zones
            .iter()
            .map(|z| generate_zone_fill(&self.project, z, 1.0))
            .collect();
        self.pcb_state.sync_layers(&self.project.layers);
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
                if self.project.components.iter().any(|c| c.kind == ComponentKind::Mcu) {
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
        self.log_msg(
            if self.sim_error.is_some() { "warn" } else { "info" },
            if let Some(e) = &self.sim_error {
                format!("Simulation finished with error: {e}")
            } else {
                "DC, Transient, AC Bode & MCU simulations completed.".into()
            },
        );
    }

    fn fit_schematic(&mut self, rect: Rect) {
        if self.project.components.is_empty() {
            self.sch_view = Viewport2D::default();
            return;
        }
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for c in &self.project.components {
            min_x = min_x.min(c.x - 56.0);
            min_y = min_y.min(c.y - 52.0);
            max_x = max_x.max(c.x + 56.0);
            max_y = max_y.max(c.y + 52.0);
        }
        let span_x = (max_x - min_x).max(120.0) as f32;
        let span_y = (max_y - min_y).max(100.0) as f32;
        let zx = (rect.width() * 0.72) / span_x;
        let zy = (rect.height() * 0.72) / span_y;
        let zoom = zx.min(zy).clamp(0.55, 2.6);
        let cx = ((min_x + max_x) * 0.5) as f32;
        let cy = ((min_y + max_y) * 0.5) as f32;
        self.sch_view.zoom = zoom;
        self.sch_view.pan = Vec2::new(rect.width() * 0.5 - cx * zoom, rect.height() * 0.5 - cy * zoom);
    }

    fn trigger_autoroute(&mut self) {
        self.history.push(self.project.clone());
        let rep = autoroute_project(&mut self.project, 1.0);
        self.log_msg(
            if rep.unrouted_nets == 0 { "info" } else { "warn" },
            format!(
                "Autoroute complete: {} routed, {} unrouted, {} via(s), {:.1} mm copper.",
                rep.routed_nets, rep.unrouted_nets, rep.total_vias, rep.total_length_mm
            ),
        );
        self.last_route = Some(rep);
        self.on_project_changed(false);
    }

    fn add_gnd_pour(&mut self, layer: &str) {
        self.history.push(self.project.clone());
        self.project.zones.push(CopperZone {
            net: "GND".into(),
            layer: layer.into(),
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
        self.log_msg("info", format!("Added GND copper pour zone on {layer}."));
    }

    fn duplicate_selected(&mut self) {
        if let Some(sel) = self.selected_id.clone() {
            if let Some(orig) = self.project.components.iter().find(|c| c.id == sel).cloned() {
                self.history.push(self.project.clone());
                let new_id = self.project.next_refdes(orig.kind);
                let mut copy = orig;
                copy.id = new_id.clone();
                copy.x += 40.0;
                copy.y += 40.0;
                copy.bx = (copy.bx + 6.0).clamp(3.0, self.project.width - 3.0);
                copy.by = (copy.by + 6.0).clamp(3.0, self.project.height - 3.0);
                self.project.components.push(copy);
                self.selected_id = Some(new_id.clone());
                self.on_project_changed(false);
                self.log_msg("info", format!("Duplicated {sel} -> {new_id}"));
            }
        }
    }

    fn rotate_selected(&mut self) {
        if matches!(self.tool, EditorTool::Place(_)) {
            self.place_angle = (self.place_angle + 90.0) % 360.0;
            return;
        }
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

    fn delete_selected(&mut self) {
        if let Some(sel) = self.selected_id.take() {
            self.history.push(self.project.clone());
            delete_component_with_wires(&mut self.project, &sel);
            self.on_project_changed(false);
            self.log_msg("info", format!("Deleted component {sel} and attached wires."));
        } else if let Some(wi) = self.selected_wire.take() {
            if wi < self.project.wires.len() {
                self.history.push(self.project.clone());
                self.project.wires.remove(wi);
                self.on_project_changed(false);
                self.log_msg("info", "Deleted wire.");
            }
        } else if let Some(ti) = self.pcb_state.selected_trace.take() {
            if ti < self.project.traces.len() {
                self.history.push(self.project.clone());
                self.project.traces.remove(ti);
                self.on_project_changed(false);
                self.log_msg("info", "Deleted trace.");
            }
        }
    }

    fn cross_probe_focus(&mut self, comp_id: &str) {
        self.selected_id = Some(comp_id.to_string());
        if let Some(c) = self.project.components.iter().find(|c| c.id == comp_id) {
            if self.tab == Tab::Schematic {
                // Keep zoomed nicely; pan slightly if far
                let _ = (c.x, c.y);
            } else if self.tab == Tab::Pcb {
                self.pcb_state.center_on(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 560.0)), c.bx, c.by);
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let undo = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Z) && !i.modifiers.shift);
        let redo = ctx.input(|i| {
            i.modifiers.command && (i.key_pressed(Key::Y) || (i.key_pressed(Key::Z) && i.modifiers.shift))
        });
        if undo && self.history.undo(&mut self.project) {
            self.on_project_changed(false);
            self.status_line = "Undid last change.".into();
        }
        if redo && self.history.redo(&mut self.project) {
            self.on_project_changed(false);
            self.status_line = "Redid change.".into();
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::S)) {
            self.show_file_modal = Some(true);
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::O)) {
            self.show_file_modal = Some(false);
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::D)) {
            self.duplicate_selected();
        }
        if ctx.input(|i| i.key_pressed(Key::F1) || (!i.modifiers.any() && i.key_pressed(Key::Num1))) {
            self.tab = Tab::Schematic;
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::Num2)) {
            self.tab = Tab::Pcb;
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::Num3)) {
            self.tab = Tab::Pcb3D;
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::Num4)) {
            self.tab = Tab::Simulation;
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::Num5)) {
            self.tab = Tab::Registers;
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::Num6)) {
            self.tab = Tab::EmbeddedIde;
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::Num7)) {
            self.tab = Tab::Manufacturing;
        }
        if ctx.input(|i| i.key_pressed(Key::F12)) {
            self.live_sim.playing = !self.live_sim.playing;
        }
        if ctx.input(|i| i.key_pressed(Key::F10)) {
            self.live_sim.playing = false;
            self.live_sim.step_once();
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::W)) {
            self.tab = Tab::Schematic;
            self.tool = EditorTool::Wire;
            self.wire_start_pin = None;
            self.status_line = "Wire tool — click pin to start, click pin to connect, Esc to cancel".into();
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::P)) {
            self.left_open = true;
            self.left_tab = LeftTab::Devices;
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::T) && self.tab == Tab::Pcb) {
            self.pcb_state.tool = PcbTool::Route;
            self.status_line = "Interactive Push-Shove Route — click pad or board, Esc to cancel".into();
        }
        if ctx.input(|i| !i.modifiers.any() && i.key_pressed(Key::V) && self.tab == Tab::Pcb) {
            self.pcb_state.tool = PcbTool::Via;
        }
        if ctx.input(|i| i.modifiers.shift && i.key_pressed(Key::S) && self.tab == Tab::Pcb) {
            self.pcb_state.single_layer_mode = !self.pcb_state.single_layer_mode;
        }
        if ctx.input(|i| !i.modifiers.any() && (i.key_pressed(Key::F) || i.key_pressed(Key::Home))) {
            match self.tab {
                Tab::Schematic => self.sch_pending_fit = true,
                Tab::Pcb => self.pcb_state.pending_fit = true,
                Tab::Pcb3D => self.cam3d = OrbitCamera3D::for_board(self.project.width, self.project.height),
                _ => {}
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.tool = EditorTool::Select;
            self.pcb_state.tool = PcbTool::Select;
            self.wire_start_pin = None;
            self.pcb_state.route_start = None;
            self.pcb_state.keepout_start = None;
        }
        if ctx.input(|i| !i.modifiers.any() && (i.key_pressed(Key::R) || i.key_pressed(Key::Space))) {
            self.rotate_selected();
        }
        if ctx.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) {
            self.delete_selected();
        }
    }

    // =========================================================================
    // Menu Bar (Altium / Proteus style)
    // =========================================================================
    fn draw_menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::menu::bar(ui, |ui| {
            // Subtle Brand mark
            ui.label(egui::RichText::new("BRODUS").strong().color(Palette::ACCENT_HI).size(12.5));
            ui.separator();

            ui.menu_button("File", |ui| {
                if ui.button("New Empty Project").clicked() {
                    self.new_empty_project();
                    ui.close_menu();
                }
                ui.menu_button("Open Demo Project", |ui| {
                    if ui.button("Multi-MCU Live 3D Board").clicked() {
                        self.load_demo(Project::demo_mcu_3d_live());
                        ui.close_menu();
                    }
                    if ui.button("NMOS Common-Source Switch").clicked() {
                        self.load_demo(Project::demo_mosfet_switch());
                        ui.close_menu();
                    }
                    if ui.button("RC Pulse Filter").clicked() {
                        self.load_demo(Project::demo_rc_filter());
                        ui.close_menu();
                    }
                    if ui.button("Silicon Diode Rectifier").clicked() {
                        self.load_demo(Project::demo_diode_rectifier());
                        ui.close_menu();
                    }
                    if ui.button("Inverting Op-Amp (-10x)").clicked() {
                        self.load_demo(Project::demo_opamp_inverter());
                        ui.close_menu();
                    }
                    if ui.button("AVR MCU Mixed-Signal RC").clicked() {
                        self.load_demo(Project::demo_mcu_blink_rc());
                        ui.close_menu();
                    }
                });
                ui.separator();
                if ui.add(egui::Button::new("Open JSON...").shortcut_text("Ctrl+O")).clicked() {
                    self.show_file_modal = Some(false);
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("Save JSON...").shortcut_text("Ctrl+S")).clicked() {
                    self.show_file_modal = Some(true);
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Fabrication Outputs...").clicked() {
                    self.tab = Tab::Manufacturing;
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Exit").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });

            ui.menu_button("Edit", |ui| {
                if ui.add(egui::Button::new("Undo").shortcut_text("Ctrl+Z")).clicked() {
                    if self.history.undo(&mut self.project) {
                        self.on_project_changed(false);
                    }
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("Redo").shortcut_text("Ctrl+Y")).clicked() {
                    if self.history.redo(&mut self.project) {
                        self.on_project_changed(false);
                    }
                    ui.close_menu();
                }
                ui.separator();
                if ui.add(egui::Button::new("Rotate Selected").shortcut_text("Space")).clicked() {
                    self.rotate_selected();
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("Duplicate").shortcut_text("Ctrl+D")).clicked() {
                    self.duplicate_selected();
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("Delete").shortcut_text("Del")).clicked() {
                    self.delete_selected();
                    ui.close_menu();
                }
            });

            ui.menu_button("View", |ui| {
                if ui.add(egui::Button::new("Schematic (Main.SchDoc)").shortcut_text("1")).clicked() {
                    self.tab = Tab::Schematic;
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("PCB Layout (Board.PcbDoc)").shortcut_text("2")).clicked() {
                    self.tab = Tab::Pcb;
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("3D Board View").shortcut_text("3")).clicked() {
                    self.tab = Tab::Pcb3D;
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("Analysis & Scopes").shortcut_text("4")).clicked() {
                    self.tab = Tab::Simulation;
                    ui.close_menu();
                }
                ui.separator();
                if ui.add(egui::Button::new("Fit Document").shortcut_text("F")).clicked() {
                    match self.tab {
                        Tab::Schematic => self.sch_pending_fit = true,
                        Tab::Pcb => self.pcb_state.pending_fit = true,
                        Tab::Pcb3D => self.cam3d = OrbitCamera3D::for_board(self.project.width, self.project.height),
                        _ => {}
                    }
                    ui.close_menu();
                }
                ui.menu_button("Schematic Theme", |ui| {
                    ui.selectable_value(&mut self.sch_theme, SchematicTheme::AltiumDark, "Altium Dark");
                    ui.selectable_value(&mut self.sch_theme, SchematicTheme::ProteusLight, "Proteus Light Paper");
                });
                ui.menu_button("Units", |ui| {
                    ui.selectable_value(&mut self.units, Units::Mm, "Metric (mm)");
                    ui.selectable_value(&mut self.units, Units::Mil, "Imperial (mil)");
                });
                ui.separator();
                ui.checkbox(&mut self.show_pin_probes, "Live Pin Logic Probes (Proteus)");
                ui.checkbox(&mut self.pcb_state.single_layer_mode, "PCB Single-Layer Mode (Shift+S)");
            });

            ui.menu_button("Place", |ui| {
                if ui.add(egui::Button::new("Wire").shortcut_text("W")).clicked() {
                    self.tab = Tab::Schematic;
                    self.tool = EditorTool::Wire;
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("Device Picker...").shortcut_text("P")).clicked() {
                    self.left_open = true;
                    self.left_tab = LeftTab::Devices;
                    ui.close_menu();
                }
                ui.separator();
                for cat in ["Passives", "Semiconductors", "ICs & MCUs", "Sources", "Power & Misc"] {
                    ui.menu_button(cat, |ui| {
                        for &kind in ComponentKind::all() {
                            if component_category(kind) == cat && ui.button(kind.display_name()).clicked() {
                                self.tab = Tab::Schematic;
                                self.tool = EditorTool::Place(kind);
                                self.device_preview_kind = kind;
                                ui.close_menu();
                            }
                        }
                    });
                }
                ui.separator();
                if ui.add(egui::Button::new("PCB Track (Push-Shove)").shortcut_text("T")).clicked() {
                    self.tab = Tab::Pcb;
                    self.pcb_state.tool = PcbTool::Route;
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("PCB Via").shortcut_text("V")).clicked() {
                    self.tab = Tab::Pcb;
                    self.pcb_state.tool = PcbTool::Via;
                    ui.close_menu();
                }
                if ui.button("PCB Keep-Out Zone").clicked() {
                    self.tab = Tab::Pcb;
                    self.pcb_state.tool = PcbTool::Keepout;
                    ui.close_menu();
                }
            });

            ui.menu_button("Design", |ui| {
                if ui.button("Run Electrical Rules Check (ERC)").clicked() {
                    self.erc = self.project.run_erc();
                    self.bottom_open = true;
                    self.bottom_tab = BottomTab::Erc;
                    self.log_msg("info", format!("ERC finished: {} finding(s).", self.erc.len()));
                    ui.close_menu();
                }
                if ui.button("Run Design Rules Check (DRC)").clicked() {
                    self.drc = run_drc(&self.project);
                    self.bottom_open = true;
                    self.bottom_tab = BottomTab::Drc;
                    self.log_msg("info", format!("DRC finished: {} finding(s).", self.drc.len()));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("2-Layer Stackup (F.Cu / B.Cu)").clicked() {
                    self.project.layers = default_layers();
                    self.on_project_changed(false);
                    ui.close_menu();
                }
                if ui.button("4-Layer Stackup (F / In1 / In2 / B)").clicked() {
                    self.project.layers = default_layers_4();
                    self.on_project_changed(false);
                    ui.close_menu();
                }
            });

            ui.menu_button("Route", |ui| {
                if ui.add(egui::Button::new("Interactive Push-and-Shove").shortcut_text("T")).clicked() {
                    self.tab = Tab::Pcb;
                    self.pcb_state.tool = PcbTool::Route;
                    ui.close_menu();
                }
                if ui.button("Autoroute All Nets (A*)").clicked() {
                    self.trigger_autoroute();
                    self.tab = Tab::Pcb;
                    ui.close_menu();
                }
                if ui.button("Add GND Copper Pour (B.Cu)").clicked() {
                    self.add_gnd_pour("B.Cu");
                    self.tab = Tab::Pcb;
                    ui.close_menu();
                }
                if ui.button("Add GND Copper Pour (F.Cu)").clicked() {
                    self.add_gnd_pour("F.Cu");
                    self.tab = Tab::Pcb;
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Clear All Traces & Vias").clicked() {
                    self.history.push(self.project.clone());
                    self.project.traces.clear();
                    self.project.vias.clear();
                    self.on_project_changed(false);
                    self.log_msg("info", "Cleared all traces and vias.");
                    ui.close_menu();
                }
            });

            ui.menu_button("Simulate", |ui| {
                if ui.add(egui::Button::new(if self.live_sim.playing { "Pause Live Sim" } else { "Run Live Sim" }).shortcut_text("F12")).clicked() {
                    self.live_sim.playing = !self.live_sim.playing;
                    ui.close_menu();
                }
                if ui.add(egui::Button::new("Step Once").shortcut_text("F10")).clicked() {
                    self.live_sim.playing = false;
                    self.live_sim.step_once();
                    ui.close_menu();
                }
                if ui.button("Reset Live Sim").clicked() {
                    self.live_sim.reset(&self.project, &self.hex_editor);
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Run DC / Tran / AC Bode / MCU").clicked() {
                    self.run_simulations();
                    self.tab = Tab::Simulation;
                    ui.close_menu();
                }
                ui.menu_button("MCU Architecture", |ui| {
                    for &arch in McuArch::all() {
                        if ui.selectable_label(self.live_sim.arch == arch, arch.display_name()).clicked() {
                            self.hex_editor = arch.default_program().to_string();
                            self.live_sim.switch_arch(arch, &self.project);
                            ui.close_menu();
                        }
                    }
                });
            });

            ui.menu_button("Tools", |ui| {
                if ui.button("Hardware Registers Configurator").clicked() {
                    self.tab = Tab::Registers;
                    ui.close_menu();
                }
                if ui.button("PlatformIO Embedded IDE").clicked() {
                    self.tab = Tab::EmbeddedIde;
                    ui.close_menu();
                }
                if ui.button("AI Copilot & Datasheets").clicked() {
                    self.ai_panel.open = !self.ai_panel.open;
                    ui.close_menu();
                }
            });

            ui.menu_button("Window", |ui| {
                ui.checkbox(&mut self.left_open, "Projects / Devices Panel");
                ui.checkbox(&mut self.right_open, "Properties Inspector");
                ui.checkbox(&mut self.bottom_open, "Messages / ERC / DRC");
                ui.checkbox(&mut self.ai_panel.open, "AI Copilot Dock");
                ui.separator();
                if ui.button("Reset Workspace Layout").clicked() {
                    self.left_open = true;
                    self.right_open = true;
                    self.bottom_open = true;
                    self.ai_panel.open = false;
                    ui.close_menu();
                }
            });

            ui.menu_button("Help", |ui| {
                if ui.button("Keyboard Shortcuts...").clicked() {
                    self.show_shortcuts_modal = true;
                    ui.close_menu();
                }
                if ui.button("About Brodus EDA").clicked() {
                    self.show_about_modal = true;
                    ui.close_menu();
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.small(egui::RichText::new(&self.project.title).color(Palette::TEXT_SEC));
            });
        });
    }

    // =========================================================================
    // Single-Row Contextual CAD Toolbar
    // =========================================================================
    fn draw_toolbar_clean(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if icon_button(ui, CadIcon::New, false, None, "New Empty Project").clicked() {
                self.new_empty_project();
            }
            if icon_button(ui, CadIcon::Open, false, None, "Open JSON (Ctrl+O)").clicked() {
                self.show_file_modal = Some(false);
            }
            if icon_button(ui, CadIcon::Save, false, None, "Save JSON (Ctrl+S)").clicked() {
                self.show_file_modal = Some(true);
            }
            ui.separator();
            if icon_button(ui, CadIcon::Undo, false, None, "Undo (Ctrl+Z)").clicked()
                && self.history.undo(&mut self.project)
            {
                self.on_project_changed(false);
            }
            if icon_button(ui, CadIcon::Redo, false, None, "Redo (Ctrl+Y)").clicked()
                && self.history.redo(&mut self.project)
            {
                self.on_project_changed(false);
            }
            ui.separator();
            if icon_button(ui, CadIcon::ZoomOut, false, None, "Zoom Out").clicked() {
                match self.tab {
                    Tab::Schematic => self.sch_view.zoom = (self.sch_view.zoom * 0.85).clamp(0.4, 4.5),
                    Tab::Pcb => self.pcb_state.view.zoom = (self.pcb_state.view.zoom * 0.85).clamp(1.5, 48.0),
                    Tab::Pcb3D => self.cam3d.distance = (self.cam3d.distance * 1.15).clamp(20.0, 420.0),
                    _ => {}
                }
            }
            if icon_button(ui, CadIcon::ZoomIn, false, None, "Zoom In").clicked() {
                match self.tab {
                    Tab::Schematic => self.sch_view.zoom = (self.sch_view.zoom * 1.18).clamp(0.4, 4.5),
                    Tab::Pcb => self.pcb_state.view.zoom = (self.pcb_state.view.zoom * 1.18).clamp(1.5, 48.0),
                    Tab::Pcb3D => self.cam3d.distance = (self.cam3d.distance * 0.86).clamp(20.0, 420.0),
                    _ => {}
                }
            }
            if icon_button(ui, CadIcon::Fit, false, None, "Fit Document (F)").clicked() {
                match self.tab {
                    Tab::Schematic => self.sch_pending_fit = true,
                    Tab::Pcb => self.pcb_state.pending_fit = true,
                    Tab::Pcb3D => self.cam3d = OrbitCamera3D::for_board(self.project.width, self.project.height),
                    _ => {}
                }
            }
            ui.separator();

            match self.tab {
                Tab::Schematic => {
                    if icon_button(ui, CadIcon::Select, self.tool == EditorTool::Select, None, "Select / Drag (Esc)").clicked() {
                        self.tool = EditorTool::Select;
                        self.wire_start_pin = None;
                    }
                    if icon_button(ui, CadIcon::Wire, self.tool == EditorTool::Wire, Some(Palette::OK), "Place Wire (W)").clicked() {
                        self.tool = EditorTool::Wire;
                        self.wire_start_pin = None;
                    }
                    if icon_button(ui, CadIcon::Rotate, false, None, "Rotate 90° (Space / R)").clicked() {
                        self.rotate_selected();
                    }
                    if icon_button(ui, CadIcon::Delete, false, Some(Palette::ERR), "Delete Selected (Del)").clicked() {
                        self.delete_selected();
                    }
                    ui.separator();
                    ui.small("Grid:");
                    egui::ComboBox::from_id_salt("sch_grid_cb")
                        .selected_text(format!("{:.0}", self.sch_grid))
                        .width(46.0)
                        .show_ui(ui, |ui| {
                            for g in [5.0, 10.0, 20.0] {
                                ui.selectable_value(&mut self.sch_grid, g, format!("{g:.0}"));
                            }
                        });
                    if icon_button(
                        ui,
                        CadIcon::Probe,
                        self.show_pin_probes,
                        Some(Palette::WARN),
                        "Toggle Proteus live pin logic dots (red=HIGH, blue=LOW)",
                    )
                    .clicked()
                    {
                        self.show_pin_probes = !self.show_pin_probes;
                    }
                    let is_light = self.sch_theme == SchematicTheme::ProteusLight;
                    if icon_button(
                        ui,
                        if is_light { CadIcon::Moon } else { CadIcon::Sun },
                        is_light,
                        None,
                        "Toggle Proteus Light Paper / Altium Dark Sheet",
                    )
                    .clicked()
                    {
                        self.sch_theme = if is_light {
                            SchematicTheme::AltiumDark
                        } else {
                            SchematicTheme::ProteusLight
                        };
                    }
                }
                Tab::Pcb => {
                    if icon_button(ui, CadIcon::Select, self.pcb_state.tool == PcbTool::Select, None, "Select / Move Footprint (Esc)").clicked() {
                        self.pcb_state.tool = PcbTool::Select;
                        self.pcb_state.route_start = None;
                    }
                    if icon_button(ui, CadIcon::Route, self.pcb_state.tool == PcbTool::Route, Some(Palette::WARN), "Interactive Push-Shove Route (T)").clicked() {
                        self.pcb_state.tool = PcbTool::Route;
                    }
                    if icon_button(ui, CadIcon::Via, self.pcb_state.tool == PcbTool::Via, None, "Place Via (V)").clicked() {
                        self.pcb_state.tool = PcbTool::Via;
                    }
                    if icon_button(ui, CadIcon::Keepout, self.pcb_state.tool == PcbTool::Keepout, Some(Palette::KEEPOUT), "Place Keep-Out Zone").clicked() {
                        self.pcb_state.tool = PcbTool::Keepout;
                    }
                    if icon_button(ui, CadIcon::Pour, false, None, "Add GND Copper Pour on Active Layer").clicked() {
                        let layer = self.pcb_state.active_layer.clone();
                        self.add_gnd_pour(&layer);
                    }
                    if icon_button(ui, CadIcon::Autoroute, false, Some(Palette::OK), "Autoroute All Nets (A*)").clicked() {
                        self.trigger_autoroute();
                    }
                    if icon_button(ui, CadIcon::SingleLayer, self.pcb_state.single_layer_mode, Some(Palette::INFO), "Single-Layer Mode (Shift+S)").clicked() {
                        self.pcb_state.single_layer_mode = !self.pcb_state.single_layer_mode;
                    }
                    ui.separator();
                    ui.small("W:");
                    egui::ComboBox::from_id_salt("pcb_width_cb")
                        .selected_text(format!("{:.2}mm", self.pcb_state.route_width_mm))
                        .width(64.0)
                        .show_ui(ui, |ui| {
                            for w in [0.25, 0.4, 0.6, 1.0] {
                                ui.selectable_value(&mut self.pcb_state.route_width_mm, w, format!("{w:.2} mm"));
                            }
                        });
                    ui.small("Style:");
                    egui::ComboBox::from_id_salt("pcb_style_cb")
                        .selected_text(match self.pcb_state.route_style {
                            ShoveStyle::Chamfer45 => "45°",
                            ShoveStyle::Orthogonal => "90°",
                        })
                        .width(44.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.pcb_state.route_style, ShoveStyle::Chamfer45, "45° Chamfer");
                            ui.selectable_value(&mut self.pcb_state.route_style, ShoveStyle::Orthogonal, "90° Orthogonal");
                        });
                    ui.small("Grid:");
                    egui::ComboBox::from_id_salt("pcb_grid_cb")
                        .selected_text(format!("{:.2}", self.pcb_state.grid_mm))
                        .width(50.0)
                        .show_ui(ui, |ui| {
                            for g in [0.25, 0.5, 1.0, 2.54] {
                                ui.selectable_value(&mut self.pcb_state.grid_mm, g, format!("{g:.2} mm"));
                            }
                        });
                }
                Tab::Pcb3D => {
                    if ui.small_button("Top").clicked() {
                        self.cam3d.set_preset_top(self.project.width, self.project.height);
                    }
                    if ui.small_button("Bottom").clicked() {
                        self.cam3d.set_preset_bottom(self.project.width, self.project.height);
                    }
                    if ui.small_button("Iso").clicked() {
                        self.cam3d = OrbitCamera3D::for_board(self.project.width, self.project.height);
                    }
                    if ui.small_button("Front").clicked() {
                        self.cam3d.set_preset_front(self.project.width, self.project.height);
                    }
                    ui.separator();
                    ui.small("Mask:");
                    egui::ComboBox::from_id_salt("mask_cb")
                        .selected_text(self.opts3d.solder_mask.label())
                        .width(86.0)
                        .show_ui(ui, |ui| {
                            for &m in SolderMask::all() {
                                ui.selectable_value(&mut self.opts3d.solder_mask, m, m.label());
                            }
                        });
                    ui.toggle_value(&mut self.opts3d.show_heatmap, "Heatmap");
                    ui.toggle_value(&mut self.opts3d.show_pulses, "Pulses");
                    ui.toggle_value(&mut self.opts3d.show_silk, "Silk");
                    ui.toggle_value(&mut self.opts3d.show_labels, "Labels");
                }
                _ => {
                    if ui.small_button("Run Simulations").clicked() {
                        self.run_simulations();
                    }
                    ui.separator();
                    ui.small("Quick Demo:");
                    if ui.small_button("Live 3D MCU").clicked() {
                        self.load_demo(Project::demo_mcu_3d_live());
                    }
                    if ui.small_button("RC Filter").clicked() {
                        self.load_demo(Project::demo_rc_filter());
                    }
                    if ui.small_button("Op-Amp").clicked() {
                        self.load_demo(Project::demo_opamp_inverter());
                    }
                    if ui.small_button("MOSFET").clicked() {
                        self.load_demo(Project::demo_mosfet_switch());
                    }
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, CadIcon::Ai, self.ai_panel.open, Some(Palette::ACCENT_HI), "Toggle Brodus AI Copilot & Datasheets").clicked() {
                    self.ai_panel.open = !self.ai_panel.open;
                }
                let drc_col = if self.drc.is_empty() { Palette::OK } else { Palette::WARN };
                if ui.add(egui::Button::new(egui::RichText::new(format!("DRC {}", self.drc.len())).color(drc_col).monospace().size(10.5)).frame(false)).clicked() {
                    self.bottom_open = true;
                    self.bottom_tab = BottomTab::Drc;
                }
                let erc_col = if self.erc.is_empty() { Palette::OK } else { Palette::WARN };
                if ui.add(egui::Button::new(egui::RichText::new(format!("ERC {}", self.erc.len())).color(erc_col).monospace().size(10.5)).frame(false)).clicked() {
                    self.bottom_open = true;
                    self.bottom_tab = BottomTab::Erc;
                }
            });
        });
    }

    // =========================================================================
    // Altium / Proteus Document Tab Strip
    // =========================================================================
    fn draw_document_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let tabs = [
                (Tab::Schematic, "SCH", "Main.SchDoc", Palette::OK),
                (Tab::Pcb, "PCB", "Board.PcbDoc", Palette::F_CU),
                (Tab::Pcb3D, "3D", "Board 3D", Palette::INFO),
                (Tab::Simulation, "SIM", "Analysis & Scopes", Palette::WARN),
                (Tab::Registers, "REG", "Registers", Color32::from_rgb(168, 116, 232)),
                (Tab::EmbeddedIde, "IDE", "Firmware IDE", Palette::ACCENT_HI),
                (Tab::SaturnPcb, "PCB+", "Saturn PCB", Color32::from_rgb(245, 158, 11)),
                (Tab::RtosSim, "RTOS", "SimSo RTOS", Color32::from_rgb(56, 189, 248)),
                (Tab::Manufacturing, "OUT", "Fabrication", Palette::TEXT_SEC),
            ];
            for (t, chip, label, col) in tabs {
                let active = self.tab == t;
                let bg = if active { Palette::PANEL_BG } else { Palette::CHROME_BG };
                let r = egui::Frame::none()
                    .fill(bg)
                    .stroke(Stroke::new(1.0_f32, if active { Palette::BORDER_STRONG } else { Color32::TRANSPARENT }))
                    .inner_margin(egui::Margin::symmetric(8.0, 3.0))
                    .rounding(Rounding { nw: 3.0, ne: 3.0, sw: 0.0, se: 0.0 })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            badge_chip(ui, chip, col);
                            let txt = egui::RichText::new(label)
                                .size(11.5)
                                .color(if active { Color32::WHITE } else { Palette::TEXT_SEC });
                            ui.label(txt);
                        });
                    })
                    .response
                    .interact(Sense::click());
                if active {
                    ui.painter().line_segment(
                        [r.rect.left_top() + Vec2::new(1.0, 1.0), r.rect.right_top() + Vec2::new(-1.0, 1.0)],
                        Stroke::new(2.0_f32, col),
                    );
                }
                if r.clicked() {
                    self.tab = t;
                }
            }
        });
    }

    // =========================================================================
    // Left Dock: Projects Navigator & Proteus Device Picker
    // =========================================================================
    fn draw_left_dock(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.left_tab, LeftTab::Project, "Projects");
            ui.selectable_value(&mut self.left_tab, LeftTab::Devices, "Devices (P)");
        });
        ui.separator();

        match self.left_tab {
            LeftTab::Project => {
                ui.add(
                    egui::TextEdit::singleline(&mut self.nav_filter)
                        .desired_width(f32::INFINITY)
                        .hint_text("Filter parts or nets..."),
                );
                let q = self.nav_filter.trim().to_ascii_lowercase();
                egui::ScrollArea::vertical().id_salt("proj_tree_scroll").show(ui, |ui| {
                    egui::CollapsingHeader::new(format!("{} (Active)", self.project.title))
                        .default_open(true)
                        .show(ui, |ui| {
                            for (tab, name) in [
                                (Tab::Schematic, "Main.SchDoc"),
                                (Tab::Pcb, "Board.PcbDoc"),
                                (Tab::Pcb3D, "Board 3D View"),
                                (Tab::Simulation, "Oscilloscope & Bode"),
                                (Tab::EmbeddedIde, "Firmware Project"),
                                (Tab::SaturnPcb, "Saturn PCB Toolkit"),
                                (Tab::RtosSim, "SimSo RTOS Scheduler"),
                            ] {
                                if ui.selectable_label(self.tab == tab, name).clicked() {
                                    self.tab = tab;
                                }
                            }
                        });

                    let comp_ids: Vec<(String, String, ComponentKind)> = self
                        .project
                        .components
                        .iter()
                        .filter(|c| {
                            q.is_empty()
                                || c.id.to_ascii_lowercase().contains(&q)
                                || c.value.to_ascii_lowercase().contains(&q)
                                || c.kind.display_name().to_ascii_lowercase().contains(&q)
                        })
                        .map(|c| (c.id.clone(), c.value.clone(), c.kind))
                        .collect();

                    egui::CollapsingHeader::new(format!("Components ({})", comp_ids.len()))
                        .default_open(true)
                        .show(ui, |ui| {
                            for (id, val, kind) in comp_ids {
                                let sel = self.selected_id.as_deref() == Some(id.as_str());
                                let label = if val.is_empty() {
                                    format!("{id}  ({})", kind.prefix())
                                } else {
                                    format!("{id}  {val}")
                                };
                                if ui.selectable_label(sel, label).clicked() {
                                    self.selected_wire = None;
                                    self.cross_probe_focus(&id);
                                }
                            }
                        });

                    let netlist = self.project.build_netlist();
                    let nets: Vec<(String, usize)> = netlist
                        .net_to_pins
                        .iter()
                        .filter(|(n, pins)| {
                            let is_active_net = pins.len() >= 2 || !n.starts_with('N');
                            is_active_net && (q.is_empty() || n.to_ascii_lowercase().contains(&q))
                        })
                        .map(|(n, pins)| (n.clone(), pins.len()))
                        .collect();

                    egui::CollapsingHeader::new(format!("Nets ({})", nets.len()))
                        .default_open(true)
                        .show(ui, |ui| {
                            for (net, count) in nets {
                                let hi = self.pcb_state.highlighted_net.as_deref() == Some(net.as_str());
                                let len = self.cached_net_lengths.get(&net).copied().unwrap_or(0.0);
                                let lbl = if len > 0.01 {
                                    format!("{net} ({count}p · {len:.1}mm)")
                                } else {
                                    format!("{net} ({count}p)")
                                };
                                if ui.selectable_label(hi, lbl).clicked() {
                                    self.pcb_state.highlighted_net = if hi { None } else { Some(net) };
                                }
                            }
                        });

                    egui::CollapsingHeader::new(format!("Layers ({})", self.project.layers.len()))
                        .default_open(true)
                        .show(ui, |ui| {
                            let layer_names = self.project.layers.clone();
                            for l in layer_names {
                                let col = layer_color(&l);
                                let mut vis = self.pcb_state.visible_layers.iter().find(|(n, _)| n == &l).map(|(_, v)| *v).unwrap_or(true);
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut vis, "").changed() {
                                        self.pcb_state.set_layer_visible(&l, vis);
                                    }
                                    let (sr, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                                    ui.painter().rect_filled(sr, Rounding::same(2.0), col);
                                    if ui.selectable_label(self.pcb_state.active_layer == l, &l).clicked() {
                                        self.pcb_state.active_layer = l;
                                    }
                                });
                            }
                        });
                });
            }
            LeftTab::Devices => {
                ui.add(
                    egui::TextEdit::singleline(&mut self.device_search)
                        .desired_width(f32::INFINITY)
                        .hint_text("Search resistor, LED, MCU..."),
                );
                egui::ComboBox::from_id_salt("dev_cat_cb")
                    .selected_text(&self.device_category)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for cat in ["All", "Passives", "Semiconductors", "ICs & MCUs", "Sources", "Power & Misc"] {
                            ui.selectable_value(&mut self.device_category, cat.to_string(), cat);
                        }
                    });
                ui.add_space(4.0);
                // Live vector symbol preview
                paint_device_preview(ui, self.device_preview_kind, self.sch_theme);
                ui.small(format!(
                    "{}  ·  Default: {}",
                    self.device_preview_kind.display_name(),
                    self.device_preview_kind.default_value()
                ));
                if ui.button("Place on Schematic").clicked() {
                    self.tool = EditorTool::Place(self.device_preview_kind);
                    self.tab = Tab::Schematic;
                    self.status_line = format!(
                        "Placing {} — click sheet to place, Space to rotate, Esc to cancel",
                        self.device_preview_kind.display_name()
                    );
                }
                ui.separator();

                let q = self.device_search.trim().to_ascii_lowercase();
                egui::ScrollArea::vertical().id_salt("dev_list_scroll").show(ui, |ui| {
                    for &kind in ComponentKind::all() {
                        let cat = component_category(kind);
                        if self.device_category != "All" && self.device_category != cat {
                            continue;
                        }
                        if !q.is_empty()
                            && !kind.display_name().to_ascii_lowercase().contains(&q)
                            && !kind.prefix().to_ascii_lowercase().contains(&q)
                        {
                            continue;
                        }
                        let active = self.tool == EditorTool::Place(kind);
                        let resp = ui.selectable_label(active, format!("{:<4} {}", kind.prefix(), kind.display_name()));
                        if resp.hovered() {
                            self.device_preview_kind = kind;
                        }
                        if resp.clicked() {
                            self.device_preview_kind = kind;
                            self.tool = EditorTool::Place(kind);
                            self.tab = Tab::Schematic;
                            self.status_line = format!(
                                "Placing {} — click sheet to place, Space to rotate, Esc to cancel",
                                kind.display_name()
                            );
                        }
                    }
                });
            }
        }
    }

    // =========================================================================
    // Right Dock: Editable Altium-Style Properties Inspector
    // =========================================================================
    fn draw_properties_inspector(&mut self, ui: &mut egui::Ui) {
        ui.strong("Properties");
        ui.separator();

        egui::ScrollArea::vertical().id_salt("props_scroll").show(ui, |ui| {
            // Component selected
            if let Some(sel_id) = self.selected_id.clone() {
                if self.rename_for != sel_id {
                    self.rename_for = sel_id.clone();
                    self.rename_buf = sel_id.clone();
                }
                let mut mutated = false;
                let mut deleted = false;
                let mut dup = false;
                let mut toggle_tab = None;
                let mut renamed_to: Option<String> = None;

                if let Some(idx) = self.project.components.iter().position(|c| c.id == sel_id) {
                    let kind = self.project.components[idx].kind;
                    ui.small(kind.display_name());
                    egui::Grid::new("comp_props_grid").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
                        ui.label("Designator");
                        ui.horizontal(|ui| {
                            let r = ui.add(egui::TextEdit::singleline(&mut self.rename_buf).desired_width(82.0));
                            if (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) || ui.small_button("Set").clicked() {
                                renamed_to = Some(self.rename_buf.clone());
                            }
                        });
                        ui.end_row();

                        ui.label("Value");
                        if ui.add(egui::TextEdit::singleline(&mut self.project.components[idx].value).desired_width(120.0)).changed() {
                            mutated = true;
                        }
                        ui.end_row();

                        ui.label("Sheet");
                        if ui.add(egui::TextEdit::singleline(&mut self.project.components[idx].sheet).desired_width(120.0)).changed() {
                            mutated = true;
                        }
                        ui.end_row();

                        ui.label("DNP");
                        if ui.checkbox(&mut self.project.components[idx].dnp, "Do Not Populate").changed() {
                            mutated = true;
                        }
                        ui.end_row();
                    });

                    ui.separator();
                    ui.small("Schematic Position");
                    egui::Grid::new("comp_sch_pos").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                        ui.label("X / Y");
                        ui.horizontal(|ui| {
                            if ui.add(egui::DragValue::new(&mut self.project.components[idx].x).speed(1.0)).changed() {
                                mutated = true;
                            }
                            if ui.add(egui::DragValue::new(&mut self.project.components[idx].y).speed(1.0)).changed() {
                                mutated = true;
                            }
                        });
                        ui.end_row();
                        ui.label("Rotation");
                        ui.horizontal(|ui| {
                            for ang in [0.0, 90.0, 180.0, 270.0] {
                                let cur = ((self.project.components[idx].angle - ang).abs()) < 1.0;
                                if ui.selectable_label(cur, format!("{ang:.0}°")).clicked() {
                                    self.history.push(self.project.clone());
                                    self.project.components[idx].angle = ang;
                                    mutated = true;
                                }
                            }
                        });
                        ui.end_row();
                    });

                    if kind.is_physical() {
                        ui.separator();
                        ui.small(format!("PCB Placement ({})", self.units.label()));
                        egui::Grid::new("comp_pcb_pos").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                            ui.label("PCB X / Y");
                            ui.horizontal(|ui| {
                                if ui.add(egui::DragValue::new(&mut self.project.components[idx].bx).speed(0.5).range(1.0..=self.project.width - 1.0)).changed() {
                                    mutated = true;
                                }
                                if ui.add(egui::DragValue::new(&mut self.project.components[idx].by).speed(0.5).range(1.0..=self.project.height - 1.0)).changed() {
                                    mutated = true;
                                }
                            });
                            ui.end_row();
                            ui.label("Angle");
                            ui.horizontal(|ui| {
                                for ang in [0.0, 90.0, 180.0, 270.0] {
                                    let cur = ((self.project.components[idx].board_angle - ang).abs()) < 1.0;
                                    if ui.selectable_label(cur, format!("{ang:.0}°")).clicked() {
                                        self.history.push(self.project.clone());
                                        self.project.components[idx].board_angle = ang;
                                        mutated = true;
                                    }
                                }
                            });
                            ui.end_row();
                        });
                    }

                    ui.separator();
                    ui.small("Parameters");
                    let keys: Vec<String> = self.project.components[idx].parameters.keys().cloned().collect();
                    let mut remove_key = None;
                    for k in keys {
                        ui.horizontal(|ui| {
                            ui.small(format!("{k}:"));
                            if let Some(val) = self.project.components[idx].parameters.get_mut(&k) {
                                if ui.add(egui::TextEdit::singleline(val).desired_width(90.0)).changed() {
                                    mutated = true;
                                }
                            }
                            if ui.small_button("×").clicked() {
                                remove_key = Some(k);
                            }
                        });
                    }
                    if let Some(rk) = remove_key {
                        self.project.components[idx].parameters.remove(&rk);
                        mutated = true;
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.new_param_key).desired_width(58.0).hint_text("key"));
                        ui.add(egui::TextEdit::singleline(&mut self.new_param_val).desired_width(58.0).hint_text("val"));
                        if ui.small_button("+").clicked() && !self.new_param_key.trim().is_empty() {
                            self.project.components[idx].parameters.insert(
                                self.new_param_key.trim().to_string(),
                                self.new_param_val.trim().to_string(),
                            );
                            self.new_param_key.clear();
                            self.new_param_val.clear();
                            mutated = true;
                        }
                    });

                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Duplicate").clicked() {
                            dup = true;
                        }
                        if kind.is_physical() {
                            let target = if self.tab == Tab::Pcb { Tab::Schematic } else { Tab::Pcb };
                            if ui.button(if target == Tab::Pcb { "Jump to PCB" } else { "Jump to SCH" }).clicked() {
                                toggle_tab = Some(target);
                            }
                        }
                        if ui.button(egui::RichText::new("Delete").color(Palette::ERR)).clicked() {
                            deleted = true;
                        }
                    });
                }

                if let Some(new_id) = renamed_to {
                    let snap = self.project.clone();
                    if rename_component_with_wires(&mut self.project, &sel_id, &new_id) {
                        self.history.push(snap);
                        let trimmed = new_id.trim().to_string();
                        self.selected_id = Some(trimmed.clone());
                        self.rename_for = trimmed;
                        self.on_project_changed(false);
                    }
                }
                if dup {
                    self.duplicate_selected();
                }
                if deleted {
                    self.delete_selected();
                }
                if let Some(t) = toggle_tab {
                    self.tab = t;
                }
                if mutated {
                    self.on_project_changed(true);
                }
                return;
            }

            // Wire selected
            if let Some(wi) = self.selected_wire {
                if wi < self.project.wires.len() {
                    ui.small("Wire Segment");
                    let mut net_str = self.project.wires[wi].net.clone().unwrap_or_default();
                    let from = self.project.wires[wi].from.clone();
                    let to = self.project.wires[wi].to.clone();
                    ui.monospace(format!("{from}  →  {to}"));
                    ui.horizontal(|ui| {
                        ui.label("Net:");
                        if ui.add(egui::TextEdit::singleline(&mut net_str).desired_width(120.0)).changed() {
                            self.project.wires[wi].net = if net_str.trim().is_empty() {
                                None
                            } else {
                                Some(net_str.trim().to_string())
                            };
                            self.on_project_changed(false);
                        }
                    });
                    if ui.button(egui::RichText::new("Delete Wire").color(Palette::ERR)).clicked() {
                        self.delete_selected();
                    }
                    return;
                }
            }

            // PCB Trace selected
            if let Some(ti) = self.pcb_state.selected_trace {
                if ti < self.project.traces.len() {
                    ui.small("PCB Track Segment");
                    let mut mutated = false;
                    egui::Grid::new("tr_props").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                        ui.label("Net");
                        if ui.add(egui::TextEdit::singleline(&mut self.project.traces[ti].net).desired_width(110.0)).changed() {
                            mutated = true;
                        }
                        ui.end_row();
                        ui.label("Width (mm)");
                        if ui.add(egui::DragValue::new(&mut self.project.traces[ti].width).speed(0.05).range(0.1..=5.0)).changed() {
                            mutated = true;
                        }
                        ui.end_row();
                    });
                    if ui.button(egui::RichText::new("Delete Track").color(Palette::ERR)).clicked() {
                        self.delete_selected();
                        return;
                    }
                    if mutated {
                        self.on_project_changed(false);
                    }
                    return;
                }
            }

            // Nothing selected -> Document & Board Properties
            ui.small("Document & Board Properties");
            let mut changed = false;
            egui::Grid::new("board_props").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
                ui.label("Title");
                if ui.add(egui::TextEdit::singleline(&mut self.project.title).desired_width(130.0)).changed() {
                    changed = true;
                }
                ui.end_row();
                ui.label("Width (mm)");
                if ui.add(egui::DragValue::new(&mut self.project.width).speed(1.0).range(15.0..=300.0)).changed() {
                    changed = true;
                }
                ui.end_row();
                ui.label("Height (mm)");
                if ui.add(egui::DragValue::new(&mut self.project.height).speed(1.0).range(15.0..=300.0)).changed() {
                    changed = true;
                }
                ui.end_row();
                ui.label("Clearance");
                if ui.add(egui::DragValue::new(&mut self.project.clearance).speed(0.05).range(0.05..=2.0)).changed() {
                    changed = true;
                }
                ui.end_row();
                ui.label("Min Track");
                if ui.add(egui::DragValue::new(&mut self.project.min_width).speed(0.05).range(0.1..=2.0)).changed() {
                    changed = true;
                }
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.selectable_label(self.project.layers.len() == 2, "2-Layer").clicked() {
                    self.project.layers = default_layers();
                    changed = true;
                }
                if ui.selectable_label(self.project.layers.len() == 4, "4-Layer").clicked() {
                    self.project.layers = default_layers_4();
                    changed = true;
                }
            });
            ui.separator();
            ui.small(format!(
                "Parts: {}  ·  Wires: {}\nTraces: {}  ·  Vias: {}  ·  Zones: {}\nERC: {}  ·  DRC: {}",
                self.project.components.len(),
                self.project.wires.len(),
                self.project.traces.len(),
                self.project.vias.len(),
                self.project.zones.len(),
                self.erc.len(),
                self.drc.len(),
            ));
            if let Some(rep) = &self.last_route {
                ui.add_space(4.0);
                ui.colored_label(
                    Palette::OK,
                    format!("Last route: {} net(s), {:.1} mm", rep.routed_nets, rep.total_length_mm),
                );
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui.button("Autoroute PCB").clicked() {
                    self.trigger_autoroute();
                }
                if ui.button("Run Checks").clicked() {
                    self.erc = self.project.run_erc();
                    self.drc = run_drc(&self.project);
                    self.bottom_open = true;
                }
            });
            if changed {
                self.on_project_changed(false);
            }
        });
    }

    // =========================================================================
    // Bottom Collapsible Messages / ERC / DRC / UART Panel
    // =========================================================================
    fn draw_bottom_dock(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Messages, "Messages");
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Erc, format!("ERC ({})", self.erc.len()));
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Drc, format!("DRC ({})", self.drc.len()));
            ui.selectable_value(&mut self.bottom_tab, BottomTab::Uart, "UART Log");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Hide").clicked() {
                    self.bottom_open = false;
                }
            });
        });
        ui.separator();

        egui::ScrollArea::vertical().id_salt("bottom_dock_scroll").show(ui, |ui| {
            match self.bottom_tab {
                BottomTab::Messages => {
                    for (sev, msg) in self.messages.iter().rev().take(40) {
                        let col = match sev.as_str() {
                            "error" => Palette::ERR,
                            "warn" => Palette::WARN,
                            _ => Palette::INFO,
                        };
                        ui.horizontal(|ui| {
                            ui.colored_label(col, format!("[{}]", sev.to_ascii_uppercase()));
                            ui.small(msg);
                        });
                    }
                }
                BottomTab::Erc => {
                    if self.erc.is_empty() {
                        ui.colored_label(Palette::OK, "No ERC errors or warnings.");
                    } else {
                        let mut jump: Option<String> = None;
                        for f in &self.erc {
                            let col = if f.severity == "error" { Palette::ERR } else { Palette::WARN };
                            let resp = ui.selectable_label(false, egui::RichText::new(format!("[{}] {}", f.code, f.message)).color(col).size(11.0));
                            if resp.clicked() {
                                for c in &self.project.components {
                                    if f.message.contains(&c.id) {
                                        jump = Some(c.id.clone());
                                        break;
                                    }
                                }
                            }
                        }
                        if let Some(id) = jump {
                            self.tab = Tab::Schematic;
                            self.cross_probe_focus(&id);
                        }
                    }
                }
                BottomTab::Drc => {
                    if self.drc.is_empty() {
                        ui.colored_label(Palette::OK, "No DRC violations detected.");
                    } else {
                        let mut jump: Option<String> = None;
                        for f in &self.drc {
                            let col = if f.severity == "error" { Palette::ERR } else { Palette::WARN };
                            let resp = ui.selectable_label(false, egui::RichText::new(format!("[{}] {}", f.code, f.message)).color(col).size(11.0));
                            if resp.clicked() {
                                for c in &self.project.components {
                                    if f.message.contains(&c.id) {
                                        jump = Some(c.id.clone());
                                        break;
                                    }
                                }
                            }
                        }
                        if let Some(id) = jump {
                            self.tab = Tab::Pcb;
                            self.cross_probe_focus(&id);
                        }
                    }
                }
                BottomTab::Uart => {
                    ui.monospace(if self.live_sim.uart_log.is_empty() {
                        "(waiting for MCU UART TX...)"
                    } else {
                        &self.live_sim.uart_log
                    });
                }
            }
        });
    }

    // =========================================================================
    // Always-Visible Proteus VCR Simulation Transport + Status Bar
    // =========================================================================
    fn draw_status_and_transport_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // Classic Proteus VSM VCR controls
            if icon_button(ui, CadIcon::Play, self.live_sim.playing, Some(Palette::OK), "Run Live Simulation (F12)").clicked() {
                self.live_sim.playing = true;
            }
            if icon_button(ui, CadIcon::Step, false, Some(Palette::INFO), "Single Step (F10)").clicked() {
                self.live_sim.playing = false;
                self.live_sim.step_once();
            }
            if icon_button(ui, CadIcon::Pause, !self.live_sim.playing, Some(Palette::WARN), "Pause Simulation (F12)").clicked() {
                self.live_sim.playing = false;
            }
            if icon_button(ui, CadIcon::Stop, false, Some(Palette::ERR), "Stop & Reset Simulation").clicked() {
                self.live_sim.playing = false;
                self.live_sim.reset(&self.project, &self.hex_editor);
            }
            let state_col = if self.live_sim.playing { Palette::OK } else { Palette::WARN };
            let state_txt = if self.live_sim.playing { "SIM" } else { "PAUSED" };
            ui.colored_label(state_col, egui::RichText::new(state_txt).monospace().size(10.0));
            ui.monospace(
                egui::RichText::new(format!("t={:.2}ms", self.live_sim.sim_time_s * 1e3))
                    .size(10.5)
                    .color(Palette::TEXT_SEC),
            );
            let prev_arch = self.live_sim.arch;
            egui::ComboBox::from_id_salt("status_arch_cb")
                .selected_text(self.live_sim.arch.display_name().split(' ').next().unwrap_or("MCU"))
                .width(74.0)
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
            ui.small(egui::RichText::new(&self.status_line).color(Palette::TEXT_SEC));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(self.units.label()).clicked() {
                    self.units = match self.units {
                        Units::Mm => Units::Mil,
                        Units::Mil => Units::Mm,
                    };
                }
                let zoom_pct = match self.tab {
                    Tab::Schematic => format!("{:.0}%", self.sch_view.zoom * 100.0),
                    Tab::Pcb => format!("{:.1}px/mm", self.pcb_state.view.zoom),
                    Tab::Pcb3D => format!("d={:.0}", self.cam3d.distance),
                    _ => String::new(),
                };
                if !zoom_pct.is_empty() {
                    ui.monospace(egui::RichText::new(zoom_pct).size(10.0).color(Palette::TEXT_SEC));
                    ui.separator();
                }
                let coord_txt = match self.tab {
                    Tab::Schematic => self
                        .sch_cursor_world
                        .map(|(x, y)| format!("X:{x:.0}  Y:{y:.0}"))
                        .unwrap_or_default(),
                    Tab::Pcb => self
                        .pcb_state
                        .cursor_mm
                        .map(|p| format!("X:{}  Y:{}  [{}]", self.units.fmt(p.x), self.units.fmt(p.y), self.pcb_state.active_layer))
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                if !coord_txt.is_empty() {
                    ui.monospace(egui::RichText::new(coord_txt).size(10.0).color(Palette::TEXT));
                }
            });
        });
    }

    // =========================================================================
    // Schematic Canvas (Proteus ISIS / Altium SchDoc Fidelity)
    // =========================================================================
    fn draw_schematic(&mut self, ui: &mut egui::Ui) {
        let colors = SchColors::for_theme(self.sch_theme);
        // Sync available sheet list from project components + user-added sheets
        for c in &self.project.components {
            let s = if c.sheet.trim().is_empty() { "Main" } else { c.sheet.trim() };
            if !self.custom_sheets.iter().any(|x| x == s) {
                self.custom_sheets.push(s.to_string());
            }
        }
        if !self.custom_sheets.iter().any(|x| x == &self.active_sheet) {
            self.active_sheet = self.custom_sheets.first().cloned().unwrap_or_else(|| "Main".into());
        }

        let avail = ui.available_size();
        let sheet_bar_h = 26.0;
        let canvas_h = (avail.y - sheet_bar_h).max(160.0);
        let (response, raw_painter) =
            ui.allocate_painter(Vec2::new(avail.x, canvas_h), Sense::click_and_drag());
        let rect = response.rect;
        let painter = raw_painter.with_clip_rect(rect);

        if self.sch_pending_fit {
            self.fit_schematic(rect);
            self.sch_pending_fit = false;
        }

        // Sheet background
        painter.rect_filled(rect, Rounding::ZERO, colors.bg);

        // Zoom-to-cursor
        if response.hovered() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() > 0.1 {
                let old_z = self.sch_view.zoom;
                let new_z = (old_z * (1.0 + scroll * 0.0016)).clamp(0.4, 4.5);
                if let Some(hp) = response.hover_pos() {
                    let local = hp - rect.left_top();
                    let world = (local - self.sch_view.pan) / old_z;
                    self.sch_view.pan = local - world * new_z;
                }
                self.sch_view.zoom = new_z;
            }
        }
        // Pan with Middle or Right drag
        if response.dragged_by(PointerButton::Middle) || response.dragged_by(PointerButton::Secondary) {
            self.sch_view.pan += response.drag_delta();
        }

        let z = self.sch_view.zoom;
        let to_screen = |x: f64, y: f64, v: Viewport2D| -> Pos2 {
            rect.left_top() + v.pan + Vec2::new(x as f32 * v.zoom, y as f32 * v.zoom)
        };
        let to_world = |p: Pos2, v: Viewport2D, grid: f64| -> (f64, f64) {
            let d = (p - rect.left_top() - v.pan) / v.zoom;
            let g = grid.max(1.0) as f32;
            (((d.x / g).round() * g) as f64, ((d.y / g).round() * g) as f64)
        };

        if let Some(hp) = response.hover_pos() {
            self.sch_cursor_world = Some(to_world(hp, self.sch_view, self.sch_grid));
        }

        // Minor / Major dot or drafting grid
        let grid_step = (self.sch_grid as f32 * z).max(8.0);
        let mut gx = rect.left() + self.sch_view.pan.x.rem_euclid(grid_step);
        while gx < rect.right() {
            painter.line_segment([Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())], Stroke::new(0.6_f32, colors.grid_minor));
            gx += grid_step;
        }
        let mut gy = rect.top() + self.sch_view.pan.y.rem_euclid(grid_step);
        while gy < rect.bottom() {
            painter.line_segment([Pos2::new(rect.left(), gy), Pos2::new(rect.right(), gy)], Stroke::new(0.6_f32, colors.grid_minor));
            gy += grid_step;
        }
        let major_step = grid_step * 5.0;
        let mut mx = rect.left() + self.sch_view.pan.x.rem_euclid(major_step);
        while mx < rect.right() {
            painter.line_segment([Pos2::new(mx, rect.top()), Pos2::new(mx, rect.bottom())], Stroke::new(0.9_f32, colors.grid_major));
            mx += major_step;
        }
        let mut my = rect.top() + self.sch_view.pan.y.rem_euclid(major_step);
        while my < rect.bottom() {
            painter.line_segment([Pos2::new(rect.left(), my), Pos2::new(rect.right(), my)], Stroke::new(0.9_f32, colors.grid_major));
            my += major_step;
        }

        // Dynamic drafting sheet frame that encloses all parts + title block with zero overlap
        let mut s_min_x = -20.0_f64;
        let mut s_min_y = 0.0_f64;
        let mut s_max_x = 560.0_f64;
        let mut s_max_y = 430.0_f64;
        for c in &self.project.components {
            s_min_x = s_min_x.min(c.x - 95.0);
            s_min_y = s_min_y.min(c.y - 80.0);
            s_max_x = s_max_x.max(c.x + 150.0);
            s_max_y = s_max_y.max(c.y + 115.0);
        }
        // Filter components visible on active schematic sheet (cross-sheet nets stay intact in build_netlist!)
        let active_sheet_idx = self
            .custom_sheets
            .iter()
            .position(|s| s == &self.active_sheet)
            .unwrap_or(0)
            + 1;
        let total_sheets = self.custom_sheets.len().max(1);
        let cur_sheet = self.active_sheet.clone();
        let sheet_matches = |c: &Component| -> bool {
            let s = if c.sheet.trim().is_empty() { "Main" } else { c.sheet.trim() };
            s == cur_sheet
        };
        let sheet_comp_ids: std::collections::HashSet<&str> = self
            .project
            .components
            .iter()
            .filter(|c| sheet_matches(c))
            .map(|c| c.id.as_str())
            .collect();

        // Drafting sheet frame & title block
        let netlist = self.project.build_netlist();
        paint_sheet_frame(
            &painter,
            to_screen(s_min_x, s_min_y, self.sch_view),
            to_screen(s_max_x, s_max_y, self.sch_view),
            z,
            &colors,
            &format!("{} — {}", self.project.title, self.active_sheet),
            sheet_comp_ids.len(),
            netlist.net_to_pins.len(),
        );
        let _ = (active_sheet_idx, total_sheets);

        // Compute pin screen positions (active sheet components)
        let mut pin_pos: HashMap<String, Pos2> = HashMap::new();
        for c in self.project.components.iter().filter(|c| sheet_matches(c)) {
            let center = to_screen(c.x, c.y, self.sch_view);
            for (p, off) in schematic_pin_offsets(c) {
                pin_pos.insert(format!("{}:{p}", c.id), center + off * z);
            }
        }

        // Resolve live Proteus pin voltages
        let pin_voltages = resolve_pin_voltages(&netlist.pin_to_net, &self.live_sim.node_voltages);
        let vdd = self.live_sim.arch.vdd();

        // Pointer interactions
        if let Some(pointer) = response.interact_pointer_pos() {
            match self.tool {
                EditorTool::Place(kind) if response.clicked() => {
                    let (wx, wy) = to_world(pointer, self.sch_view, self.sch_grid);
                    let id = self.project.next_refdes(kind);
                    self.history.push(self.project.clone());
                    self.project.components.push(Component {
                        id: id.clone(),
                        kind,
                        value: kind.default_value().into(),
                        x: wx,
                        y: wy,
                        angle: self.place_angle,
                        bx: (self.project.width * 0.5).clamp(6.0, self.project.width - 6.0),
                        by: (self.project.height * 0.5).clamp(6.0, self.project.height - 6.0),
                        board_angle: 0.0,
                        sheet: self.active_sheet.clone(),
                        dnp: false,
                        parameters: BTreeMap::new(),
                    });
                    self.selected_id = Some(id.clone());
                    self.selected_wire = None;
                    self.tool = EditorTool::Select;
                    self.on_project_changed(false);
                    self.log_msg("info", format!("Placed {id} ({})", kind.display_name()));
                }
                EditorTool::Wire if response.clicked() => {
                    let hit_pin = pin_pos
                        .iter()
                        .min_by(|a, b| {
                            a.1.distance(pointer)
                                .partial_cmp(&b.1.distance(pointer))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .filter(|(_, &pt)| pt.distance(pointer) <= 13.0)
                        .map(|(k, _)| k.clone());
                    if let Some(pin) = hit_pin {
                        if let Some(start) = self.wire_start_pin.take() {
                            if start != pin {
                                self.history.push(self.project.clone());
                                self.project.wires.push(Wire {
                                    from: start.clone(),
                                    to: pin.clone(),
                                    net: None,
                                });
                                self.on_project_changed(false);
                                self.log_msg("info", format!("Connected wire: {start} → {pin}"));
                            }
                        } else {
                            self.wire_start_pin = Some(pin.clone());
                            self.status_line = format!("Wire from {pin} — click destination pin (Esc to cancel)");
                        }
                    }
                }
                EditorTool::Select => {
                    if response.clicked() || response.drag_started_by(PointerButton::Primary) {
                        let hit = self.project.components.iter().find(|c| {
                            if !sheet_matches(c) {
                                return false;
                            }
                            let ctr = to_screen(c.x, c.y, self.sch_view);
                            let hs = component_hit_half_size(c.kind) * z;
                            Rect::from_center_size(ctr, hs * 2.1).contains(pointer)
                        });
                        if let Some(c) = hit {
                            // Proteus-style interactive push-button click directly on schematic!
                            if response.clicked() && c.kind == ComponentKind::PushButton {
                                self.live_sim.toggle_button(&c.id);
                                self.status_line = format!(
                                    "Toggled {} -> {}",
                                    c.id,
                                    if self.live_sim.button_states.get(&c.id).copied().unwrap_or(false) { "PRESSED" } else { "RELEASED" }
                                );
                            }
                            self.selected_id = Some(c.id.clone());
                            self.selected_wire = None;
                            if response.drag_started_by(PointerButton::Primary) {
                                self.history.drag_snapshot = Some(self.project.clone());
                            }
                        } else if response.clicked() {
                            // Check wire hit
                            let mut hit_w = None;
                            for (wi, w) in self.project.wires.iter().enumerate() {
                                if let (Some(&p1), Some(&p2)) = (pin_pos.get(&w.from), pin_pos.get(&w.to)) {
                                    let mid_x = if (p2.x - p1.x).abs() > 8.0 {
                                        p1.x + (p2.x - p1.x) * 0.42
                                    } else {
                                        p1.x
                                    };
                                    let pts = [p1, Pos2::new(mid_x, p1.y), Pos2::new(mid_x, p2.y), p2];
                                    for seg in pts.windows(2) {
                                        let a = seg[0];
                                        let b = seg[1];
                                        let ab = b - a;
                                        let l2 = ab.length_sq().max(1.0);
                                        let t = ((pointer - a).dot(ab) / l2).clamp(0.0, 1.0);
                                        if (a + ab * t).distance(pointer) <= 6.5 {
                                            hit_w = Some(wi);
                                            break;
                                        }
                                    }
                                    if hit_w.is_some() {
                                        break;
                                    }
                                }
                            }
                            self.selected_id = None;
                            self.selected_wire = hit_w;
                        }
                    }
                    if response.dragged_by(PointerButton::Primary) {
                        if let Some(sel) = &self.selected_id {
                            let delta = response.drag_delta() / z;
                            if let Some(c) = self.project.components.iter_mut().find(|c| &c.id == sel) {
                                c.x += delta.x as f64;
                                c.y += delta.y as f64;
                            }
                        }
                    }
                    if response.drag_stopped_by(PointerButton::Primary) {
                        if let Some(snap) = self.history.drag_snapshot.take() {
                            if let Some(sel) = &self.selected_id {
                                if let Some(c) = self.project.components.iter_mut().find(|c| &c.id == sel) {
                                    c.x = (c.x / self.sch_grid).round() * self.sch_grid;
                                    c.y = (c.y / self.sch_grid).round() * self.sch_grid;
                                }
                            }
                            self.history.push(snap);
                            self.on_project_changed(false);
                        }
                    }
                }
                _ => {}
            }
        }

        // Count pin wire fanout for junction dots
        let mut pin_degree: HashMap<&str, usize> = HashMap::new();
        for w in &self.project.wires {
            *pin_degree.entry(w.from.as_str()).or_insert(0) += 1;
            *pin_degree.entry(w.to.as_str()).or_insert(0) += 1;
        }

        // Draw orthogonal wires + net labels
        let base_w = (1.85 * z.clamp(0.7, 1.5)).max(1.2);
        for (wi, w) in self.project.wires.iter().enumerate() {
            if let (Some(&p1), Some(&p2)) = (pin_pos.get(&w.from), pin_pos.get(&w.to)) {
                let net_name = netlist.pin_to_net.get(&w.from).map(String::as_str);
                let hi = self.selected_wire == Some(wi)
                    || (net_name.is_some() && self.pcb_state.highlighted_net.as_deref() == net_name);
                let col = if hi { colors.wire_active } else { colors.wire };
                let st = Stroke::new(if hi { base_w * 1.45 } else { base_w }, col);
                // Clean 3-segment Manhattan bus routing (avoids slicing straight across IC bodies)
                let mid_x = if (p2.x - p1.x).abs() > 8.0 {
                    p1.x + (p2.x - p1.x) * 0.42
                } else {
                    p1.x
                };
                let pts = [p1, Pos2::new(mid_x, p1.y), Pos2::new(mid_x, p2.y), p2];
                for seg in pts.windows(2) {
                    painter.line_segment([seg[0], seg[1]], st);
                }

                if let Some(lbl) = &w.net {
                    if !lbl.is_empty() && lbl != "GND" {
                        // Avoid stacking labels when two wires share the same horizontal segment / fanout
                        let is_dup_fanout = self.project.wires[..wi]
                            .iter()
                            .any(|prev| prev.net.as_deref() == Some(lbl.as_str()));
                        if !is_dup_fanout {
                            // Keep RC_NODE and horizontal wire labels cleanly centered ABOVE their horizontal leg
                            // (away from component plates). Only drop PB1_BTN below when stacked directly under PB0_OUT.
                            let stacked_mcu_pin2 = w.from.starts_with("MCU")
                                && w.from.ends_with(":2")
                                && (p2.y - p1.y).abs() > 12.0;
                            let (lx, ly, align) = if stacked_mcu_pin2 {
                                (mid_x + 5.0 * z, p1.y + 8.0 * z, Align2::LEFT_TOP)
                            } else {
                                (p1.x + (mid_x - p1.x) * 0.5, p1.y - 7.0 * z, Align2::CENTER_BOTTOM)
                            };
                            painter.text(
                                Pos2::new(lx, ly),
                                align,
                                lbl,
                                FontId::monospace((8.6 * z).clamp(7.0, 12.0)),
                                colors.net_label,
                            );
                        }
                    }
                }
            }
        }

        // Wire junction dots where 2+ wires converge
        for (pin, &deg) in &pin_degree {
            if deg >= 2 {
                if let Some(&pt) = pin_pos.get(*pin) {
                    painter.circle_filled(pt, 3.3 * z.clamp(0.7, 1.4), colors.wire);
                }
            }
        }

        // Live rubber-band wire preview + snap reticle
        if self.tool == EditorTool::Wire {
            if let Some(hover) = response.hover_pos() {
                if let Some((snap_k, &snap_p)) = pin_pos
                    .iter()
                    .min_by(|a, b| a.1.distance(hover).partial_cmp(&b.1.distance(hover)).unwrap_or(std::cmp::Ordering::Equal))
                    .filter(|(_, &pt)| pt.distance(hover) <= 16.0)
                {
                    painter.circle_stroke(snap_p, 7.5, Stroke::new(1.6_f32, colors.wire_active));
                    painter.text(snap_p + Vec2::new(9.0, -9.0), Align2::LEFT_BOTTOM, snap_k, FontId::monospace(9.5), colors.wire_active);
                }
                if let Some(start) = &self.wire_start_pin {
                    if let Some(&p1) = pin_pos.get(start) {
                        let mid = Pos2::new(hover.x, p1.y);
                        let ps = Stroke::new(1.8_f32, colors.wire_active);
                        painter.line_segment([p1, mid], ps);
                        painter.line_segment([mid, hover], ps);
                    }
                }
            }
        }

        // Draw all IEEE/IEC component symbols on the active sheet
        for c in &self.project.components {
            if !sheet_matches(c) {
                continue;
            }
            let center = to_screen(c.x, c.y, self.sch_view);
            let is_sel = self.selected_id.as_deref() == Some(c.id.as_str());
            let led_ma = self.live_sim.led_currents_a.get(&c.id).copied().unwrap_or(0.0) * 1000.0;
            let led_bright = (led_ma / 15.0).clamp(0.0, 1.0) as f32;
            let pressed = self.live_sim.button_states.get(&c.id).copied().unwrap_or(false);

            paint_symbol(
                &painter,
                center,
                z,
                c.kind,
                c.angle,
                &c.value,
                &colors,
                is_sel,
                c.dnp,
                led_bright,
                pressed,
                1.0,
            );

            let mcu_note = if c.kind == ComponentKind::Mcu {
                Some(self.live_sim.arch.display_name())
            } else {
                None
            };
            paint_component_labels(&painter, c, center, z, &colors, mcu_note);

            // Pin connection dots / live Proteus logic state squares
            for p in 1..=c.kind.pin_count() {
                let key = format!("{}:{p}", c.id);
                if let Some(&pt) = pin_pos.get(&key) {
                    if self.show_pin_probes {
                        if let Some(&v) = pin_voltages.get(&key) {
                            let lcol = logic_dot_color(v, vdd);
                            let sq = Rect::from_center_size(pt, Vec2::splat(5.8 * z.clamp(0.75, 1.3)));
                            painter.rect_filled(sq, Rounding::same(1.0), lcol);
                            painter.rect_stroke(sq, Rounding::same(1.0), Stroke::new(0.7_f32, Color32::from_rgb(12, 16, 20)));
                            continue;
                        }
                    }
                    painter.circle_filled(pt, 2.5 * z.clamp(0.7, 1.3), colors.pin_dot);
                }
            }
        }

        // Hover live voltage probe tooltip over pins
        if let Some(hp) = response.hover_pos() {
            if let Some((pkey, &ppt)) = pin_pos
                .iter()
                .find(|(_, &pt)| pt.distance(hp) <= 9.0)
            {
                let net = netlist.pin_to_net.get(pkey).map(String::as_str).unwrap_or("NC");
                let v_str = pin_voltages
                    .get(pkey)
                    .map(|v| format!("{v:.3} V"))
                    .unwrap_or_else(|| "—".into());
                let txt = format!("{pkey}  [{net}]  {v_str}");
                let r = Rect::from_min_size(ppt + Vec2::new(10.0, -24.0), Vec2::new(txt.len() as f32 * 6.0 + 10.0, 17.0));
                painter.rect_filled(r, Rounding::same(3.0), Color32::from_rgba_unmultiplied(18, 22, 28, 232));
                painter.rect_stroke(r, Rounding::same(3.0), Stroke::new(1.0_f32, Palette::BORDER_STRONG));
                painter.text(r.left_center() + Vec2::new(5.0, 0.0), Align2::LEFT_CENTER, txt, FontId::monospace(9.5), Palette::TEXT);
            }
        }

        // Ghost symbol preview during placement
        if let (EditorTool::Place(kind), Some(hp)) = (self.tool, response.hover_pos()) {
            let (wx, wy) = to_world(hp, self.sch_view, self.sch_grid);
            let gp = to_screen(wx, wy, self.sch_view);
            paint_symbol(
                &painter,
                gp,
                z,
                kind,
                self.place_angle,
                kind.default_value(),
                &colors,
                true,
                false,
                0.0,
                false,
                0.6,
            );
        }

        // Right-click context menu on schematic sheet
        response.context_menu(|ui| {
            if ui.button("Select Tool (Esc)").clicked() {
                self.tool = EditorTool::Select;
                self.wire_start_pin = None;
                ui.close_menu();
            }
            if ui.button("Place Wire (W)").clicked() {
                self.tool = EditorTool::Wire;
                ui.close_menu();
            }
            if ui.button("Open Device Picker (P)").clicked() {
                self.left_open = true;
                self.left_tab = LeftTab::Devices;
                ui.close_menu();
            }
            ui.separator();
            if self.selected_id.is_some() {
                if ui.button("Rotate 90° (Space)").clicked() {
                    self.rotate_selected();
                    ui.close_menu();
                }
                if ui.button("Duplicate (Ctrl+D)").clicked() {
                    self.duplicate_selected();
                    ui.close_menu();
                }
                if ui.button("Cross-Probe to PCB").clicked() {
                    self.tab = Tab::Pcb;
                    if let Some(id) = self.selected_id.clone() {
                        self.cross_probe_focus(&id);
                    }
                    ui.close_menu();
                }
                if ui.button("Delete (Del)").clicked() {
                    self.delete_selected();
                    ui.close_menu();
                }
                ui.separator();
            }
            if ui.button("Switch Schematic Theme").clicked() {
                self.sch_theme = match self.sch_theme {
                    SchematicTheme::AltiumDark => SchematicTheme::ProteusLight,
                    SchematicTheme::ProteusLight => SchematicTheme::AltiumDark,
                };
                ui.close_menu();
            }
            if ui.button("Fit Sheet (F)").clicked() {
                self.sch_pending_fit = true;
                ui.close_menu();
            }
        });

        // Bottom Multi-Sheet Tab Bar (Altium SchDoc / Proteus sheet selector)
        ui.allocate_ui_with_layout(
            Vec2::new(avail.x, sheet_bar_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let bar = ui.max_rect();
                ui.painter().rect_filled(bar, Rounding::ZERO, Palette::CHROME_BG);
                ui.painter().line_segment([bar.left_top(), bar.right_top()], Stroke::new(1.0_f32, Palette::BORDER));
                ui.add_space(6.0);
                for sheet in self.custom_sheets.clone() {
                    let active = self.active_sheet == sheet;
                    let count = self
                        .project
                        .components
                        .iter()
                        .filter(|c| {
                            let s = if c.sheet.trim().is_empty() { "Main" } else { c.sheet.trim() };
                            s == sheet
                        })
                        .count();
                    let label = format!("{sheet} ({count})");
                    if ui.selectable_label(active, egui::RichText::new(label).size(10.5)).clicked() {
                        self.active_sheet = sheet;
                        self.sch_pending_fit = true;
                    }
                }
                if ui.small_button("+ Sheet").on_hover_text("Add a new schematic sheet").clicked() {
                    let mut idx = self.custom_sheets.len() + 1;
                    let new_name = loop {
                        let cand = format!("Sheet{idx}");
                        if !self.custom_sheets.iter().any(|s| s == &cand) {
                            break cand;
                        }
                        idx += 1;
                    };
                    self.custom_sheets.push(new_name.clone());
                    self.active_sheet = new_name.clone();
                    self.sch_pending_fit = true;
                    self.log_msg("info", format!("Created schematic sheet '{new_name}'. Set any part's Sheet field in Properties to move it."));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    ui.small(
                        egui::RichText::new(format!("Sheet {}/{}: {}", active_sheet_idx, total_sheets, self.active_sheet))
                            .color(Palette::TEXT_MUTED),
                    );
                });
            },
        );
    }

    // =========================================================================
    // Manufacturing / Fabrication Outputs
    // =========================================================================
    fn draw_manufacturing(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.export_kind, 0, "BOM (CSV)");
            ui.selectable_value(&mut self.export_kind, 1, "SPICE (.cir)");
            ui.selectable_value(&mut self.export_kind, 2, "KiCad (.kicad_pcb)");
            ui.selectable_value(&mut self.export_kind, 3, "Gerber (RS-274X)");
            ui.selectable_value(&mut self.export_kind, 4, "Excellon (.drl)");
            ui.selectable_value(&mut self.export_kind, 5, "Centroid (PnP)");
            ui.selectable_value(&mut self.export_kind, 6, "Project JSON");
            if self.export_kind == 3 {
                ui.separator();
                ui.small("Layer:");
                egui::ComboBox::from_id_salt("gerber_layer_cb")
                    .selected_text(&self.export_gerber_layer)
                    .width(74.0)
                    .show_ui(ui, |ui| {
                        for l in &self.project.layers {
                            ui.selectable_value(&mut self.export_gerber_layer, l.clone(), l);
                        }
                    });
            }
        });
        ui.separator();

        if self.cached_export.0 != self.export_kind
            || self.cached_export.1 != self.export_gerber_layer
            || self.cached_export.2 != self.project_rev
        {
            let text = match self.export_kind {
                0 => self.project.export_bom_csv(),
                1 => self.project.export_spice(),
                2 => export_kicad_pcb(&self.project),
                3 => export_gerber_layer(&self.project, &self.export_gerber_layer),
                4 => export_excellon_drill(&self.project),
                5 => export_centroid_csv(&self.project),
                _ => serde_json::to_string_pretty(&self.project).unwrap_or_default(),
            };
            self.cached_export = (
                self.export_kind,
                self.export_gerber_layer.clone(),
                self.project_rev,
                text,
            );
        }

        ui.horizontal(|ui| {
            if ui.button("Copy to Clipboard").clicked() {
                ui.ctx().copy_text(self.cached_export.3.clone());
                self.status_line = "Copied export output to clipboard.".into();
            }
            if ui.button("Save Export File...").clicked() {
                let ext = match self.export_kind {
                    0 => "bom.csv",
                    1 => "circuit.cir",
                    2 => "board.kicad_pcb",
                    3 => "layer.gbr",
                    4 => "drill.drl",
                    5 => "centroid.csv",
                    _ => "project.json",
                };
                if let Ok(path) = std::env::current_dir().map(|d| d.join(ext)) {
                    match std::fs::write(&path, &self.cached_export.3) {
                        Ok(()) => {
                            self.json_import_status = format!("Saved to {}", path.display());
                            self.log_msg("info", format!("Exported {}", path.display()));
                        }
                        Err(e) => self.json_import_status = format!("Save error: {e}"),
                    }
                }
            }
            if self.export_kind == 6 && ui.button("Import Edited JSON").clicked() {
                match serde_json::from_str::<Project>(&self.cached_export.3) {
                    Ok(p) => {
                        self.load_demo(p);
                        self.json_import_status = "Project JSON imported cleanly.".into();
                    }
                    Err(e) => self.json_import_status = format!("JSON error: {e}"),
                }
            }
            if !self.json_import_status.is_empty() {
                ui.small(&self.json_import_status);
            }
        });

        egui::ScrollArea::both().show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.cached_export.3)
                    .code_editor()
                    .desired_width(f32::INFINITY),
            );
        });
    }

    // =========================================================================
    // Modals (File Open/Save JSON, Shortcuts, About)
    // =========================================================================
    fn draw_modals(&mut self, ctx: &egui::Context) {
        if let Some(is_save) = self.show_file_modal {
            let mut close = false;
            egui::Window::new(if is_save { "Save Project JSON" } else { "Open Project JSON" })
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("File path:");
                    ui.add(egui::TextEdit::singleline(&mut self.file_path_buf).desired_width(380.0));
                    ui.horizontal(|ui| {
                        if ui.button(if is_save { "Save" } else { "Open" }).clicked() {
                            if is_save {
                                match serde_json::to_string_pretty(&self.project)
                                    .map_err(|e| e.to_string())
                                    .and_then(|s| std::fs::write(&self.file_path_buf, s).map_err(|e| e.to_string()))
                                {
                                    Ok(()) => self.log_msg("info", format!("Saved project to {}", self.file_path_buf)),
                                    Err(e) => self.log_msg("error", format!("Save failed: {e}")),
                                }
                            } else {
                                match std::fs::read_to_string(&self.file_path_buf)
                                    .map_err(|e| e.to_string())
                                    .and_then(|s| serde_json::from_str::<Project>(&s).map_err(|e| e.to_string()))
                                {
                                    Ok(p) => self.load_demo(p),
                                    Err(e) => self.log_msg("error", format!("Open failed: {e}")),
                                }
                            }
                            close = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                self.show_file_modal = None;
            }
        }

        if self.show_shortcuts_modal {
            let mut open = self.show_shortcuts_modal;
            egui::Window::new("Keyboard Shortcuts")
                .open(&mut open)
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    egui::Grid::new("sc_grid").striped(true).spacing([20.0, 4.0]).show(ui, |ui| {
                        for (k, desc) in [
                            ("1 / F1", "Schematic (Main.SchDoc)"),
                            ("2", "PCB Layout (Board.PcbDoc)"),
                            ("3", "3D Board View"),
                            ("4 / 5 / 6 / 7", "Sim / Registers / IDE / Fabrication"),
                            ("W", "Place Wire (Schematic)"),
                            ("P", "Open Device Picker"),
                            ("T", "Push-and-Shove Route (PCB)"),
                            ("V", "Place Via (PCB)"),
                            ("Shift+S", "Single-Layer Mode (PCB)"),
                            ("Space / R", "Rotate selected or ghost symbol"),
                            ("F / Home", "Fit view to document / board"),
                            ("Right/Mid Drag", "Pan canvas"),
                            ("Scroll Wheel", "Zoom to cursor"),
                            ("F12 / F10", "Play/Pause Live Sim / Step Once"),
                            ("Ctrl+Z / Ctrl+Y", "Undo / Redo"),
                            ("Ctrl+D / Del", "Duplicate / Delete selected"),
                            ("Ctrl+S / Ctrl+O", "Save / Open Project JSON"),
                            ("Esc", "Cancel tool / return to Select"),
                        ] {
                            ui.monospace(egui::RichText::new(k).color(Palette::ACCENT_HI));
                            ui.label(desc);
                            ui.end_row();
                        }
                    });
                });
            self.show_shortcuts_modal = open;
        }

        if self.show_about_modal {
            let mut open = self.show_about_modal;
            egui::Window::new("About Brodus EDA")
                .open(&mut open)
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.heading(format!("Brodus Rust EDA v{}", env!("CARGO_PKG_VERSION")));
                    ui.label("Native Apache-2.0 desktop EDA & embedded systems workbench.");
                    ui.small("Schematic capture · 4-layer PCB & Push-Shove routing · Z-layered Live 3D View · SPICE & Multi-MCU Co-Simulation · Oscilloscope & Bode Plot · Registers · PlatformIO IDE · BYOK AI Copilot");
                });
            self.show_about_modal = open;
        }
    }

    // =========================================================================
    // AI Tool Bridge
    // =========================================================================
    fn ai_context_snapshot(&self) -> String {
        let tab_name = match self.tab {
            Tab::Schematic => "Schematic",
            Tab::Pcb => "PCB Layout",
            Tab::Pcb3D => "Live 3D PCB",
            Tab::Simulation => "Simulation & Scopes",
            Tab::Registers => "Animated Registers",
            Tab::EmbeddedIde => "PlatformIO Embedded IDE",
            Tab::SaturnPcb => "Saturn PCB Engineering Toolkit",
            Tab::RtosSim => "SimSo RTOS Multiprocessor Simulator",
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
        let res: Result<Value, String> = (|| -> Result<Value, String> {
            match call.name.as_str() {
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
                        sheet: self.active_sheet.clone(),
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
                        "step" => { self.live_sim.step_once(); }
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
                "saturn_pcb_calc" => {
                    let calc = call.arguments.get("calc").and_then(|v| v.as_str()).unwrap_or("impedance");
                    self.tab = Tab::SaturnPcb;
                    match calc {
                        "conductor" => {
                            if let Some(v) = call.arguments.get("width_mm").and_then(|v| v.as_f64()) { self.saturn_panel.conductor.width_mm = v; }
                            if let Some(v) = call.arguments.get("copper_oz").and_then(|v| v.as_f64()) { self.saturn_panel.conductor.copper_oz = v; }
                            Ok(serde_json::to_value(brodus_saturn::calc_conductor_properties(&self.saturn_panel.conductor)).map_err(|e| e.to_string())?)
                        }
                        "diff_pair" => {
                            if let Some(v) = call.arguments.get("width_mm").and_then(|v| v.as_f64()) { self.saturn_panel.diff_pair.width_mm = v; }
                            if let Some(v) = call.arguments.get("spacing_mm").and_then(|v| v.as_f64()) { self.saturn_panel.diff_pair.spacing_mm = v; }
                            if let Some(v) = call.arguments.get("height_mm").and_then(|v| v.as_f64()) { self.saturn_panel.diff_pair.height_mm = v; }
                            Ok(serde_json::to_value(brodus_saturn::calc_differential_pair(&self.saturn_panel.diff_pair)).map_err(|e| e.to_string())?)
                        }
                        "via" => Ok(serde_json::to_value(brodus_saturn::calc_via_properties(&self.saturn_panel.via)).map_err(|e| e.to_string())?),
                        "spacing" => {
                            let v = call.arguments.get("voltage").and_then(|v| v.as_f64()).unwrap_or(self.saturn_panel.spacing_v);
                            self.saturn_panel.spacing_v = v;
                            Ok(serde_json::to_value(brodus_saturn::calc_conductor_spacing(v, false, self.saturn_panel.spacing_class)).map_err(|e| e.to_string())?)
                        }
                        _ => {
                            if let Some(v) = call.arguments.get("width_mm").and_then(|v| v.as_f64()) { self.saturn_panel.impedance.width_mm = v; }
                            if let Some(v) = call.arguments.get("height_mm").and_then(|v| v.as_f64()) { self.saturn_panel.impedance.height_mm = v; }
                            if let Some(v) = call.arguments.get("er").and_then(|v| v.as_f64()) { self.saturn_panel.impedance.er = v; }
                            if let Some(v) = call.arguments.get("target_z0").and_then(|v| v.as_f64()) { self.saturn_panel.impedance.target_z0_ohm = Some(v); }
                            Ok(serde_json::to_value(brodus_saturn::calc_conductor_impedance(&self.saturn_panel.impedance)).map_err(|e| e.to_string())?)
                        }
                    }
                }
                "rtos_simso_run" => {
                    let action = call.arguments.get("action").and_then(|v| v.as_str()).unwrap_or("simulate");
                    self.tab = Tab::RtosSim;
                    if let Some(n) = call.arguments.get("cpus").and_then(|v| v.as_u64()) {
                        self.rtos_panel.config.processors = (0..n.clamp(1, 8) as u32).map(brodus_rtos::ProcessorSpec::standard).collect();
                    }
                    if let Some(d) = call.arguments.get("duration_ms").and_then(|v| v.as_f64()) {
                        self.rtos_panel.config.duration_ms = d.clamp(10.0, 2000.0);
                    }
                    match action {
                        "analyze" => Ok(serde_json::to_value(brodus_rtos::analyze_schedulability(&self.rtos_panel.config)).map_err(|e| e.to_string())?),
                        "compare" => {
                            let rows = brodus_rtos::compare_schedulers(
                                &self.rtos_panel.config,
                                &[brodus_rtos::SchedulerKind::PRm, brodus_rtos::SchedulerKind::PEdf, brodus_rtos::SchedulerKind::GEdf, brodus_rtos::SchedulerKind::Edzl, brodus_rtos::SchedulerKind::Run],
                            );
                            self.rtos_panel.comparison = rows.clone();
                            Ok(serde_json::to_value(rows).map_err(|e| e.to_string())?)
                        }
                        "export_freertos" => {
                            let code = brodus_rtos::generate_freertos_c(&self.rtos_panel.config);
                            self.rtos_panel.exported_code = code.clone();
                            self.rtos_panel.export_label = "FreeRTOS C Code".into();
                            Ok(json!({ "code": code }))
                        }
                        "export_zephyr" => {
                            let code = brodus_rtos::generate_zephyr_c(&self.rtos_panel.config);
                            self.rtos_panel.exported_code = code.clone();
                            self.rtos_panel.export_label = "Zephyr C Code".into();
                            Ok(json!({ "code": code }))
                        }
                        "export_xml" => {
                            let xml = brodus_rtos::export_simso_xml(&self.rtos_panel.config);
                            self.rtos_panel.exported_code = xml.clone();
                            self.rtos_panel.export_label = "SimSo XML".into();
                            Ok(json!({ "xml": xml }))
                        }
                        _ => {
                            self.rtos_panel.rerun();
                            Ok(serde_json::to_value(&self.rtos_panel.result).map_err(|e| e.to_string())?)
                        }
                    }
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
                        "saturn" | "saturn_pcb" => Tab::SaturnPcb,
                        "rtos" | "simso" => Tab::RtosSim,
                        "manufacturing" | "mfg" => Tab::Manufacturing,
                        _ => Tab::Pcb3D,
                    };
                    Ok(json!({ "active_tab": t }))
                }
                other => Err(format!("Unknown AI tool '{other}'")),
            }
        })();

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
                AiEvent::Status(st) => self.ai_panel.status_line = st,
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
        if matches!(
            self.tab,
            Tab::Schematic | Tab::Pcb3D | Tab::Registers | Tab::EmbeddedIde
        ) {
            self.live_sim.tick_frame(dt, ctx);
        }

        // 1. Classic Desktop Menu Bar
        egui::TopBottomPanel::top("menu_bar")
            .frame(egui::Frame::none().fill(Palette::CHROME_BG).inner_margin(egui::Margin::symmetric(8.0, 2.0)))
            .show(ctx, |ui| self.draw_menu_bar(ui, ctx));

        // 2. Single-Row Contextual CAD Toolbar
        egui::TopBottomPanel::top("cad_toolbar")
            .frame(
                egui::Frame::none()
                    .fill(Palette::TOOLBAR_BG)
                    .stroke(Stroke::new(1.0_f32, Palette::BORDER))
                    .inner_margin(egui::Margin::symmetric(8.0, 4.0)),
            )
            .show(ctx, |ui| self.draw_toolbar_clean(ui));

        // 3. Altium/Proteus Document Tab Bar
        egui::TopBottomPanel::top("doc_tabs")
            .frame(
                egui::Frame::none()
                    .fill(Palette::CHROME_BG)
                    .stroke(Stroke::new(1.0_f32, Palette::BORDER))
                    .inner_margin(egui::Margin::symmetric(6.0, 2.0)),
            )
            .show(ctx, |ui| self.draw_document_tabs(ui));

        // 4. Always-Visible Proteus VCR Simulation Transport + Status Bar
        egui::TopBottomPanel::bottom("status_transport_bar")
            .frame(
                egui::Frame::none()
                    .fill(Palette::CHROME_BG)
                    .stroke(Stroke::new(1.0_f32, Palette::BORDER))
                    .inner_margin(egui::Margin::symmetric(8.0, 3.0)),
            )
            .show(ctx, |ui| self.draw_status_and_transport_bar(ui));

        // 5. Collapsible Bottom Messages / ERC / DRC / UART Dock
        if self.bottom_open && matches!(self.tab, Tab::Schematic | Tab::Pcb | Tab::Pcb3D) {
            egui::TopBottomPanel::bottom("bottom_messages_dock")
                .resizable(true)
                .default_height(115.0)
                .min_height(72.0)
                .max_height(260.0)
                .frame(
                    egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .stroke(Stroke::new(1.0_f32, Palette::BORDER))
                        .inner_margin(egui::Margin::symmetric(8.0, 4.0)),
                )
                .show(ctx, |ui| self.draw_bottom_dock(ui));
        }

        // 6. Left Dock: Projects Navigator / Proteus Device Picker
        if self.left_open && matches!(self.tab, Tab::Schematic | Tab::Pcb | Tab::Pcb3D) {
            egui::SidePanel::left("left_navigator_dock")
                .resizable(true)
                .default_width(215.0)
                .min_width(175.0)
                .max_width(340.0)
                .frame(
                    egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .stroke(Stroke::new(1.0_f32, Palette::BORDER))
                        .inner_margin(egui::Margin::symmetric(8.0, 6.0)),
                )
                .show(ctx, |ui| self.draw_left_dock(ui));
        }

        // 7. Right Dock: Editable Properties Inspector
        if self.right_open && matches!(self.tab, Tab::Schematic | Tab::Pcb | Tab::Pcb3D) {
            egui::SidePanel::right("right_properties_dock")
                .resizable(true)
                .default_width(250.0)
                .min_width(210.0)
                .max_width(380.0)
                .frame(
                    egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .stroke(Stroke::new(1.0_f32, Palette::BORDER))
                        .inner_margin(egui::Margin::symmetric(8.0, 6.0)),
                )
                .show(ctx, |ui| self.draw_properties_inspector(ui));
        }

        // 8. Optional AI Copilot Dock
        if self.ai_panel.open {
            let snapshot = self.ai_context_snapshot();
            egui::SidePanel::right("ai_copilot_dock")
                .resizable(true)
                .default_width(320.0)
                .min_width(260.0)
                .frame(
                    egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .stroke(Stroke::new(1.0_f32, Palette::BORDER))
                        .inner_margin(egui::Margin::symmetric(8.0, 6.0)),
                )
                .show(ctx, |ui| self.ai_panel.draw_ui(ui, snapshot));
        }

        // 9. Central Workspace Viewport
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::from_rgb(16, 19, 24)))
            .show(ctx, |ui| match self.tab {
                Tab::Schematic => self.draw_schematic(ui),
                Tab::Pcb => {
                    let out = draw_pcb_workspace(
                        ui,
                        &mut self.project,
                        &mut self.pcb_state,
                        &mut self.selected_id,
                        &self.cached_ratsnest,
                        &self.cached_zones,
                        &self.drc,
                        &mut self.history.drag_snapshot,
                    );
                    if let Some(snap) = out.push_undo {
                        self.history.push(snap);
                    }
                    if let Some(msg) = out.status_msg {
                        self.log_msg("info", msg);
                    }
                    if out.project_mutated {
                        self.on_project_changed(false);
                    }
                    if out.cross_probe_to_sch {
                        self.tab = Tab::Schematic;
                    }
                    if out.want_autoroute {
                        self.trigger_autoroute();
                    }
                }
                Tab::Pcb3D => {
                    let (dir, out_p, inp) = self
                        .live_sim
                        .mcu
                        .as_ref()
                        .map(|m| (m.gpio_dir(), m.gpio_out(), m.gpio_in()))
                        .unwrap_or((0, 0, 0));
                    let snap = LiveSnapshot3D {
                        arch: self.live_sim.arch,
                        anim_phase: self.live_sim.anim_phase,
                        node_voltages: &self.live_sim.node_voltages,
                        led_currents_a: &self.live_sim.led_currents_a,
                        button_states: &self.live_sim.button_states,
                        gpio_dir: dir,
                        gpio_out: out_p,
                        gpio_in: inp,
                        uart_log: &self.live_sim.uart_log,
                        last_error: self.live_sim.last_error.as_deref(),
                        scope_values: &self.live_sim.scope_values_cache,
                    };
                    if let Some(btn_id) = draw_3d_viewport(
                        ui,
                        &self.project,
                        &self.cached_zones,
                        &mut self.cam3d,
                        &mut self.opts3d,
                        self.selected_id.as_deref(),
                        &snap,
                        &mut self.live_sim.hit_buttons,
                    ) {
                        self.live_sim.toggle_button(&btn_id);
                        self.log_msg(
                            "info",
                            format!(
                                "3D button {btn_id} -> {}",
                                if self.live_sim.button_states.get(&btn_id).copied().unwrap_or(false) { "PRESSED" } else { "RELEASED" }
                            ),
                        );
                    }
                }
                Tab::Simulation => {
                    let rerun = egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                draw_simulation_view(
                                    ui,
                                    &mut self.sim_state,
                                    SimData {
                                        project: &self.project,
                                        dc_res: self.dc_res.as_ref(),
                                        tran_res: self.tran_res.as_ref(),
                                        ac_res: self.ac_res.as_ref(),
                                        mcu_res: self.mcu_res.as_ref(),
                                        mixed_res: self.mixed_res.as_ref(),
                                        sim_error: self.sim_error.as_deref(),
                                        hex_editor: &mut self.hex_editor,
                                    },
                                )
                            })
                            .inner
                        })
                        .inner;
                    if rerun {
                        self.run_simulations();
                    }
                }
                Tab::Registers => {
                    egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| {
                            let mut mutated = false;
                            let mut injected = None;
                            if let Some(mcu) = &mut self.live_sim.mcu {
                                let out = self.reg_panel.draw(ui, ctx, mcu, dt, false);
                                mutated = out.register_mutated;
                                injected = out.injected_code;
                            } else {
                                ui.label("No active MCU session — open a demo project or press Play.");
                            }
                            if mutated {
                                self.live_sim.step_once();
                            }
                            if let Some(code) = injected {
                                self.ide_panel.insert_code_snippet(&code);
                                self.tab = Tab::EmbeddedIde;
                            }
                        });
                }
                Tab::EmbeddedIde => {
                    egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .inner_margin(egui::Margin::same(10.0))
                        .show(ui, |ui| {
                            let mut flash_req = None;
                            if let Some(mcu) = &mut self.live_sim.mcu {
                                let out = self.ide_panel.draw(ui, ctx, &mut self.reg_panel, mcu, dt);
                                flash_req = out.flash_to_sim;
                            } else {
                                ui.label("No active MCU session — open a demo project or press Play.");
                            }
                            if let Some((arch, prog)) = flash_req {
                                self.hex_editor = prog;
                                self.live_sim.arch = arch;
                                self.live_sim.reset(&self.project, &self.hex_editor);
                                self.live_sim.playing = true;
                                self.tab = Tab::Pcb3D;
                            }
                        });
                }
                Tab::SaturnPcb => {
                    egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| self.saturn_panel.show(ui));
                }
                Tab::RtosSim => {
                    egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| self.rtos_panel.show(ui));
                }
                Tab::Manufacturing => {
                    egui::Frame::none()
                        .fill(Palette::PANEL_BG)
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| self.draw_manufacturing(ui));
                }
            });

        self.draw_modals(ctx);
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("Brodus EDA v{} — Schematic, PCB, 3D & Embedded Workbench", env!("CARGO_PKG_VERSION")))
            .with_inner_size([1280.0, 740.0])
            .with_min_inner_size([960.0, 580.0])
            .with_maximized(true)
            .with_icon(app_icon_rgba(64)),
        ..Default::default()
    };
    eframe::run_native(
        "Brodus EDA",
        options,
        Box::new(|cc| {
            apply_theme(&cc.egui_ctx);
            Ok(Box::new(BrodusApp::default()))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcb_3d::{hit_test_3d_button, voltage_to_color, Vec3};

    #[test]
    fn orbit_3d_projection_center_and_near_plane_cull() {
        let cam = OrbitCamera3D::for_board(60.0, 40.0);
        let center = Pos2::new(400.0, 300.0);
        let p = cam.project(center, cam.target).unwrap();
        assert!((p.screen.x - center.x).abs() < 1e-3);
        assert!((p.screen.y - center.y).abs() < 1e-3);
        let behind = Vec3::new(cam.target.x, cam.target.y, -500.0);
        let cam_down = OrbitCamera3D { pitch: 0.0, ..cam };
        assert!(cam_down.project(center, behind).is_none());
        assert!(cam.viewing_top());
        let mut cam_bot = cam;
        cam_bot.set_preset_bottom(60.0, 40.0);
        assert!(!cam_bot.viewing_top());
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

        for _ in 0..80 {
            hist.push(proj.clone());
        }
        assert!(hist.undo.len() <= HistoryStack::MAX_LEN);
    }

    #[test]
    fn rename_component_updates_wire_endpoints() {
        let mut proj = Project::demo_rc_filter();
        assert!(rename_component_with_wires(&mut proj, "R1", "R10"));
        assert!(proj.components.iter().any(|c| c.id == "R10"));
        assert!(proj.wires.iter().any(|w| w.to == "R10:1"));
        assert!(proj.wires.iter().any(|w| w.from == "R10:2"));
        assert!(!rename_component_with_wires(&mut proj, "R10", "C1")); // duplicate rejected
    }

    #[test]
    fn multi_sheet_defaults_and_part_isolation() {
        let mut app = BrodusApp::default();
        assert_eq!(app.active_sheet, "Main");
        assert!(app.custom_sheets.contains(&"Main".to_string()));
        app.custom_sheets.push("Power".into());
        app.active_sheet = "Power".into();
        let mut c = Project::demo_rc_filter().components[1].clone();
        c.id = "R99".into();
        c.sheet = "Power".into();
        app.project.components.push(c);
        let main_count = app.project.components.iter().filter(|x| x.sheet == "Main").count();
        let pwr_count = app.project.components.iter().filter(|x| x.sheet == "Power").count();
        assert!(main_count > 0 && pwr_count == 1);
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

        let r1 = app.execute_ai_tool(&ToolCall {
            id: "c1".into(),
            name: "reg_write".into(),
            arguments: json!({"target": "GPIOA_ODR", "value": 1, "inject_code": true}),
        });
        assert!(!r1.is_error);
        assert_eq!(app.live_sim.mcu.as_ref().unwrap().gpio_out() & 1, 1);

        let r2 = app.execute_ai_tool(&ToolCall {
            id: "c2".into(),
            name: "ide_action".into(),
            arguments: json!({"action": "build"}),
        });
        assert!(!r2.is_error);
        assert_eq!(r2.output["ok"], true);

        let r3 = app.execute_ai_tool(&ToolCall {
            id: "c3".into(),
            name: "datasheet_lookup".into(),
            arguments: json!({"part": "ESP32-C3", "pull_live": false}),
        });
        assert!(!r3.is_error);
        assert_eq!(r3.output["manufacturer"], "Espressif");

        let mut anim = panels::BitAnimState::default();
        anim.sample(false);
        anim.sample(true);
        assert_eq!(anim.flip_progress, 1.0);
        assert!(anim.tick(0.016));
        assert!(anim.flip_progress < 1.0);
    }

    #[test]
    fn ai_tool_bridge_saturn_pcb_and_simso_rtos() {
        let mut app = BrodusApp::default();
        let s1 = app.execute_ai_tool(&ToolCall {
            id: "s1".into(),
            name: "saturn_pcb_calc".into(),
            arguments: json!({"calc": "impedance", "width_mm": 0.28, "height_mm": 0.15, "er": 4.4, "target_z0": 50.0}),
        });
        assert!(!s1.is_error);
        assert!(s1.output["z0_ohm"].as_f64().unwrap() > 40.0);

        let r1 = app.execute_ai_tool(&ToolCall {
            id: "r1".into(),
            name: "rtos_simso_run".into(),
            arguments: json!({"action": "simulate", "cpus": 2, "duration_ms": 100.0}),
        });
        assert!(!r1.is_error);
        assert_eq!(r1.output["total_deadline_misses"], 0);

        let r2 = app.execute_ai_tool(&ToolCall {
            id: "r2".into(),
            name: "rtos_simso_run".into(),
            arguments: json!({"action": "export_freertos"}),
        });
        assert!(!r2.is_error);
        assert!(r2.output["code"].as_str().unwrap().contains("xTaskCreatePinnedToCore"));
    }
}
