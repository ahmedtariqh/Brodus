use brodus_core::{CheckFinding, Project};
use brodus_pcb::{
    autoroute_project, compute_ratsnest, export_gerber_layer, export_kicad_pcb, run_drc,
    AutorouteReport,
};
use brodus_sim::mcu::{McuCore, McuRunResult};
use brodus_sim::{simulate_ac, simulate_dc, simulate_transient, AcResult, DcResult, TransientResult};
use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Schematic,
    Pcb,
    Simulation,
    Manufacturing,
}

struct BrodusApp {
    tab: Tab,
    project: Project,
    show_front: bool,
    show_back: bool,
    show_ratsnest: bool,
    erc: Vec<CheckFinding>,
    drc: Vec<CheckFinding>,
    last_route: Option<AutorouteReport>,
    dc_res: Option<DcResult>,
    tran_res: Option<TransientResult>,
    ac_res: Option<AcResult>,
    mcu_res: Option<McuRunResult>,
    sim_error: Option<String>,
    export_tab: usize,
}

impl Default for BrodusApp {
    fn default() -> Self {
        let mut app = Self {
            tab: Tab::Schematic,
            project: Project::demo_rc_filter(),
            show_front: true,
            show_back: true,
            show_ratsnest: true,
            erc: Vec::new(),
            drc: Vec::new(),
            last_route: None,
            dc_res: None,
            tran_res: None,
            ac_res: None,
            mcu_res: None,
            sim_error: None,
            export_tab: 0,
        };
        app.refresh_checks_and_sim();
        app
    }
}

impl BrodusApp {
    fn load_demo(&mut self, proj: Project) {
        self.project = proj;
        self.last_route = None;
        self.refresh_checks_and_sim();
    }

    fn refresh_checks_and_sim(&mut self) {
        self.erc = self.project.run_erc();
        self.drc = run_drc(&self.project);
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
        let mut mcu = McuCore::demo_blink_uart(10);
        self.mcu_res = Some(mcu.run(80, 5));
    }

    fn draw_schematic(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size();
        let (response, painter) = ui.allocate_painter(avail, Sense::hover());
        let rect = response.rect;

        painter.rect_filled(rect, 0.0, Color32::from_rgb(18, 22, 28));

        // Grid
        let grid_step = 24.0;
        let grid_col = Color32::from_rgb(30, 36, 46);
        let mut gx = rect.left();
        while gx < rect.right() {
            painter.line_segment([Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())], Stroke::new(1.0, grid_col));
            gx += grid_step;
        }
        let mut gy = rect.top();
        while gy < rect.bottom() {
            painter.line_segment([Pos2::new(rect.left(), gy), Pos2::new(rect.right(), gy)], Stroke::new(1.0, grid_col));
            gy += grid_step;
        }

        let origin = rect.left_top() + Vec2::new(40.0, 30.0);
        let scale = 1.35f32;
        let to_screen = |x: f64, y: f64| -> Pos2 {
            origin + Vec2::new(x as f32 * scale, y as f32 * scale)
        };

        // Map pin positions
        let mut pin_pos = std::collections::HashMap::new();
        for c in &self.project.components {
            let center = to_screen(c.x, c.y);
            let n_pins = c.kind.pin_count();
            if n_pins == 1 {
                pin_pos.insert(format!("{}:1", c.id), center + Vec2::new(0.0, -14.0));
            } else if n_pins == 2 {
                pin_pos.insert(format!("{}:1", c.id), center + Vec2::new(-28.0, 0.0));
                pin_pos.insert(format!("{}:2", c.id), center + Vec2::new(28.0, 0.0));
            } else {
                for p in 1..=n_pins {
                    let dy = (p as f32 - (n_pins as f32 + 1.0) * 0.5) * 14.0;
                    pin_pos.insert(format!("{}:{p}", c.id), center + Vec2::new(-28.0, dy));
                }
            }
        }

        // Draw wires
        let wire_stroke = Stroke::new(2.0, Color32::from_rgb(76, 209, 132));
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

