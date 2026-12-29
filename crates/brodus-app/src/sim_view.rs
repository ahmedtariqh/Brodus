//! Proteus Virtual Instruments & Altium Mixed-Sim Suite:
//! - Multi-channel Oscilloscope with graticule grid, channel toggles, hover cursor, & measurements
//! - Dual-pane AC Bode Plot (Magnitude dB & Phase deg vs log Hz) with -3dB cutoff readout
//! - DC Operating Point table with voltage bar indicators
//! - Interactive DC Parameter Sweep with plotted transfer curve
//! - Digital Logic Analyzer (PB0..PB7 stacked waveforms from MCU history)
//! - Firmware Intel HEX / source editor & UART console

use crate::theme::Palette;
use brodus_core::{ComponentKind, Project};
use brodus_sim::mcu::McuSimResult;
use brodus_sim::{
    simulate_dc_sweep, AcResult, DcResult, DcSweepResult, MixedSignalResult, TransientResult,
};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Rounding, Sense, Stroke, Vec2};
use std::collections::{BTreeMap, BTreeSet};

const SCOPE_PALETTE: &[Color32] = &[
    Color32::from_rgb(74, 222, 128),  // CH1 phosphor green
    Color32::from_rgb(250, 204, 21),  // CH2 scope yellow
    Color32::from_rgb(96, 165, 250),  // CH3 cyan-blue
    Color32::from_rgb(244, 114, 182), // CH4 magenta
    Color32::from_rgb(251, 146, 60),  // CH5 orange
    Color32::from_rgb(167, 139, 250), // CH6 violet
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimSubTab {
    Oscilloscope,
    BodePlot,
    DcOp,
    DcSweep,
    LogicAnalyzer,
    FirmwareHex,
}

pub struct SimViewState {
    pub sub_tab: SimSubTab,
    pub hidden_channels: BTreeSet<String>,
    pub sweep_comp_id: String,
    pub sweep_start: String,
    pub sweep_stop: String,
    pub sweep_steps: usize,
    pub sweep_result: Option<DcSweepResult>,
    pub sweep_error: Option<String>,
}

impl Default for SimViewState {
    fn default() -> Self {
        Self {
            sub_tab: SimSubTab::Oscilloscope,
            hidden_channels: BTreeSet::new(),
            sweep_comp_id: String::new(),
            sweep_start: "0.5".into(),
            sweep_stop: "5.0".into(),
            sweep_steps: 10,
            sweep_result: None,
            sweep_error: None,
        }
    }
}

pub struct SimData<'a> {
    pub project: &'a Project,
    pub dc_res: Option<&'a DcResult>,
    pub tran_res: Option<&'a TransientResult>,
    pub ac_res: Option<&'a AcResult>,
    pub mcu_res: Option<&'a McuSimResult>,
    pub mixed_res: Option<&'a MixedSignalResult>,
    pub sim_error: Option<&'a str>,
    pub hex_editor: &'a mut String,
}

