//! v0.9.0 UI Panels for Brodus:
//! - `SaturnPanelState`: Full Saturn PCB Design Toolkit (all 20 calculators, live stackup sync, warnings)
//! - `RtosPanelState`: Full SimSo Multiprocessor RTOS Scheduler Simulator (interactive 60fps Gantt chart,
//!   schedulability analysis, task generator, scheduler comparison, SimSo XML & FreeRTOS/Zephyr codegen)

use brodus_rtos::{
    compare_schedulers, export_simso_xml, generate_freertos_c, generate_taskset,
    generate_zephyr_c, run_simulation, ExecutionTimeModel, IntervalState, PackingHeuristic,
    ProcessorSpec, ResourceProtocol, SchedulerComparisonRow, SchedulerKind, SimConfig,
    SimulationResult, TaskSpec,
};
use brodus_saturn::{
    awg_wire_table, calc_bandwidth_and_wavelength, calc_conductor_impedance,
    calc_conductor_properties, calc_conductor_spacing, calc_differential_pair,
    calc_differential_via, calc_embedded_resistor, calc_fusing_current, calc_padstack_bga,
    calc_pdn_impedance, calc_pi_t_attenuator, calc_planar_inductor, calc_ppm_xtal,
    calc_reactance, calc_thermal, calc_via_properties, substrate_presets, ConductorInput,
    ConductorStandard, DiffPairInput, DiffTopology, DiffViaInput, EtchFactor, ImpedanceInput,
    ImpedanceTopology, SpacingClass, SpiralShape, ViaInput,
};
use egui::{Color32, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2};

// ============================================================================
// Saturn PCB Toolkit Panel
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaturnSubTab {
    Conductor,
    Impedance,
    DiffPair,
    Via,
    Spacing,
    PadstackBga,
    PdnInductor,
    RfThermalMisc,
}

pub struct SaturnPanelState {
    pub sub_tab: SaturnSubTab,
    pub substrate_idx: usize,
    pub conductor: ConductorInput,
    pub impedance: ImpedanceInput,
    pub diff_pair: DiffPairInput,
    pub via: ViaInput,
    pub diff_via: DiffViaInput,
    // Spacing
    pub spacing_v: f64,
    pub spacing_rms: bool,
    pub spacing_class: SpacingClass,
    // Padstack / BGA
    pub pad_hole_mm: f64,
    pub bga_ball_mm: f64,
    pub bga_collapsing: bool,
    pub bga_pitch_mm: f64,
    pub bga_spacing_mm: f64,
    pub bga_traces: u32,
    // PDN & Planar Inductor
    pub pdn_v_rail: f64,
    pub pdn_i_max: f64,
    pub pdn_trans_pct: f64,
    pub pdn_ripple_pct: f64,
    pub pdn_area_cm2: f64,
    pub pdn_sep_mm: f64,
    pub ind_shape: SpiralShape,
    pub ind_turns: f64,
    pub ind_w_mm: f64,
    pub ind_s_mm: f64,
    pub ind_dout_mm: f64,
    // RF / Thermal / Misc
    pub bw_tr_ps: f64,
    pub bw_freq_ghz: f64,
    pub fuse_time_s: f64,
    pub therm_power_w: f64,
    pub therm_theta_ja: f64,
    pub therm_theta_hs: f64,
    pub emb_rsq: f64,
    pub xtal_f_mhz: f64,
    pub xtal_ppm: f64,
    pub xtal_cl_pf: f64,
    pub xtal_cstray_pf: f64,
    pub atten_db: f64,
    pub react_freq_mhz: f64,
    pub react_cap_pf: f64,
    pub react_ind_nh: f64,
}

impl Default for SaturnPanelState {
    fn default() -> Self {
        Self {
            sub_tab: SaturnSubTab::Conductor,
            substrate_idx: 0,
            conductor: ConductorInput::default(),
            impedance: ImpedanceInput::default(),
            diff_pair: DiffPairInput::default(),
            via: ViaInput::default(),
            diff_via: DiffViaInput {
                drill_diameter_mm: 0.25,
                pitch_mm: 0.80,
                er_xy: 4.4,
                er_z: 3.9,
                stub_length_mm: 0.50,
                baud_rate_gbps: 10.0,
            },
            spacing_v: 48.0,
            spacing_rms: false,
            spacing_class: SpacingClass::B2ExtBareLowAlt,
            pad_hole_mm: 0.80,
            bga_ball_mm: 0.50,
            bga_collapsing: true,
            bga_pitch_mm: 0.80,
            bga_spacing_mm: 0.10,
            bga_traces: 1,
            pdn_v_rail: 1.2,
            pdn_i_max: 10.0,
            pdn_trans_pct: 50.0,
            pdn_ripple_pct: 5.0,
            pdn_area_cm2: 25.0,
            pdn_sep_mm: 0.10,
            ind_shape: SpiralShape::Square,
            ind_turns: 5.0,
            ind_w_mm: 0.25,
            ind_s_mm: 0.25,
            ind_dout_mm: 10.0,
            bw_tr_ps: 150.0,
            bw_freq_ghz: 2.4,
            fuse_time_s: 1.0,
            therm_power_w: 3.5,
            therm_theta_ja: 28.0,
            therm_theta_hs: 8.0,
            emb_rsq: 50.0,
            xtal_f_mhz: 16.0,
            xtal_ppm: 20.0,
            xtal_cl_pf: 12.0,
            xtal_cstray_pf: 3.0,
            atten_db: 6.0,
            react_freq_mhz: 10.0,
            react_cap_pf: 100.0,
            react_ind_nh: 2533.0,
        }
    }
}