        // Draw components
        for c in &self.project.components {
            let center = to_screen(c.x, c.y);
            let body = Rect::from_center_size(center, Vec2::new(52.0, 30.0));
            painter.rect_filled(body, 4.0, Color32::from_rgb(35, 44, 58));
            painter.rect_stroke(body, 4.0, Stroke::new(1.6, Color32::from_rgb(110, 175, 255)));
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
                    painter.circle_filled(pt, 3.5, Color32::from_rgb(255, 110, 110));
                }
            }
        }
    }

    fn draw_pcb(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size();
        let (response, painter) = ui.allocate_painter(avail, Sense::hover());
        let rect = response.rect;
        painter.rect_filled(rect, 0.0, Color32::from_rgb(15, 18, 22));

        let margin = 32.0;
        let sx = (rect.width() - margin * 2.0) / self.project.width.max(1.0) as f32;
        let sy = (rect.height() - margin * 2.0) / self.project.height.max(1.0) as f32;
        let scale = sx.min(sy).max(2.0);
        let origin = rect.left_top() + Vec2::new(margin, margin);
        let to_pcb = |x: f64, y: f64| -> Pos2 {
            origin + Vec2::new(x as f32 * scale, y as f32 * scale)
        };

        // Board substrate
        let board_rect = Rect::from_min_max(
            to_pcb(0.0, 0.0),
            to_pcb(self.project.width, self.project.height),
        );
        painter.rect_filled(board_rect, 2.0, Color32::from_rgb(20, 48, 34));
        painter.rect_stroke(board_rect, 2.0, Stroke::new(2.0, Color32::from_rgb(235, 200, 75)));

        // Traces
        for tr in &self.project.traces {
            let is_front = tr.layer == "F.Cu";
            if (is_front && !self.show_front) || (!is_front && !self.show_back) {
                continue;
            }
            let col = if is_front {
                Color32::from_rgb(235, 82, 82)
            } else {
                Color32::from_rgb(76, 148, 255)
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
            painter.text(
                center + Vec2::new(0.0, -14.0),
                Align2::CENTER_BOTTOM,
                &c.id,
                FontId::monospace(11.0),
                Color32::from_rgb(235, 235, 240),
            );
            for (_, pt, dia, drill) in c.pad_positions() {
                let p = to_pcb(pt.x, pt.y);
                painter.circle_filled(p, (dia as f32 * 0.5 * scale).max(4.5), Color32::from_rgb(230, 178, 70));
                painter.circle_filled(p, (drill as f32 * 0.5 * scale).max(2.0), Color32::from_rgb(18, 22, 28));
            }
        }

        // Ratsnest airwires
        if self.show_ratsnest {
            let airwires = compute_ratsnest(&self.project);
            let st = Stroke::new(1.2, Color32::from_rgb(180, 220, 255));
            for aw in airwires {
                painter.line_segment([to_pcb(aw.from.x, aw.from.y), to_pcb(aw.to.x, aw.to.y)], st);
            }
        }
    }

    fn draw_simulation(&self, ui: &mut egui::Ui) {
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
                ui.add_space(12.0);
            }

            if let Some(tr) = &self.tran_res {
                ui.heading("Transient Oscilloscope (Backward-Euler SPICE)");
                let (resp, painter) = ui.allocate_painter(Vec2::new(ui.available_width(), 200.0), Sense::hover());
                let rect = resp.rect;
                painter.rect_filled(rect, 4.0, Color32::from_rgb(14, 18, 22));
                painter.rect_stroke(rect, 4.0, Stroke::new(1.0, Color32::from_rgb(60, 72, 90)));

                let t_max = tr.time.last().copied().unwrap_or(1.0).max(1e-9);
                let mut v_min = 0.0f64;
                let mut v_max = 5.0f64;
                for vals in tr.traces.values() {
                    for &v in vals {
                        v_min = v_min.min(v);
                        v_max = v_max.max(v);
                    }
                }
                let span = (v_max - v_min).max(1.0);
                let palette = [
                    Color32::from_rgb(90, 220, 140),
                    Color32::from_rgb(255, 200, 80),
                    Color32::from_rgb(100, 175, 255),
                    Color32::from_rgb(255, 110, 160),
                ];
                for (idx, (name, vals)) in tr.traces.iter().enumerate() {
                    let col = palette[idx % palette.len()];
                    painter.text(
                        rect.left_top() + Vec2::new(10.0 + idx as f32 * 85.0, 10.0),
                        Align2::LEFT_TOP,
                        name,
                        FontId::monospace(11.0),
                        col,
                    );
                    let stroke = Stroke::new(1.8, col);
                    for i in 1..vals.len() {
                        let x0 = rect.left() + (tr.time[i - 1] / t_max) as f32 * rect.width();
                        let x1 = rect.left() + (tr.time[i] / t_max) as f32 * rect.width();
                        let y0 = rect.bottom() - ((vals[i - 1] - v_min) / span) as f32 * (rect.height() - 24.0) - 8.0;
                        let y1 = rect.bottom() - ((vals[i] - v_min) / span) as f32 * (rect.height() - 24.0) - 8.0;
                        painter.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], stroke);
                    }
                }
                ui.add_space(12.0);
            }

            if let Some(ac) = &self.ac_res {
                ui.heading("AC Frequency Sweep (Bode Magnitude)");
                ui.label(format!(
                    "Swept {} log-spaced points from {:.1} Hz to {:.0} Hz",
                    ac.frequencies.len(),
                    ac.frequencies.first().copied().unwrap_or(0.0),
                    ac.frequencies.last().copied().unwrap_or(0.0)
                ));
                ui.add_space(12.0);
            }

            if let Some(mcu) = &self.mcu_res {
                ui.heading("Virtual AVR MCU Co-Simulation (GPIO + UART)");
                ui.monospace(format!("UART TX Monitor: {:?}", mcu.uart_output));
                let bits: String = mcu
                    .samples
                    .iter()
                    .map(|s| if (s.port_b & 1) != 0 { 'H' } else { '_' })
                    .collect();
                ui.monospace(format!("PORTB.0 Logic Trace: [{bits}] ({} cycles)", mcu.cycles_executed));
            }
        });
    }

    fn draw_manufacturing(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.export_tab, 0, "BOM (CSV)");
            ui.selectable_value(&mut self.export_tab, 1, "SPICE (.cir)");
            ui.selectable_value(&mut self.export_tab, 2, "KiCad (.kicad_pcb)");
            ui.selectable_value(&mut self.export_tab, 3, "Gerber (F.Cu)");
        });
        ui.separator();
        let text = match self.export_tab {
            0 => self.project.export_bom_csv(),
            1 => self.project.export_spice(),
            2 => export_kicad_pcb(&self.project),
            _ => export_gerber_layer(&self.project, "F.Cu"),
        };
        egui::ScrollArea::both().show(ui, |ui| {
            ui.monospace(text);
        });
    }
}