/// Returns true if the caller should re-run all simulations.
pub fn draw_simulation_view(ui: &mut egui::Ui, state: &mut SimViewState, data: SimData<'_>) -> bool {
    let mut rerun_requested = false;

    // Instrument selector bar
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut state.sub_tab, SimSubTab::Oscilloscope, "Oscilloscope");
        ui.selectable_value(&mut state.sub_tab, SimSubTab::BodePlot, "AC Bode Plot");
        ui.selectable_value(&mut state.sub_tab, SimSubTab::DcOp, "DC Op-Point");
        ui.selectable_value(&mut state.sub_tab, SimSubTab::DcSweep, "DC Sweep");
        ui.selectable_value(&mut state.sub_tab, SimSubTab::LogicAnalyzer, "Logic Analyzer");
        ui.selectable_value(&mut state.sub_tab, SimSubTab::FirmwareHex, "Firmware / UART");
        ui.separator();
        if ui.button("Re-Run All Analyses").clicked() {
            rerun_requested = true;
        }
    });
    ui.separator();

    if let Some(err) = data.sim_error {
        ui.colored_label(Palette::ERR, format!("Simulation error: {err}"));
        ui.add_space(4.0);
    }

    match state.sub_tab {
        SimSubTab::Oscilloscope => draw_oscilloscope(ui, state, data.mixed_res, data.tran_res),
        SimSubTab::BodePlot => draw_bode_plot(ui, state, data.ac_res),
        SimSubTab::DcOp => draw_dc_op(ui, data.dc_res),
        SimSubTab::DcSweep => draw_dc_sweep(ui, state, data.project),
        SimSubTab::LogicAnalyzer => draw_logic_analyzer(ui, data.mixed_res, data.mcu_res),
        SimSubTab::FirmwareHex => {
            ui.strong("Intel HEX / Virtual MCU Program");
            ui.add(
                egui::TextEdit::multiline(data.hex_editor)
                    .code_editor()
                    .desired_rows(10)
                    .desired_width(f32::INFINITY),
            );
            if ui.button("Load Firmware & Re-Run Co-Sim").clicked() {
                rerun_requested = true;
            }
            if let Some(mcu) = data.mcu_res {
                ui.separator();
                ui.strong("UART TX Console");
                ui.monospace(if mcu.uart_output.is_empty() {
                    "(no UART output captured)"
                } else {
                    &mcu.uart_output
                });
                ui.small(format!("Executed {} instruction(s)", mcu.total_ticks));
            }
        }
    }

    rerun_requested
}

fn draw_graticule(painter: &egui::Painter, rect: Rect, cols: usize, rows: usize) {
    painter.rect_filled(rect, Rounding::same(2.0), Color32::from_rgb(10, 14, 18));
    painter.rect_stroke(rect, Rounding::same(2.0), Stroke::new(1.0_f32, Palette::BORDER_STRONG));
    let gc = Color32::from_rgb(28, 38, 48);
    for i in 1..cols {
        let x = rect.left() + rect.width() * i as f32 / cols as f32;
        painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(0.8_f32, gc));
    }
    for j in 1..rows {
        let y = rect.top() + rect.height() * j as f32 / rows as f32;
        let col = if j * 2 == rows { Color32::from_rgb(46, 62, 78) } else { gc };
        painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], Stroke::new(0.8_f32, col));
    }
}