impl SaturnPanelState {
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let presets = substrate_presets();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("⚡ Saturn PCB Engineering Toolkit").strong().size(16.0));
            ui.separator();
            ui.label("Substrate:");
            let cur_name = presets
                .get(self.substrate_idx)
                .map(|p| p.name)
                .unwrap_or("FR-4");
            egui::ComboBox::from_id_salt("saturn_substrate_combo")
                .selected_text(cur_name)
                .show_ui(ui, |ui| {
                    for (idx, p) in presets.iter().enumerate() {
                        if ui
                            .selectable_value(
                                &mut self.substrate_idx,
                                idx,
                                format!("{} (Er={:.2}, Tg={:.0}C)", p.name, p.er, p.tg_c),
                            )
                            .changed()
                        {
                            self.impedance.er = p.er;
                            self.diff_pair.er = p.er;
                            self.via.er = p.er;
                            self.diff_via.er_xy = p.er;
                            self.conductor.substrate_tg_c = p.tg_c;
                        }
                    }
                });
        });

        ui.horizontal_wrapped(|ui| {
            for (tab, label) in [
                (SaturnSubTab::Conductor, "Conductor (IPC-2152)"),
                (SaturnSubTab::Impedance, "Impedance"),
                (SaturnSubTab::DiffPair, "Diff Pairs & Crosstalk"),
                (SaturnSubTab::Via, "Via & Diff Via"),
                (SaturnSubTab::Spacing, "Spacing (IPC-2221C)"),
                (SaturnSubTab::PadstackBga, "Padstack & BGA"),
                (SaturnSubTab::PdnInductor, "PDN & Planar L"),
                (SaturnSubTab::RfThermalMisc, "RF / Thermal / Misc"),
            ] {
                ui.selectable_value(&mut self.sub_tab, tab, label);
            }
        });
        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| match self.sub_tab {
            SaturnSubTab::Conductor => self.ui_conductor(ui),
            SaturnSubTab::Impedance => self.ui_impedance(ui),
            SaturnSubTab::DiffPair => self.ui_diff_pair(ui),
            SaturnSubTab::Via => self.ui_via(ui),
            SaturnSubTab::Spacing => self.ui_spacing(ui),
            SaturnSubTab::PadstackBga => self.ui_padstack(ui),
            SaturnSubTab::PdnInductor => self.ui_pdn_inductor(ui),
            SaturnSubTab::RfThermalMisc => self.ui_rf_misc(ui),
        });
    }

    fn show_warnings(ui: &mut egui::Ui, warnings: &[String]) {
        for w in warnings {
            ui.colored_label(Color32::from_rgb(245, 158, 11), format!("⚠ {}", w));
        }
    }

    fn ui_conductor(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.conductor.standard, ConductorStandard::Ipc2152, "IPC-2152");
            ui.selectable_value(&mut self.conductor.standard, ConductorStandard::Ipc2221, "IPC-2221A/B");
            ui.checkbox(&mut self.conductor.is_internal, "Internal Layer");
            ui.checkbox(&mut self.conductor.plane_present, "Copper Plane Present");
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Width (mm):");
            ui.add(egui::DragValue::new(&mut self.conductor.width_mm).speed(0.01).range(0.05..=25.0));
            ui.label("Copper (oz):");
            ui.add(egui::DragValue::new(&mut self.conductor.copper_oz).speed(0.1).range(0.25..=6.0));
            ui.label("Length (mm):");
            ui.add(egui::DragValue::new(&mut self.conductor.length_mm).speed(0.5).range(1.0..=1000.0));
            ui.label("ΔT (°C):");
            ui.add(egui::DragValue::new(&mut self.conductor.temp_rise_c).speed(0.5).range(1.0..=150.0));
            ui.label("Ambient (°C):");
            ui.add(egui::DragValue::new(&mut self.conductor.ambient_c).speed(0.5).range(-40.0..=100.0));
            ui.label("Freq (MHz):");
            ui.add(egui::DragValue::new(&mut self.conductor.freq_mhz).speed(1.0).range(0.0..=10000.0));
            ui.label("Etch:");
            ui.selectable_value(&mut self.conductor.etch_factor, EtchFactor::None, "None");
            ui.selectable_value(&mut self.conductor.etch_factor, EtchFactor::Ratio1To1, "1:1");
            ui.selectable_value(&mut self.conductor.etch_factor, EtchFactor::Ratio2To1, "2:1");
        });
        let r = calc_conductor_properties(&self.conductor);
        ui.group(|ui| {
            ui.label(RichText::new(format!("Max Current: {:.3} A", r.max_current_a)).strong().size(15.0));
            ui.label(format!(
                "Cross-Section: {:.2} mil² ({:.4} mm²) | R_dc: {:.4} Ω | V_drop: {:.4} V | Power: {:.4} W ({:.1} dBm)",
                r.cross_section_sq_mil, r.cross_section_mm2, r.dc_resistance_ohm, r.voltage_drop_v, r.power_dissipation_w, r.power_dbm
            ));
            ui.label(format!(
                "Current Density: {:.2} A/mm² | Skin Depth: {:.2} µm ({:.1}%) | Conductor Temp: {:.1} °C",
                r.current_density_a_mm2, r.skin_depth_um, r.skin_depth_pct, r.conductor_temp_c
            ));
            Self::show_warnings(ui, &r.warnings);
        });
    }

    fn ui_impedance(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (t, lbl) in [
                (ImpedanceTopology::Microstrip, "Microstrip"),
                (ImpedanceTopology::EmbeddedMicrostrip, "Embedded"),
                (ImpedanceTopology::StriplineSymmetric, "Stripline Sym"),
                (ImpedanceTopology::StriplineAsymmetric, "Stripline Asym"),
                (ImpedanceTopology::CoplanarWaveguide, "CPW"),
            ] {
                ui.selectable_value(&mut self.impedance.topology, t, lbl);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("W (mm):");
            ui.add(egui::DragValue::new(&mut self.impedance.width_mm).speed(0.005).range(0.05..=15.0));
            ui.label("H (mm):");
            ui.add(egui::DragValue::new(&mut self.impedance.height_mm).speed(0.005).range(0.03..=5.0));
            ui.label("t (mm):");
            ui.add(egui::DragValue::new(&mut self.impedance.thickness_mm).speed(0.002).range(0.01..=0.5));
            ui.label("Er:");
            ui.add(egui::DragValue::new(&mut self.impedance.er).speed(0.05).range(1.0..=15.0));
            let mut target = self.impedance.target_z0_ohm.unwrap_or(50.0);
            ui.label("Target Z0 (Ω):");
            if ui.add(egui::DragValue::new(&mut target).speed(0.5).range(10.0..=150.0)).changed() {
                self.impedance.target_z0_ohm = Some(target);
            }
        });
        let r = calc_conductor_impedance(&self.impedance);
        ui.group(|ui| {
            ui.label(RichText::new(format!("Z0 = {:.2} Ω | Er_eff = {:.3}", r.z0_ohm, r.er_eff)).strong().size(15.0));
            if let Some(w_sol) = r.solved_width_mm {
                ui.horizontal(|ui| {
                    ui.label(format!("Solved Width for Target Z0: {:.4} mm ({:.2} mil)", w_sol, w_sol / 0.0254));
                    if ui.button("Apply Solved W").clicked() {
                        self.impedance.width_mm = w_sol;
                    }
                });
            }
            ui.label(format!(
                "Tpd: {:.3} ps/mm | L0: {:.3} nH/mm | C0: {:.4} pF/mm | Velocity: {:.3e} m/s",
                r.tpd_ps_mm, r.l0_nh_mm, r.c0_pf_mm, r.velocity_m_s
            ));
            Self::show_warnings(ui, &r.warnings);
        });
    }

    fn ui_diff_pair(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (t, lbl) in [
                (DiffTopology::EdgeCoupledMicrostrip, "Edge Microstrip"),
                (DiffTopology::EdgeCoupledInternalSymmetric, "Edge Stripline"),
                (DiffTopology::EdgeCoupledEmbedded, "Edge Embedded"),
                (DiffTopology::BroadsideShielded, "Broadside Shielded"),
            ] {
                ui.selectable_value(&mut self.diff_pair.topology, t, lbl);
            }
            if ui.button("USB 2.0 (90Ω)").clicked() {
                self.diff_pair.target_zdiff_ohm = 90.0;
            }
            if ui.button("PCIe (85Ω)").clicked() {
                self.diff_pair.target_zdiff_ohm = 85.0;
            }
            if ui.button("Ethernet/HDMI (100Ω)").clicked() {
                self.diff_pair.target_zdiff_ohm = 100.0;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("W (mm):");
            ui.add(egui::DragValue::new(&mut self.diff_pair.width_mm).speed(0.005).range(0.05..=5.0));
            ui.label("S (mm):");
            ui.add(egui::DragValue::new(&mut self.diff_pair.spacing_mm).speed(0.005).range(0.05..=5.0));
            ui.label("H (mm):");
            ui.add(egui::DragValue::new(&mut self.diff_pair.height_mm).speed(0.005).range(0.03..=5.0));
            ui.label("Coupled L (mm):");
            ui.add(egui::DragValue::new(&mut self.diff_pair.coupled_length_mm).speed(0.5).range(1.0..=500.0));
            ui.label("Tr (ps):");
            ui.add(egui::DragValue::new(&mut self.diff_pair.rise_time_ps).speed(5.0).range(10.0..=5000.0));
        });
        let r = calc_differential_pair(&self.diff_pair);
        ui.group(|ui| {
            let status_col = if r.within_tolerance {
                Color32::from_rgb(34, 197, 94)
            } else {
                Color32::from_rgb(239, 68, 68)
            };
            ui.colored_label(
                status_col,
                RichText::new(format!(
                    "Zdiff = {:.2} Ω (Target {:.0} Ω ±{:.0}%) | Zodd = {:.2} Ω | Zeven = {:.2} Ω | Zcomm = {:.2} Ω",
                    r.z_diff_ohm, self.diff_pair.target_zdiff_ohm, self.diff_pair.tolerance_pct, r.z_odd_ohm, r.z_even_ohm, r.z_comm_ohm
                ))
                .strong(),
            );
            ui.label(format!(
                "Crosstalk — Coupling k: {:.3} | Kb: {:.4} ({:.1} dB) | Lsat: {:.2} mm | NEXT: {:.1} mV | FEXT: {:.1} mV",
                r.coupling_k, r.kb_next, r.coupling_db, r.l_sat_mm, r.next_mv, r.fext_mv
            ));
            Self::show_warnings(ui, &r.warnings);
        });
    }

    fn ui_via(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Hole (mm):");
            ui.add(egui::DragValue::new(&mut self.via.hole_diameter_mm).speed(0.01).range(0.08..=3.0));
            ui.label("Pad (mm):");
            ui.add(egui::DragValue::new(&mut self.via.pad_diameter_mm).speed(0.01).range(0.15..=5.0));
            ui.label("Antipad (mm):");
            ui.add(egui::DragValue::new(&mut self.via.antipad_diameter_mm).speed(0.01).range(0.25..=8.0));
            ui.label("Height (mm):");
            ui.add(egui::DragValue::new(&mut self.via.via_height_mm).speed(0.05).range(0.1..=6.0));
            ui.label("Parallel Vias:");
            ui.add(egui::DragValue::new(&mut self.via.parallel_vias).range(1..=999));
            ui.checkbox(&mut self.via.copper_filled, "Cu Filled");
        });
        let r = calc_via_properties(&self.via);
        ui.group(|ui| {
            ui.label(RichText::new(format!(
                "Zvia = {:.2} Ω | Lvia = {:.3} nH | Cvia = {:.3} pF | f_res = {:.2} GHz | AR = {:.1}:1",
                r.impedance_ohm, r.inductance_nh, r.capacitance_pf, r.resonant_freq_ghz, r.aspect_ratio
            )).strong());
            ui.label(format!(
                "Max Current: {:.2} A | Rdc: {:.2} mΩ | Vdrop: {:.2} mV | Rth (1 via): {:.1} °C/W | Rth (array): {:.2} °C/W | Step t10-90: {:.1} ps",
                r.max_current_a, r.dc_resistance_mohm, r.voltage_drop_mv, r.thermal_resistance_c_w, r.array_thermal_resistance_c_w, r.step_response_ps
            ));
            Self::show_warnings(ui, &r.warnings);
        });
        ui.separator();
        ui.label(RichText::new("Differential Via & Stub Resonance").strong());
        ui.horizontal_wrapped(|ui| {
            ui.label("Drill (mm):");
            ui.add(egui::DragValue::new(&mut self.diff_via.drill_diameter_mm).speed(0.01).range(0.1..=1.0));
            ui.label("Pitch (mm):");
            ui.add(egui::DragValue::new(&mut self.diff_via.pitch_mm).speed(0.02).range(0.3..=3.0));
            ui.label("Stub (mm):");
            ui.add(egui::DragValue::new(&mut self.diff_via.stub_length_mm).speed(0.05).range(0.05..=3.0));
            ui.label("Baud (Gbps):");
            ui.add(egui::DragValue::new(&mut self.diff_via.baud_rate_gbps).speed(0.5).range(0.5..=112.0));
        });
        let dr = calc_differential_via(&self.diff_via);
        ui.label(format!(
            "Diff Via Zdiff: {:.1} Ω | Stub Resonance: {:.2} GHz | Max Rec Stub: {:.2} mm",
            dr.z_diff_ohm, dr.stub_resonance_ghz, dr.max_stub_length_mm
        ));
        Self::show_warnings(ui, &dr.warnings);
    }

    fn ui_spacing(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Voltage (V):");
            ui.add(egui::DragValue::new(&mut self.spacing_v).speed(1.0).range(0.0..=5000.0));
            ui.checkbox(&mut self.spacing_rms, "AC RMS (auto ×√2)");
            for (c, lbl) in [
                (SpacingClass::B1Internal, "B1 Internal"),
                (SpacingClass::B2ExtBareLowAlt, "B2 Ext Bare ≤3050m"),
                (SpacingClass::B3ExtBareHighAlt, "B3 Ext Bare >3050m"),
                (SpacingClass::B4PolymerCoat, "B4 Polymer Coat"),
                (SpacingClass::A5ConformalCoat, "A5 Conformal"),
                (SpacingClass::A6LeadsBare, "A6 Leads Bare"),
                (SpacingClass::A7LeadsCoated, "A7 Leads Coat"),
            ] {
                ui.selectable_value(&mut self.spacing_class, c, lbl);
            }
        });
        let r = calc_conductor_spacing(self.spacing_v, self.spacing_rms, self.spacing_class);
        ui.group(|ui| {
            ui.label(RichText::new(format!(
                "Min Spacing: {:.3} mm ({:.2} mil) at {:.1} V peak",
                r.min_spacing_mm, r.min_spacing_mil, r.effective_peak_v
            )).strong().size(15.0));
            Self::show_warnings(ui, &r.warnings);
        });
    }

    fn ui_padstack(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("TH Hole (mm):");
            ui.add(egui::DragValue::new(&mut self.pad_hole_mm).speed(0.02).range(0.15..=4.0));
            ui.label("BGA Ball (mm):");
            ui.add(egui::DragValue::new(&mut self.bga_ball_mm).speed(0.02).range(0.15..=1.0));
            ui.checkbox(&mut self.bga_collapsing, "Collapsing Ball");
            ui.label("Pitch (mm):");
            ui.add(egui::DragValue::new(&mut self.bga_pitch_mm).speed(0.02).range(0.3..=1.5));
            ui.label("Clearance (mm):");
            ui.add(egui::DragValue::new(&mut self.bga_spacing_mm).speed(0.005).range(0.05..=0.5));
            ui.label("Traces/Ch:");
            ui.selectable_value(&mut self.bga_traces, 1, "1");
            ui.selectable_value(&mut self.bga_traces, 2, "2");
        });
        let r = calc_padstack_bga(
            self.pad_hole_mm,
            self.bga_ball_mm,
            self.bga_collapsing,
            self.bga_pitch_mm,
            self.bga_spacing_mm,
            self.bga_traces,
            self.bga_pitch_mm,
            self.bga_pitch_mm,
        );
        ui.group(|ui| {
            ui.label(format!(
                "TH Padstack — Ext Pad: {:.2} mm | Int Pad: {:.2} mm | Antipad: {:.2} mm | Spoke: {:.2} mm | Annular Ring: {:.3} mm",
                r.th_ext_pad_mm, r.th_int_pad_mm, r.th_antipad_mm, r.thermal_spoke_mm, r.annular_ring_mm
            ));
            ui.label(format!(
                "IPC-7351A BGA — Land: {:.3} mm | Mask Opening: {:.3} mm | Max Escape Trace: {:.3} mm | Corner-to-Corner: {:.3} mm",
                r.bga_land_mm, r.bga_solder_mask_mm, r.escape_max_trace_mm, r.diagonal_mm
            ));
            Self::show_warnings(ui, &r.warnings);
        });
    }

    fn ui_pdn_inductor(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("PDN Target Impedance & Plane Capacitance").strong());
        ui.horizontal_wrapped(|ui| {
            ui.label("Rail (V):");
            ui.add(egui::DragValue::new(&mut self.pdn_v_rail).speed(0.1).range(0.5..=48.0));
            ui.label("Imax (A):");
            ui.add(egui::DragValue::new(&mut self.pdn_i_max).speed(0.5).range(0.1..=200.0));
            ui.label("Transient %:");
            ui.add(egui::DragValue::new(&mut self.pdn_trans_pct).speed(1.0).range(5.0..=100.0));
            ui.label("Ripple %:");
            ui.add(egui::DragValue::new(&mut self.pdn_ripple_pct).speed(0.2).range(0.5..=20.0));
            ui.label("Area (cm²):");
            ui.add(egui::DragValue::new(&mut self.pdn_area_cm2).speed(1.0).range(1.0..=1000.0));
            ui.label("Sep (mm):");
            ui.add(egui::DragValue::new(&mut self.pdn_sep_mm).speed(0.01).range(0.02..=2.0));
        });
        let pdn = calc_pdn_impedance(
            self.pdn_v_rail,
            self.pdn_i_max,
            self.pdn_trans_pct,
            self.pdn_ripple_pct,
            self.pdn_area_cm2,
            self.pdn_sep_mm,
            self.impedance.er,
            100.0,
        );
        ui.label(RichText::new(format!(
            "Target Z_PDN: {:.2} mΩ (Max Ripple: {:.1} mV) | Plane Cap: {:.3} nF | Xc @100MHz: {:.3} Ω",
            pdn.z_target_mohm, pdn.max_ripple_mv, pdn.plane_cap_nf, pdn.plane_xc_ohm
        )).strong());

        ui.separator();
        ui.label(RichText::new("Planar Spiral Inductor (Modified Wheeler & Mohan Current Sheet)").strong());
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.ind_shape, SpiralShape::Square, "Square");
            ui.selectable_value(&mut self.ind_shape, SpiralShape::Hexagonal, "Hexagonal");
            ui.selectable_value(&mut self.ind_shape, SpiralShape::Octagonal, "Octagonal");
            ui.selectable_value(&mut self.ind_shape, SpiralShape::Circular, "Circular");
            ui.label("Turns:");
            ui.add(egui::DragValue::new(&mut self.ind_turns).speed(0.5).range(1.0..=30.0));
            ui.label("W (mm):");
            ui.add(egui::DragValue::new(&mut self.ind_w_mm).speed(0.02).range(0.05..=2.0));
            ui.label("S (mm):");
            ui.add(egui::DragValue::new(&mut self.ind_s_mm).speed(0.02).range(0.05..=2.0));
            ui.label("D_out (mm):");
            ui.add(egui::DragValue::new(&mut self.ind_dout_mm).speed(0.2).range(2.0..=80.0));
        });
        let ind = calc_planar_inductor(self.ind_shape, self.ind_turns, self.ind_w_mm, self.ind_s_mm, self.ind_dout_mm);
        ui.label(RichText::new(format!(
            "L (Wheeler): {:.2} nH | L (Mohan): {:.2} nH | D_in: {:.2} mm | Fill ρ: {:.3} | Length: {:.1} mm",
            ind.l_wheeler_nh, ind.l_mohan_nh, ind.d_in_mm, ind.fill_factor_rho, ind.trace_length_mm
        )).strong());
        Self::show_warnings(ui, &ind.warnings);
    }

    fn ui_rf_misc(&mut self, ui: &mut egui::Ui) {
        let bw = calc_bandwidth_and_wavelength(self.bw_tr_ps, self.bw_freq_ghz, self.impedance.er, 0.25, 7.0);
        let fuse_a = calc_fusing_current(self.conductor.width_mm, self.conductor.copper_oz, self.conductor.ambient_c, self.fuse_time_s, 1.0);
        let therm = calc_thermal(self.conductor.ambient_c, self.therm_power_w, self.therm_theta_ja, self.therm_theta_hs, 125.0);
        let emb_r = calc_embedded_resistor(self.emb_rsq, 2.0, 1.0);
        let xtal = calc_ppm_xtal(self.xtal_f_mhz * 1e6, self.xtal_ppm, self.xtal_cl_pf, self.xtal_cstray_pf);
        let att = calc_pi_t_attenuator(self.atten_db, 50.0);
        let xr = calc_reactance(self.react_freq_mhz, self.react_cap_pf, self.react_ind_nh);

        ui.horizontal_wrapped(|ui| {
            ui.label("Tr (ps):");
            ui.add(egui::DragValue::new(&mut self.bw_tr_ps).speed(5.0).range(5.0..=5000.0));
            ui.label("Freq (GHz):");
            ui.add(egui::DragValue::new(&mut self.bw_freq_ghz).speed(0.1).range(0.01..=100.0));
            ui.label("Atten (dB):");
            ui.add(egui::DragValue::new(&mut self.atten_db).speed(0.5).range(0.5..=60.0));
            ui.label("Power (W):");
            ui.add(egui::DragValue::new(&mut self.therm_power_w).speed(0.1).range(0.1..=100.0));
        });
        ui.group(|ui| {
            ui.label(format!(
                "Bandwidth & λ — f_knee: {:.2} GHz | Max L (0.25 Sr): {:.2} mm | λ_air: {:.1} mm | λ_guided: {:.1} mm",
                bw.f_knee_ghz, bw.max_len_time_domain_mm, bw.wavelength_air_mm, bw.wavelength_guided_mm
            ));
            ui.label(format!(
                "Fusing Current (Onderdonk, {:.1}s): {:.2} A | Thermal Tj: {:.1} °C (max θ_hs: {:.1} °C/W) | Embedded R (2:1 sq): {:.1} Ω",
                self.fuse_time_s, fuse_a, therm.junction_temp_c, therm.max_theta_hs_c_w, emb_r
            ));
            ui.label(format!(
                "XTAL ({:.1} MHz ±{:.0} ppm): ±{:.0} Hz | C1=C2: {:.1} pF | Pi Pad (50Ω): R1=R3={:.1}Ω, R2={:.1}Ω | T Pad: R1=R3={:.1}Ω, R2={:.1}Ω",
                self.xtal_f_mhz, self.xtal_ppm, xtal.delta_hz, xtal.c_load_each_pf,
                att.pi_r1_r3_ohm, att.pi_r2_ohm, att.t_r1_r3_ohm, att.t_r2_ohm
            ));
            ui.label(format!(
                "Reactance @ {:.1} MHz — Xc: {:.2} Ω | Xl: {:.2} Ω | f_res: {:.2} MHz",
                self.react_freq_mhz, xr.xc_ohm, xr.xl_ohm, xr.f_res_mhz
            ));
        });
        ui.collapsing("AWG Wire Gauge Reference Table", |ui| {
            for e in awg_wire_table() {
                ui.label(format!(
                    "AWG {:>2} | Dia: {:.3} mm | {:.4} Ω/m | Max Chassis: {:.2} A",
                    e.awg, e.diameter_mm, e.ohm_per_m, e.max_amps_chassis
                ));
            }
        });
    }
}