impl eframe::App for BrodusApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.strong("BRODUS RUST EDA v0.5.0");
                ui.separator();
                ui.selectable_value(&mut self.tab, Tab::Schematic, "Schematic");
                ui.selectable_value(&mut self.tab, Tab::Pcb, "PCB Layout");
                ui.selectable_value(&mut self.tab, Tab::Simulation, "Simulation & MCU");
                ui.selectable_value(&mut self.tab, Tab::Manufacturing, "Manufacturing");
                ui.separator();
                if ui.button("Demo: RC Filter").clicked() {
                    self.load_demo(Project::demo_rc_filter());
                }
                if ui.button("Demo: Silicon Diode").clicked() {
                    self.load_demo(Project::demo_diode_rectifier());
                }
                if ui.button("Autoroute PCB").clicked() {
                    let rep = autoroute_project(&mut self.project, 1.0);
                    self.last_route = Some(rep);
                    self.drc = run_drc(&self.project);
                    self.tab = Tab::Pcb;
                }
                if ui.button("Run Sim").clicked() {
                    self.refresh_checks_and_sim();
                    self.tab = Tab::Simulation;
                }
            });
        });

        egui::SidePanel::right("inspector").min_width(240.0).show(ctx, |ui| {
            ui.heading(&self.project.title);
            ui.label(format!(
                "Board: {:.0}x{:.0} mm | Parts: {} | Traces: {} | Vias: {}",
                self.project.width,
                self.project.height,
                self.project.components.len(),
                self.project.traces.len(),
                self.project.vias.len()
            ));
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