fn draw_oscilloscope(
    ui: &mut egui::Ui,
    state: &mut SimViewState,
    mixed_res: Option<&MixedSignalResult>,
    tran_res: Option<&TransientResult>,
) {
    let scope_data: Option<(&str, &Vec<f64>, &BTreeMap<String, Vec<f64>>)> = if let Some(mx) = mixed_res {
        Some(("Mixed-Signal MCU + SPICE Oscilloscope", &mx.time, &mx.traces))
    } else if let Some(tr) = tran_res {
        Some(("Transient SPICE Oscilloscope (Backward-Euler)", &tr.time, &tr.traces))
    } else {
        None
    };

    let Some((title, time, traces)) = scope_data else {
        ui.label("No transient waveform data yet. Check ERC for a GND reference and click Re-Run All Analyses.");
        return;
    };

    ui.strong(title);
    // Channel toggle pills
    ui.horizontal_wrapped(|ui| {
        for (idx, name) in traces.keys().enumerate() {
            let col = SCOPE_PALETTE[idx % SCOPE_PALETTE.len()];
            let visible = !state.hidden_channels.contains(name);
            let lbl = egui::RichText::new(format!("CH{} {name}", idx + 1))
                .color(if visible { col } else { Palette::TEXT_MUTED })
                .monospace()
                .size(11.0);
            if ui.selectable_label(visible, lbl).clicked() {
                if visible {
                    state.hidden_channels.insert(name.clone());
                } else {
                    state.hidden_channels.remove(name);
                }
            }
        }
    });

    let t_max = time.last().copied().unwrap_or(1e-3).max(1e-12);
    let mut v_min = f64::INFINITY;
    let mut v_max = f64::NEG_INFINITY;
    for (name, vals) in traces {
        if state.hidden_channels.contains(name) {
            continue;
        }
        for &v in vals {
            v_min = v_min.min(v);
            v_max = v_max.max(v);
        }
    }
    if !v_min.is_finite() || !v_max.is_finite() {
        v_min = 0.0;
        v_max = 5.0;
    }
    let pad = ((v_max - v_min) * 0.1).max(0.2);
    v_min -= pad;
    v_max += pad;
    let v_span = (v_max - v_min).max(1e-3);

    let plot_h = (ui.available_height() - 170.0).clamp(210.0, 420.0);
    let left_margin = 54.0;
    let bot_margin = 22.0;
    let avail_w = ui.available_width().max(260.0);
    let (resp, painter) = ui.allocate_painter(Vec2::new(avail_w, plot_h), Sense::hover());
    let outer = resp.rect;
    let plot = Rect::from_min_max(
        Pos2::new(outer.left() + left_margin, outer.top() + 8.0),
        Pos2::new(outer.right() - 10.0, outer.bottom() - bot_margin),
    );
    draw_graticule(&painter, plot, 10, 8);

    // Axis ticks
    for j in 0..=4 {
        let frac = j as f32 / 4.0;
        let v = v_max - frac as f64 * v_span;
        let y = plot.top() + frac * plot.height();
        painter.text(Pos2::new(plot.left() - 6.0, y), Align2::RIGHT_CENTER, format!("{v:.2}V"), FontId::monospace(9.5), Palette::TEXT_SEC);
    }
    for i in 0..=5 {
        let frac = i as f32 / 5.0;
        let t_ms = frac as f64 * t_max * 1000.0;
        let x = plot.left() + frac * plot.width();
        painter.text(Pos2::new(x, plot.bottom() + 4.0), Align2::CENTER_TOP, format!("{t_ms:.2}ms"), FontId::monospace(9.5), Palette::TEXT_SEC);
    }

    // Waveforms
    let clipped = painter.with_clip_rect(plot);
    for (idx, (name, vals)) in traces.iter().enumerate() {
        if state.hidden_channels.contains(name) {
            continue;
        }
        let col = SCOPE_PALETTE[idx % SCOPE_PALETTE.len()];
        let len = vals.len().min(time.len());
        let st = Stroke::new(1.8_f32, col);
        for i in 1..len {
            let x0 = plot.left() + (time[i - 1] / t_max) as f32 * plot.width();
            let x1 = plot.left() + (time[i] / t_max) as f32 * plot.width();
            let y0 = plot.bottom() - ((vals[i - 1] - v_min) / v_span) as f32 * plot.height();
            let y1 = plot.bottom() - ((vals[i] - v_min) / v_span) as f32 * plot.height();
            clipped.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], st);
        }
    }

    // Interactive Hover Crosshair Cursor
    let mut cursor_sample: Option<(f64, usize)> = None;
    if let Some(hp) = resp.hover_pos() {
        if plot.contains(hp) {
            let frac = ((hp.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64;
            let t_cur = frac * t_max;
            let idx = time.partition_point(|&t| t < t_cur).min(time.len().saturating_sub(1));
            cursor_sample = Some((time[idx], idx));
            clipped.line_segment(
                [Pos2::new(hp.x, plot.top()), Pos2::new(hp.x, plot.bottom())],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(230, 236, 245, 140)),
            );
            let mut readout = format!("t = {:.3} ms", time[idx] * 1000.0);
            for (name, vals) in traces {
                if !state.hidden_channels.contains(name) {
                    if let Some(&v) = vals.get(idx) {
                        readout.push_str(&format!("  |  {name}={v:.3}V"));
                    }
                }
            }
            let badge_w = (readout.len() as f32 * 5.8 + 12.0).min(plot.width() - 12.0);
            let badge = Rect::from_min_size(plot.left_top() + Vec2::new(6.0, 6.0), Vec2::new(badge_w, 17.0));
            clipped.rect_filled(badge, Rounding::same(2.0), Color32::from_rgba_unmultiplied(15, 19, 26, 225));
            clipped.text(badge.left_center() + Vec2::new(6.0, 0.0), Align2::LEFT_CENTER, readout, FontId::monospace(9.5), Palette::TEXT);
        }
    }

    ui.add_space(6.0);
    // Measurements table (Proteus Oscilloscope style)
    ui.strong("Channel Measurements");
    egui::ScrollArea::vertical().id_salt("scope_meas").max_height(130.0).show(ui, |ui| {
        egui::Grid::new("scope_meas_grid").striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
            ui.strong("Channel");
            ui.strong("Min (V)");
            ui.strong("Max (V)");
            ui.strong("Vpp (V)");
            ui.strong("RMS (V)");
            if cursor_sample.is_some() {
                ui.strong("Cursor (V)");
            }
            ui.end_row();
            for (idx, (name, vals)) in traces.iter().enumerate() {
                if vals.is_empty() {
                    continue;
                }
                let col = SCOPE_PALETTE[idx % SCOPE_PALETTE.len()];
                let min_v = vals.iter().copied().fold(f64::INFINITY, f64::min);
                let max_v = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let rms = (vals.iter().map(|v| v * v).sum::<f64>() / vals.len() as f64).sqrt();
                ui.colored_label(col, format!("CH{} {name}", idx + 1));
                ui.monospace(format!("{min_v:.3}"));
                ui.monospace(format!("{max_v:.3}"));
                ui.monospace(format!("{:.3}", max_v - min_v));
                ui.monospace(format!("{rms:.3}"));
                if let Some((_, cidx)) = cursor_sample {
                    ui.monospace(format!("{:.3}", vals.get(cidx).copied().unwrap_or(0.0)));
                }
                ui.end_row();
            }
        });
    });
}