// ============================================================================
// SimSo Multiprocessor RTOS Scheduler Simulator Panel
// ============================================================================

pub struct RtosPanelState {
    pub config: SimConfig,
    pub result: SimulationResult,
    pub comparison: Vec<SchedulerComparisonRow>,
    pub zoom_x: f32,
    pub pan_x: f32,
    pub gen_count: usize,
    pub gen_util: f64,
    pub exported_code: String,
    pub export_label: String,
}

impl Default for RtosPanelState {
    fn default() -> Self {
        let config = SimConfig::preset_esp32_dual_core();
        let result = run_simulation(&config);
        Self {
            config,
            result,
            comparison: Vec::new(),
            zoom_x: 1.0,
            pan_x: 0.0,
            gen_count: 6,
            gen_util: 1.4,
            exported_code: String::new(),
            export_label: String::new(),
        }
    }
}

impl RtosPanelState {
    pub fn rerun(&mut self) {
        self.result = run_simulation(&self.config);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("⏱ RTOS Multiprocessor Simulator (SimSo Engine)").strong().size(16.0));
            ui.separator();
            if ui.button("Preset: STM32F4 (1-Core)").clicked() {
                self.config = SimConfig::preset_stm32_single_core();
                changed = true;
            }
            if ui.button("Preset: ESP32-S3 (2-Core)").clicked() {
                self.config = SimConfig::preset_esp32_dual_core();
                changed = true;
            }
            if ui.button("▶ Run Simulation").clicked() {
                changed = true;
            }
            if ui.button("⚖ Compare 6 Schedulers").clicked() {
                self.comparison = compare_schedulers(
                    &self.config,
                    &[
                        SchedulerKind::PRm,
                        SchedulerKind::PEdf,
                        SchedulerKind::GRm,
                        SchedulerKind::GEdf,
                        SchedulerKind::Edzl,
                        SchedulerKind::Run,
                    ],
                );
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.label("Scheduler:");
            egui::ComboBox::from_id_salt("rtos_sched_combo")
                .selected_text(self.config.scheduler.label())
                .show_ui(ui, |ui| {
                    for &s in SchedulerKind::all() {
                        if ui.selectable_value(&mut self.config.scheduler, s, s.label()).changed() {
                            changed = true;
                        }
                    }
                });
            ui.label("CPUs:");
            let mut n_cpu = self.config.processors.len();
            if ui.add(egui::DragValue::new(&mut n_cpu).range(1..=8)).changed() {
                self.config.processors = (0..n_cpu as u32).map(ProcessorSpec::standard).collect();
                changed = true;
            }
            ui.label("Duration (ms):");
            if ui.add(egui::DragValue::new(&mut self.config.duration_ms).speed(5.0).range(10.0..=2000.0)).changed() {
                changed = true;
            }
            ui.label("Packing:");
            egui::ComboBox::from_id_salt("rtos_pack_combo")
                .selected_text(format!("{:?}", self.config.packing))
                .show_ui(ui, |ui| {
                    for p in [
                        PackingHeuristic::DecreasingFirstFit,
                        PackingHeuristic::DecreasingBestFit,
                        PackingHeuristic::DecreasingWorstFit,
                        PackingHeuristic::FirstFit,
                        PackingHeuristic::NextFit,
                    ] {
                        if ui.selectable_value(&mut self.config.packing, p, format!("{:?}", p)).changed() {
                            changed = true;
                        }
                    }
                });
            ui.label("ETM:");
            egui::ComboBox::from_id_salt("rtos_etm_combo")
                .selected_text(format!("{:?}", self.config.etm))
                .show_ui(ui, |ui| {
                    for e in [
                        ExecutionTimeModel::Wcet,
                        ExecutionTimeModel::AcetNormal,
                        ExecutionTimeModel::AcetUniform,
                        ExecutionTimeModel::CacheAware,
                    ] {
                        if ui.selectable_value(&mut self.config.etm, e, format!("{:?}", e)).changed() {
                            changed = true;
                        }
                    }
                });
            ui.label("Lock:");
            egui::ComboBox::from_id_salt("rtos_lock_combo")
                .selected_text(format!("{:?}", self.config.resource_protocol))
                .show_ui(ui, |ui| {
                    for p in [ResourceProtocol::None, ResourceProtocol::Pip, ResourceProtocol::PcpSrp] {
                        if ui.selectable_value(&mut self.config.resource_protocol, p, format!("{:?}", p)).changed() {
                            changed = true;
                        }
                    }
                });
        });

        ui.horizontal_wrapped(|ui| {
            ui.label("Synthetic Generator (RandFixedSum):");
            ui.add(egui::DragValue::new(&mut self.gen_count).prefix("N=").range(2..=20));
            ui.add(egui::DragValue::new(&mut self.gen_util).prefix("U=").speed(0.05).range(0.2..=7.5));
            if ui.button("🎲 Generate Task Set").clicked() {
                self.config.tasks = generate_taskset(self.gen_count, self.gen_util, 10.0, 100.0, true, self.config.seed.wrapping_add(1));
                self.config.seed = self.config.seed.wrapping_add(1);
                changed = true;
            }
            ui.separator();
            if ui.button("Export FreeRTOS C").clicked() {
                self.export_label = "FreeRTOS C Code".into();
                self.exported_code = generate_freertos_c(&self.config);
            }
            if ui.button("Export Zephyr C").clicked() {
                self.export_label = "Zephyr RTOS C Code".into();
                self.exported_code = generate_zephyr_c(&self.config);
            }
            if ui.button("Export SimSo XML").clicked() {
                self.export_label = "SimSo XML".into();
                self.exported_code = export_simso_xml(&self.config);
            }
        });

        if changed {
            self.rerun();
        }

        // Analytical Schedulability Badges
        let s = &self.result.schedulability;
        ui.horizontal_wrapped(|ui| {
            let badge = |ui: &mut egui::Ui, label: &str, ok: bool| {
                let col = if ok { Color32::from_rgb(34, 197, 94) } else { Color32::from_rgb(239, 68, 68) };
                ui.colored_label(col, RichText::new(format!("{} {}", if ok { "✓" } else { "✗" }, label)).strong());
            };
            ui.label(format!("U_tot={:.2} / {} CPUs | H={:.0} ms |", s.total_utilization, s.cpu_count, s.hyperperiod_ms));
            badge(ui, &format!("LL({:.2})", s.liu_layland_bound), s.liu_layland_pass);
            badge(ui, &format!("Hyp({:.2})", s.hyperbolic_product), s.hyperbolic_pass);
            badge(ui, "RTA", s.rta_pass);
            badge(ui, "EDF-DBF", s.edf_dbf_pass);
            badge(ui, &format!("GFB({:.2})", s.gfb_bound), s.gfb_pass);
            ui.separator();
            let miss_col = if self.result.total_deadline_misses == 0 {
                Color32::from_rgb(34, 197, 94)
            } else {
                Color32::from_rgb(239, 68, 68)
            };
            ui.colored_label(
                miss_col,
                RichText::new(format!(
                    "Misses: {} | Preemptions: {} | Migrations: {}",
                    self.result.total_deadline_misses, self.result.total_preemptions, self.result.total_migrations
                ))
                .strong(),
            );
        });

        // Interactive 60fps Gantt Chart
        self.draw_gantt_chart(ui);

        // Task Table + Metrics + Optional Code Export
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Tasks & Response-Time Metrics").strong());
                if ui.button("+ Add Task").clicked() {
                    let next_id = self.config.tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
                    self.config.tasks.push(TaskSpec::periodic(next_id, &format!("Task_{}", next_id), 30.0, 30.0, 4.0));
                    self.rerun();
                }
            });

            let mut task_dirty = false;
            let mut remove_idx: Option<usize> = None;
            for (idx, t) in self.config.tasks.iter_mut().enumerate() {
                let m = self.result.task_metrics.iter().find(|tm| tm.task_id == t.id);
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(95.0));
                    ui.label("T:");
                    task_dirty |= ui.add(egui::DragValue::new(&mut t.period_ms).speed(0.5).range(1.0..=500.0)).changed();
                    ui.label("D:");
                    task_dirty |= ui.add(egui::DragValue::new(&mut t.deadline_ms).speed(0.5).range(1.0..=500.0)).changed();
                    ui.label("C:");
                    task_dirty |= ui.add(egui::DragValue::new(&mut t.wcet_ms).speed(0.1).range(0.1..=200.0)).changed();
                    if let Some(tm) = m {
                        ui.label(format!(
                            "Jobs:{}/{} | RT max:{:.2}ms | Miss:{} | Pre:{} | Mig:{}",
                            tm.jobs_completed, tm.jobs_released, tm.max_response_ms, tm.deadline_misses, tm.preemptions, tm.migrations
                        ));
                    }
                    if ui.small_button("✖").clicked() {
                        remove_idx = Some(idx);
                    }
                });
            }
            if let Some(ri) = remove_idx {
                self.config.tasks.remove(ri);
                task_dirty = true;
            }
            if task_dirty {
                self.rerun();
            }

            if !self.comparison.is_empty() {
                ui.separator();
                ui.label(RichText::new("Scheduler Comparison").strong());
                for row in &self.comparison {
                    ui.label(format!(
                        "{:<34} | Miss: {:>2} | Pre: {:>3} | Mig: {:>3} | Avg CPU: {:>5.1}% | Max RT: {:.2} ms",
                        row.scheduler, row.deadline_misses, row.preemptions, row.migrations, row.avg_cpu_busy_pct, row.max_response_ms
                    ));
                }
            }

            if !self.exported_code.is_empty() {
                ui.separator();
                ui.label(RichText::new(&self.export_label).strong());
                ui.add(
                    egui::TextEdit::multiline(&mut self.exported_code)
                        .code_editor()
                        .desired_rows(10)
                        .desired_width(f32::INFINITY),
                );
            }
        });
    }

    fn draw_gantt_chart(&mut self, ui: &mut egui::Ui) {
        let n_cpus = self.result.cpu_metrics.len().max(1);
        let row_h = 28.0_f32;
        let height = (n_cpus as f32) * row_h + 36.0_f32;
        ui.horizontal(|ui| {
            ui.label("Gantt Zoom:");
            ui.add(egui::Slider::new(&mut self.zoom_x, 1.0..=10.0));
            ui.label("Pan:");
            ui.add(egui::Slider::new(&mut self.pan_x, 0.0..=1.0));
        });

        let (rect, _resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, Rounding::same(4.0), Color32::from_rgb(18, 22, 30));

        let left_margin = 62.0_f32;
        let plot_w = (rect.width() - left_margin - 12.0).max(50.0);
        let dur = self.result.duration_ms.max(1.0) as f32;
        let view_span = dur / self.zoom_x;
        let t_start = self.pan_x * (dur - view_span).max(0.0);

        let palette = [
            Color32::from_rgb(56, 189, 248),
            Color32::from_rgb(52, 211, 153),
            Color32::from_rgb(167, 139, 250),
            Color32::from_rgb(251, 191, 36),
            Color32::from_rgb(244, 114, 182),
            Color32::from_rgb(96, 165, 250),
        ];

        for (ci, cpu) in self.result.cpu_metrics.iter().enumerate() {
            let y = rect.min.y + 8.0 + (ci as f32) * row_h;
            painter.text(
                Pos2::new(rect.min.x + 6.0, y + row_h * 0.5),
                egui::Align2::LEFT_CENTER,
                format!("{} ({:.0}%)", cpu.cpu_name, cpu.busy_pct),
                egui::FontId::monospace(11.0),
                Color32::from_rgb(203, 213, 225),
            );
            painter.line_segment(
                [Pos2::new(rect.min.x + left_margin, y + row_h), Pos2::new(rect.max.x - 8.0, y + row_h)],
                Stroke::new(1.0_f32, Color32::from_rgb(45, 55, 72)),
            );
        }

        for iv in &self.result.gantt {
            let ci = self.result.cpu_metrics.iter().position(|c| c.cpu_id == iv.cpu_id).unwrap_or(0);
            let x0 = rect.min.x + left_margin + (((iv.start_ms as f32) - t_start) / view_span) * plot_w;
            let x1 = rect.min.x + left_margin + (((iv.end_ms as f32) - t_start) / view_span) * plot_w;
            if x1 < rect.min.x + left_margin || x0 > rect.max.x - 8.0 {
                continue;
            }
            let cx0 = x0.max(rect.min.x + left_margin);
            let cx1 = x1.min(rect.max.x - 8.0).max(cx0 + 1.5);
            let y = rect.min.y + 10.0 + (ci as f32) * row_h;
            let bar = Rect::from_min_max(Pos2::new(cx0, y), Pos2::new(cx1, y + row_h - 6.0));
            let col = match iv.state {
                IntervalState::DeadlineMiss => Color32::from_rgb(239, 68, 68),
                IntervalState::Running => {
                    let tid = iv.task_id.unwrap_or(0) as usize;
                    palette[tid % palette.len()]
                }
                _ => Color32::from_rgb(100, 116, 139),
            };
            painter.rect_filled(bar, Rounding::same(2.0), col);
            if bar.width() > 26.0 {
                painter.text(
                    bar.center(),
                    egui::Align2::CENTER_CENTER,
                    &iv.task_name,
                    egui::FontId::proportional(10.0),
                    Color32::from_rgb(15, 23, 42),
                );
            }
        }
    }
}