fn draw_bode_plot(ui: &mut egui::Ui, state: &mut SimViewState, ac_res: Option<&AcResult>) {
    let Some(ac) = ac_res else {
        ui.label("No AC sweep results available. Ensure the circuit has GND and a source, then re-run.");
        return;
    };
    if ac.frequencies.len() < 2 {
        ui.label("AC sweep returned too few frequency points.");
        return;
    }

    let f_min = ac.frequencies.first().copied().unwrap_or(10.0).max(1e-3);
    let f_max = ac.frequencies.last().copied().unwrap_or(100_000.0).max(f_min * 1.1);
    let log_min = f_min.log10();
    let log_max = f_max.log10();

    ui.horizontal_wrapped(|ui| {
        ui.strong("AC Frequency Response (Small-Signal Bode Plot)");
        ui.separator();
        for (idx, name) in ac.traces.keys().enumerate() {
            let col = SCOPE_PALETTE[idx % SCOPE_PALETTE.len()];
            let visible = !state.hidden_channels.contains(name);
            let lbl = egui::RichText::new(name)
                .color(if visible { col } else { Palette::TEXT_MUTED })
                .monospace()
                .size(11.0);
            if ui.selectable_label(visible, lbl).clicked() {
                if visible {
                    state.hidden_channels.insert(name.clone());
                } else {
                    state.hidden_channels.remove(name);
                }
            }
        }
    });

    // Magnitude Plot (dB)
    let avail_w = ui.available_width().max(260.0);
    let mut mag_min = -40.0_f64;
    let mut mag_max = 10.0_f64;
    let mut any_excited = false;
    for (name, pts) in &ac.traces {
        if state.hidden_channels.contains(name) {
            continue;
        }
        for p in pts {
            if p.mag_db.is_finite() {
                if p.mag_db > -120.0 {
                    any_excited = true;
                }
                mag_min = mag_min.min(p.mag_db.max(-100.0));
                mag_max = mag_max.max(p.mag_db);
            }
        }
    }
    mag_min = (mag_min / 10.0).floor() * 10.0;
    mag_max = (mag_max / 10.0).ceil() * 10.0;
    let mag_span = (mag_max - mag_min).max(10.0);
    if !any_excited {
        ui.small(
            egui::RichText::new(
                "Tip: This circuit has no AC excitation source. Load 'RC Filter' or 'Op-Amp' above (or add an AC Sine/Pulse source) to view a Bode curve.",
            )
            .color(Palette::WARN),
        );
    }

    let (m_resp, mp) = ui.allocate_painter(Vec2::new(avail_w, 195.0), Sense::hover());
    let mplot = Rect::from_min_max(
        Pos2::new(m_resp.rect.left() + 56.0, m_resp.rect.top() + 18.0),
        Pos2::new(m_resp.rect.right() - 12.0, m_resp.rect.bottom() - 8.0),
    );
    mp.text(Pos2::new(mplot.left(), m_resp.rect.top() + 3.0), Align2::LEFT_TOP, "Magnitude (dB)", FontId::proportional(11.0), Palette::TEXT);
    draw_graticule(&mp, mplot, (log_max - log_min).round().max(2.0) as usize, 5);
    for j in 0..=4 {
        let frac = j as f32 / 4.0;
        let db = mag_max - frac as f64 * mag_span;
        mp.text(Pos2::new(mplot.left() - 6.0, mplot.top() + frac * mplot.height()), Align2::RIGHT_CENTER, format!("{db:.0}dB"), FontId::monospace(9.5), Palette::TEXT_SEC);
    }
    // -3 dB reference line
    if -3.0 >= mag_min && -3.0 <= mag_max {
        let y3 = mplot.bottom() - ((-3.0 - mag_min) / mag_span) as f32 * mplot.height();
        mp.line_segment([Pos2::new(mplot.left(), y3), Pos2::new(mplot.right(), y3)], Stroke::new(1.0_f32, Palette::WARN.gamma_multiply(0.55)));
        mp.text(Pos2::new(mplot.right() - 4.0, y3 - 2.0), Align2::RIGHT_BOTTOM, "-3 dB", FontId::monospace(8.5), Palette::WARN);
    }
    let mclip = mp.with_clip_rect(mplot);
    for (idx, (name, pts)) in ac.traces.iter().enumerate() {
        if state.hidden_channels.contains(name) {
            continue;
        }
        let col = SCOPE_PALETTE[idx % SCOPE_PALETTE.len()];
        let st = Stroke::new(1.9_f32, col);
        for w in pts.windows(2) {
            let x0 = mplot.left() + ((w[0].freq_hz.max(1e-3).log10() - log_min) / (log_max - log_min)) as f32 * mplot.width();
            let x1 = mplot.left() + ((w[1].freq_hz.max(1e-3).log10() - log_min) / (log_max - log_min)) as f32 * mplot.width();
            let y0 = mplot.bottom() - ((w[0].mag_db - mag_min) / mag_span) as f32 * mplot.height();
            let y1 = mplot.bottom() - ((w[1].mag_db - mag_min) / mag_span) as f32 * mplot.height();
            mclip.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], st);
        }
    }

    // Phase Plot (deg)
    let (p_resp, pp) = ui.allocate_painter(Vec2::new(avail_w, 165.0), Sense::hover());
    let pplot = Rect::from_min_max(
        Pos2::new(p_resp.rect.left() + 56.0, p_resp.rect.top() + 18.0),
        Pos2::new(p_resp.rect.right() - 12.0, p_resp.rect.bottom() - 22.0),
    );
    pp.text(Pos2::new(pplot.left(), p_resp.rect.top() + 3.0), Align2::LEFT_TOP, "Phase (degrees)", FontId::proportional(11.0), Palette::TEXT);
    draw_graticule(&pp, pplot, (log_max - log_min).round().max(2.0) as usize, 4);
    for (j, deg) in [180.0_f64, 90.0, 0.0, -90.0, -180.0].iter().enumerate() {
        let frac = j as f32 / 4.0;
        pp.text(Pos2::new(pplot.left() - 6.0, pplot.top() + frac * pplot.height()), Align2::RIGHT_CENTER, format!("{deg:.0}°"), FontId::monospace(9.5), Palette::TEXT_SEC);
    }
    let start_dec = log_min.ceil() as i32;
    let end_dec = log_max.floor() as i32;
    for d in start_dec..=end_dec {
        let f = 10_f64.powi(d);
        let x = pplot.left() + ((d as f64 - log_min) / (log_max - log_min)) as f32 * pplot.width();
        let lbl = if f >= 1000.0 { format!("{:.0}kHz", f / 1000.0) } else { format!("{f:.0}Hz") };
        pp.text(Pos2::new(x, pplot.bottom() + 4.0), Align2::CENTER_TOP, lbl, FontId::monospace(9.5), Palette::TEXT_SEC);
    }
    let pclip = pp.with_clip_rect(pplot);
    for (idx, (name, pts)) in ac.traces.iter().enumerate() {
        if state.hidden_channels.contains(name) {
            continue;
        }
        let col = SCOPE_PALETTE[idx % SCOPE_PALETTE.len()];
        let st = Stroke::new(1.7_f32, col);
        for w in pts.windows(2) {
            let x0 = pplot.left() + ((w[0].freq_hz.max(1e-3).log10() - log_min) / (log_max - log_min)) as f32 * pplot.width();
            let x1 = pplot.left() + ((w[1].freq_hz.max(1e-3).log10() - log_min) / (log_max - log_min)) as f32 * pplot.width();
            let y0 = pplot.bottom() - ((w[0].phase_deg + 180.0) / 360.0) as f32 * pplot.height();
            let y1 = pplot.bottom() - ((w[1].phase_deg + 180.0) / 360.0) as f32 * pplot.height();
            pclip.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], st);
        }
    }

    // Linked hover frequency cursor across both plots
    if let Some(hp) = m_resp.hover_pos().or_else(|| p_resp.hover_pos()) {
        if hp.x >= mplot.left() && hp.x <= mplot.right() {
            let frac = ((hp.x - mplot.left()) / mplot.width()).clamp(0.0, 1.0) as f64;
            let freq = 10_f64.powf(log_min + frac * (log_max - log_min));
            let idx = ac.frequencies.partition_point(|&f| f < freq).min(ac.frequencies.len() - 1);
            let f_actual = ac.frequencies[idx];
            let x = mplot.left() + ((f_actual.log10() - log_min) / (log_max - log_min)) as f32 * mplot.width();
            mclip.line_segment([Pos2::new(x, mplot.top()), Pos2::new(x, mplot.bottom())], Stroke::new(1.0_f32, Palette::TEXT_SEC));
            pclip.line_segment([Pos2::new(x, pplot.top()), Pos2::new(x, pplot.bottom())], Stroke::new(1.0_f32, Palette::TEXT_SEC));
            let mut summary = format!("f = {f_actual:.1} Hz");
            for (name, pts) in &ac.traces {
                if !state.hidden_channels.contains(name) {
                    if let Some(p) = pts.get(idx) {
                        summary.push_str(&format!("  |  {name}: {:.2} dB, {:.1}°", p.mag_db, p.phase_deg));
                    }
                }
            }
            ui.small(summary);
        }
    }

    // Auto-detected -3dB cutoff readout per trace
    let mut cutoffs = Vec::new();
    for (name, pts) in &ac.traces {
        if let Some(p0) = pts.first() {
            let target = p0.mag_db - 3.0;
            if let Some(fc) = pts.iter().find(|p| p.mag_db <= target) {
                cutoffs.push(format!("{name}: fc ≈ {:.1} Hz", fc.freq_hz));
            }
        }
    }
    if !cutoffs.is_empty() {
        ui.small(format!("Estimated -3 dB corner(s):  {}", cutoffs.join("   ·   ")));
    }
}

fn draw_dc_op(ui: &mut egui::Ui, dc_res: Option<&DcResult>) {
    let Some(dc) = dc_res else {
        ui.label("No DC operating point solved yet.");
        return;
    };
    ui.strong("DC Operating Point (Newton-Raphson MNA)");
    ui.small(format!(
        "Converged in {} iteration(s)  ·  residual {:.2e}",
        dc.iterations, dc.residual
    ));
    ui.add_space(6.0);
    let max_v = dc
        .node_voltages
        .values()
        .map(|v| v.abs())
        .fold(1.0_f64, f64::max);
    egui::Grid::new("dc_op_grid").striped(true).spacing([22.0, 5.0]).show(ui, |ui| {
        ui.strong("Node");
        ui.strong("Voltage");
        ui.strong("Level");
        ui.end_row();
        for (node, v) in &dc.node_voltages {
            ui.monospace(node);
            ui.monospace(format!("{v:+.4} V"));
            let frac = (v.abs() / max_v).clamp(0.0, 1.0) as f32;
            ui.add(egui::ProgressBar::new(frac).desired_width(180.0));
            ui.end_row();
        }
    });
}

fn draw_dc_sweep(ui: &mut egui::Ui, state: &mut SimViewState, project: &Project) {
    let sweepable: Vec<String> = project
        .components
        .iter()
        .filter(|c| matches!(c.kind, ComponentKind::DcVoltage | ComponentKind::Resistor | ComponentKind::DcCurrent))
        .map(|c| c.id.clone())
        .collect();
    if sweepable.is_empty() {
        ui.label("Add a DC Voltage Source, Current Source, or Resistor to run a DC Sweep.");
        return;
    }
    if !sweepable.contains(&state.sweep_comp_id) {
        state.sweep_comp_id = sweepable[0].clone();
    }

    ui.horizontal_wrapped(|ui| {
        ui.label("Component:");
        egui::ComboBox::from_id_salt("dc_sweep_comp")
            .selected_text(&state.sweep_comp_id)
            .show_ui(ui, |ui| {
                for id in &sweepable {
                    ui.selectable_value(&mut state.sweep_comp_id, id.clone(), id);
                }
            });
        ui.label("Start:");
        ui.add(egui::TextEdit::singleline(&mut state.sweep_start).desired_width(64.0));
        ui.label("Stop:");
        ui.add(egui::TextEdit::singleline(&mut state.sweep_stop).desired_width(64.0));
        ui.label("Steps:");
        ui.add(egui::DragValue::new(&mut state.sweep_steps).range(3..=50));
        if ui.button("Run DC Sweep").clicked() {
            match (state.sweep_start.trim().parse::<f64>(), state.sweep_stop.trim().parse::<f64>()) {
                (Ok(s0), Ok(s1)) if s0.is_finite() && s1.is_finite() => {
                    let n = state.sweep_steps.max(2);
                    let vals: Vec<String> = (0..n)
                        .map(|i| format!("{:.4}", s0 + (s1 - s0) * (i as f64 / (n - 1) as f64)))
                        .collect();
                    match simulate_dc_sweep(project, &state.sweep_comp_id, &vals) {
                        Ok(res) => {
                            state.sweep_result = Some(res);
                            state.sweep_error = None;
                        }
                        Err(e) => {
                            state.sweep_error = Some(e.to_string());
                            state.sweep_result = None;
                        }
                    }
                }
                _ => state.sweep_error = Some("Enter valid numeric start and stop values.".into()),
            }
        }
    });
    if let Some(err) = &state.sweep_error {
        ui.colored_label(Palette::ERR, err);
    }
    let Some(res) = &state.sweep_result else {
        ui.small("Configure start/stop values and click Run DC Sweep to plot transfer characteristics.");
        return;
    };
    if res.points.len() < 2 {
        return;
    }

    let x_min = res.points.first().unwrap().numeric_value;
    let x_max = res.points.last().unwrap().numeric_value;
    let x_span = (x_max - x_min).abs().max(1e-6);
    let nodes: Vec<String> = res.points[0]
        .node_voltages
        .keys()
        .filter(|k| *k != "GND")
        .cloned()
        .collect();
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    for pt in &res.points {
        for n in &nodes {
            if let Some(&v) = pt.node_voltages.get(n) {
                y_min = y_min.min(v);
                y_max = y_max.max(v);
            }
        }
    }
    if !y_min.is_finite() {
        y_min = 0.0;
        y_max = 5.0;
    }
    let y_span = (y_max - y_min).max(0.2);

    let (resp, painter) = ui.allocate_painter(Vec2::new(ui.available_width().max(260.0), 260.0), Sense::hover());
    let plot = Rect::from_min_max(
        Pos2::new(resp.rect.left() + 56.0, resp.rect.top() + 14.0),
        Pos2::new(resp.rect.right() - 14.0, resp.rect.bottom() - 24.0),
    );
    draw_graticule(&painter, plot, 8, 6);
    for (idx, n) in nodes.iter().enumerate() {
        let col = SCOPE_PALETTE[idx % SCOPE_PALETTE.len()];
        painter.text(
            plot.left_top() + Vec2::new(10.0 + idx as f32 * 85.0, 6.0),
            Align2::LEFT_TOP,
            n,
            FontId::monospace(10.0),
            col,
        );
        for w in res.points.windows(2) {
            let v0 = w[0].node_voltages.get(n).copied().unwrap_or(0.0);
            let v1 = w[1].node_voltages.get(n).copied().unwrap_or(0.0);
            let x0 = plot.left() + ((w[0].numeric_value - x_min) / x_span) as f32 * plot.width();
            let x1 = plot.left() + ((w[1].numeric_value - x_min) / x_span) as f32 * plot.width();
            let y0 = plot.bottom() - ((v0 - y_min) / y_span) as f32 * plot.height();
            let y1 = plot.bottom() - ((v1 - y_min) / y_span) as f32 * plot.height();
            painter.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], Stroke::new(2.0_f32, col));
        }
    }
    painter.text(Pos2::new(plot.left(), plot.bottom() + 4.0), Align2::LEFT_TOP, format!("{x_min:.2}"), FontId::monospace(9.5), Palette::TEXT_SEC);
    painter.text(Pos2::new(plot.right(), plot.bottom() + 4.0), Align2::RIGHT_TOP, format!("{x_max:.2}"), FontId::monospace(9.5), Palette::TEXT_SEC);
    painter.text(Pos2::new(plot.left() - 6.0, plot.top()), Align2::RIGHT_TOP, format!("{y_max:.2}V"), FontId::monospace(9.5), Palette::TEXT_SEC);
    painter.text(Pos2::new(plot.left() - 6.0, plot.bottom()), Align2::RIGHT_BOTTOM, format!("{y_min:.2}V"), FontId::monospace(9.5), Palette::TEXT_SEC);
}

fn draw_logic_analyzer(
    ui: &mut egui::Ui,
    mixed_res: Option<&MixedSignalResult>,
    mcu_res: Option<&McuSimResult>,
) {
    let port_history: Vec<u8> = if let Some(mx) = mixed_res {
        mx.port_b_history.clone()
    } else if let Some(mcu) = mcu_res {
        mcu.samples.iter().map(|s| s.port_b).collect()
    } else {
        Vec::new()
    };

    if port_history.is_empty() {
        ui.label("No MCU GPIO logic trace captured. Load an MCU demo (e.g., Live 3D MCU or AVR MCU) and re-run simulation.");
        return;
    }

    ui.strong(format!("Digital Logic Analyzer — PORTB[0..7] ({} samples)", port_history.len()));
    let row_h = 34.0;
    let total_h = row_h * 8.0 + 24.0;
    let (resp, painter) = ui.allocate_painter(Vec2::new(ui.available_width().max(260.0), total_h), Sense::hover());
    let rect = resp.rect;
    painter.rect_filled(rect, Rounding::same(2.0), Color32::from_rgb(10, 14, 18));
    painter.rect_stroke(rect, Rounding::same(2.0), Stroke::new(1.0_f32, Palette::BORDER_STRONG));

    let label_w = 54.0;
    let wave_x0 = rect.left() + label_w;
    let wave_w = (rect.width() - label_w - 10.0).max(40.0);
    let n = port_history.len().max(2);

    for bit in 0..8u8 {
        let y_top = rect.top() + 8.0 + bit as f32 * row_h;
        let y_hi = y_top + 6.0;
        let y_lo = y_top + row_h - 8.0;
        let col = SCOPE_PALETTE[bit as usize % SCOPE_PALETTE.len()];
        painter.text(
            Pos2::new(rect.left() + 8.0, (y_hi + y_lo) * 0.5),
            Align2::LEFT_CENTER,
            format!("PB{bit}"),
            FontId::monospace(10.5),
            col,
        );
        painter.line_segment(
            [Pos2::new(wave_x0, y_top + row_h - 2.0), Pos2::new(rect.right(), y_top + row_h - 2.0)],
            Stroke::new(0.6_f32, Color32::from_rgb(32, 40, 50)),
        );
        let st = Stroke::new(1.8_f32, col);
        for i in 0..port_history.len() {
            let x0 = wave_x0 + (i as f32 / n as f32) * wave_w;
            let x1 = wave_x0 + ((i + 1) as f32 / n as f32) * wave_w;
            let val = ((port_history[i] >> bit) & 1) != 0;
            let y = if val { y_hi } else { y_lo };
            painter.line_segment([Pos2::new(x0, y), Pos2::new(x1, y)], st);
            if i > 0 {
                let prev = ((port_history[i - 1] >> bit) & 1) != 0;
                if prev != val {
                    painter.line_segment([Pos2::new(x0, y_lo), Pos2::new(x0, y_hi)], st);
                }
            }
        }
    }
}
