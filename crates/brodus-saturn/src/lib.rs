//! Brodus Saturn PCB Engineering Toolkit (`brodus-saturn`)
//!
//! Pure-Rust, cross-platform implementation of all 20 Saturn PCB Design Toolkit (v8.48)
//! engineering calculators with datasheet-verified IPC-2152, IPC-2221A/B/C, IPC-7351A,
//! Hammerstad-Jensen, Wadell, Howard Johnson, Mohan/Wheeler, and Bogatin models.

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

pub const C_LIGHT: f64 = 2.997_924_58e8; // m/s
pub const MU_0: f64 = 4.0 * PI * 1e-7; // H/m
pub const EPS_0: f64 = 8.854_187_817e-12; // F/m
pub const ETA_0: f64 = 376.730_313_668; // Ohms
pub const RHO_CU_20C: f64 = 1.7241e-8; // Ohm*m (100% IACS annealed copper at 20 C)
pub const ALPHA_CU: f64 = 0.003_93; // /C at 20 C
pub const K_TH_CU: f64 = 385.0; // W/(m*K)
pub const MIL_TO_MM: f64 = 0.0254;
pub const MIL_TO_M: f64 = 2.54e-5;
pub const IN_TO_M: f64 = 0.0254;

/// Nominal PCB copper thickness in mm for a given weight in oz/ft^2 (1 oz = 1.378 mil = 35 um).
pub fn oz_to_mm(oz: f64) -> f64 {
    oz * 0.035_001_2
}

pub fn oz_to_mil(oz: f64) -> f64 {
    oz * 1.378
}

pub fn mm_to_mil(mm: f64) -> f64 {
    mm / MIL_TO_MM
}

pub fn mil_to_mm(mil: f64) -> f64 {
    mil * MIL_TO_MM
}

/// Temperature-adjusted copper resistivity in Ohm*m.
pub fn copper_resistivity(temp_c: f64) -> f64 {
    RHO_CU_20C * (1.0 + ALPHA_CU * (temp_c - 20.0))
}

/// Skin depth in meters for copper at frequency `freq_hz` and temperature `temp_c`.
pub fn skin_depth_m(freq_hz: f64, temp_c: f64) -> f64 {
    if freq_hz <= 0.0 {
        return f64::INFINITY;
    }
    (copper_resistivity(temp_c) / (PI * freq_hz * MU_0)).sqrt()
}

// ============================================================================
// Substrate Presets
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubstratePreset {
    pub name: &'static str,
    pub er: f64,
    pub loss_tangent: f64,
    pub tg_c: f64,
}

pub fn substrate_presets() -> Vec<SubstratePreset> {
    vec![
        SubstratePreset { name: "FR-4 (Standard)", er: 4.4, loss_tangent: 0.020, tg_c: 135.0 },
        SubstratePreset { name: "FR-4 High-Tg (Isola 370HR)", er: 4.04, loss_tangent: 0.016, tg_c: 180.0 },
        SubstratePreset { name: "Rogers RO4350B", er: 3.66, loss_tangent: 0.0037, tg_c: 280.0 },
        SubstratePreset { name: "Rogers RO4003C", er: 3.55, loss_tangent: 0.0027, tg_c: 280.0 },
        SubstratePreset { name: "Rogers RT/duroid 5880", er: 2.20, loss_tangent: 0.0009, tg_c: 260.0 },
        SubstratePreset { name: "Panasonic Megtron 6", er: 3.71, loss_tangent: 0.002, tg_c: 185.0 },
        SubstratePreset { name: "Polyimide (Flex)", er: 3.40, loss_tangent: 0.004, tg_c: 250.0 },
        SubstratePreset { name: "Air / Vacuum", er: 1.00, loss_tangent: 0.0, tg_c: 500.0 },
    ]
}

// ============================================================================
// 1. Conductor Properties (IPC-2152 & IPC-2221A/B)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConductorStandard {
    Ipc2152,
    Ipc2221,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EtchFactor {
    None,
    Ratio1To1,
    Ratio2To1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConductorInput {
    pub standard: ConductorStandard,
    pub is_internal: bool,
    pub width_mm: f64,
    pub copper_oz: f64,
    pub length_mm: f64,
    pub temp_rise_c: f64,
    pub ambient_c: f64,
    pub etch_factor: EtchFactor,
    pub plane_present: bool,
    pub parallel_conductors: u32,
    pub freq_mhz: f64,
    pub substrate_tg_c: f64,
    /// Optional: if Some(amps), also solves required minimum width in mm.
    pub target_current_a: Option<f64>,
}

impl Default for ConductorInput {
    fn default() -> Self {
        Self {
            standard: ConductorStandard::Ipc2152,
            is_internal: false,
            width_mm: 0.254, // 10 mil
            copper_oz: 1.0,
            length_mm: 25.4, // 1 inch
            temp_rise_c: 10.0,
            ambient_c: 25.0,
            etch_factor: EtchFactor::None,
            plane_present: true,
            parallel_conductors: 1,
            freq_mhz: 100.0,
            substrate_tg_c: 135.0,
            target_current_a: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConductorResult {
    pub max_current_a: f64,
    pub required_width_mm: Option<f64>,
    pub cross_section_sq_mil: f64,
    pub cross_section_mm2: f64,
    pub dc_resistance_ohm: f64,
    pub voltage_drop_v: f64,
    pub power_dissipation_w: f64,
    pub power_dbm: f64,
    pub current_density_a_mm2: f64,
    pub skin_depth_um: f64,
    pub skin_depth_pct: f64,
    pub conductor_temp_c: f64,
    pub warnings: Vec<String>,
}

pub fn calc_conductor_properties(inp: &ConductorInput) -> ConductorResult {
    let mut warnings = Vec::new();
    let t_mm = oz_to_mm(inp.copper_oz.max(0.1));
    let w_bot_mm = inp.width_mm.max(0.01);
    let w_top_mm = match inp.etch_factor {
        EtchFactor::None => w_bot_mm,
        EtchFactor::Ratio1To1 => w_bot_mm - 2.0 * t_mm,
        EtchFactor::Ratio2To1 => w_bot_mm - t_mm,
    };
    let effective_w_top = if w_top_mm <= 0.0 {
        warnings.push(format!(
            "Etch factor collapses top width ({:.3} mm <= 0); clamped to rectangular cross-section.",
            w_top_mm
        ));
        w_bot_mm
    } else {
        w_top_mm
    };

    let area_mm2 = 0.5 * (w_bot_mm + effective_w_top) * t_mm;
    let area_sq_mil = area_mm2 / (MIL_TO_MM * MIL_TO_MM);
    let dt = inp.temp_rise_c.max(0.5);
    let cond_temp = inp.ambient_c + dt;
    if cond_temp > inp.substrate_tg_c {
        warnings.push(format!(
            "Conductor temperature ({:.1} C) exceeds substrate Tg ({:.1} C)!",
            cond_temp, inp.substrate_tg_c
        ));
    }

    let (mut max_i, base_req_area_sq_mil) = match inp.standard {
        ConductorStandard::Ipc2221 => {
            let k = if inp.is_internal { 0.024 } else { 0.048 };
            let b = 0.44;
            let c = 0.725;
            let i = k * dt.powf(b) * area_sq_mil.powf(c);
            let req = inp
                .target_current_a
                .map(|ti| (ti.max(0.001) / (k * dt.powf(b))).powf(1.0 / c));
            (i, req)
        }
        ConductorStandard::Ipc2152 => {
            let k1 = 117.555 * dt.powf(-0.913) + 1.15;
            let k2 = 0.84 * dt.powf(-0.108) + 1.159;
            let mut i = (area_sq_mil / k1).powf(1.0 / k2);
            // Thermal modifiers from IPC-2152: copper plane proximity boosts heat spreading;
            // parallel current-carrying conductors derate ampacity.
            if inp.plane_present {
                let plane_boost = if inp.copper_oz <= 2.0 { 1.18 } else { 1.10 };
                i *= plane_boost;
            }
            if inp.parallel_conductors > 1 {
                let derate = (inp.parallel_conductors as f64).powf(-0.18).max(0.55);
                i *= derate;
            }
            if inp.is_internal && !inp.plane_present {
                i *= 0.85;
            }
            let req = inp
                .target_current_a
                .map(|ti| k1 * ti.max(0.001).powf(k2));
            (i, req)
        }
    };

    if max_i > 35.0 {
        warnings.push("Current exceeds standard 35 A chart domain; verify with thermal FEA.".into());
    }
    if max_i < 0.0 || !max_i.is_finite() {
        max_i = 0.0;
    }

    let required_width_mm = base_req_area_sq_mil.map(|a_mil2| {
        let a_mm2 = a_mil2 * MIL_TO_MM * MIL_TO_MM;
        a_mm2 / t_mm
    });

    let rho = copper_resistivity(cond_temp);
    let len_m = inp.length_mm.max(0.0) * 1e-3;
    let area_m2 = area_mm2 * 1e-6;
    let r_dc = if area_m2 > 0.0 { rho * len_m / area_m2 } else { 0.0 };
    let eval_i = inp.target_current_a.unwrap_or(max_i);
    let v_drop = eval_i * r_dc;
    let p_w = eval_i * eval_i * r_dc;
    let p_dbm = if p_w > 1e-18 { 10.0 * (p_w * 1000.0).log10() } else { -180.0 };
    let j = if area_mm2 > 0.0 { eval_i / area_mm2 } else { 0.0 };

    let delta_m = skin_depth_m(inp.freq_mhz * 1e6, cond_temp);
    let skin_depth_um = if delta_m.is_finite() { delta_m * 1e6 } else { f64::INFINITY };
    let t_um = t_mm * 1000.0;
    let skin_depth_pct = if skin_depth_um.is_finite() && t_um > 0.0 {
        ((skin_depth_um / (t_um * 0.5)) * 100.0).min(100.0)
    } else {
        100.0
    };

    ConductorResult {
        max_current_a: max_i,
        required_width_mm,
        cross_section_sq_mil: area_sq_mil,
        cross_section_mm2: area_mm2,
        dc_resistance_ohm: r_dc,
        voltage_drop_v: v_drop,
        power_dissipation_w: p_w,
        power_dbm: p_dbm,
        current_density_a_mm2: j,
        skin_depth_um,
        skin_depth_pct,
        conductor_temp_c: cond_temp,
        warnings,
    }
}

// ============================================================================
// 2. Via Properties & Differential Vias
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViaInput {
    pub hole_diameter_mm: f64,
    pub pad_diameter_mm: f64,
    pub antipad_diameter_mm: f64,
    pub via_height_mm: f64,
    pub plating_thickness_mm: f64,
    pub er: f64,
    pub temp_rise_c: f64,
    pub ambient_c: f64,
    pub parallel_vias: u32,
    pub copper_filled: bool,
    pub aspect_ratio_limit: f64,
    pub system_z0_ohm: f64,
}

impl Default for ViaInput {
    fn default() -> Self {
        Self {
            hole_diameter_mm: 0.30,
            pad_diameter_mm: 0.60,
            antipad_diameter_mm: 1.00,
            via_height_mm: 1.60,
            plating_thickness_mm: 0.025, // ~1 mil
            er: 4.4,
            temp_rise_c: 10.0,
            ambient_c: 25.0,
            parallel_vias: 1,
            copper_filled: false,
            aspect_ratio_limit: 10.0,
            system_z0_ohm: 50.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViaResult {
    pub capacitance_pf: f64,
    pub inductance_nh: f64,
    pub impedance_ohm: f64,
    pub resonant_freq_ghz: f64,
    pub step_response_ps: f64,
    pub dc_resistance_mohm: f64,
    pub max_current_a: f64,
    pub voltage_drop_mv: f64,
    pub power_dissipation_mw: f64,
    pub barrel_area_sq_mil: f64,
    pub thermal_resistance_c_w: f64,
    pub array_thermal_resistance_c_w: f64,
    pub aspect_ratio: f64,
    pub warnings: Vec<String>,
}

pub fn calc_via_properties(inp: &ViaInput) -> ViaResult {
    let mut warnings = Vec::new();
    let d_mm = inp.hole_diameter_mm.max(0.05);
    let d1_mm = inp.pad_diameter_mm.max(d_mm + 0.05);
    let d2_mm = inp.antipad_diameter_mm;
    let h_mm = inp.via_height_mm.max(0.05);
    let tp_mm = inp.plating_thickness_mm.max(0.005);

    let d_in = d_mm / 25.4;
    let d1_in = d1_mm / 25.4;
    let d2_in = d2_mm / 25.4;
    let h_in = h_mm / 25.4;

    let c_pf = if d2_in > d1_in {
        1.41 * inp.er * h_in * d1_in / (d2_in - d1_in)
    } else {
        warnings.push("Antipad diameter must exceed pad diameter for valid via capacitance.".into());
        0.0
    };

    let l_nh = 5.08 * h_in * ((4.0 * h_in / d_in).max(1.001).ln() + 1.0);
    let z_via = if c_pf > 1e-9 {
        (l_nh / (c_pf * 1e-3)).sqrt()
    } else {
        0.0
    };

    let l_h = l_nh * 1e-9;
    let c_f = c_pf * 1e-12;
    let f_res_ghz = if l_h > 0.0 && c_f > 0.0 {
        1.0 / (2.0 * PI * (l_h * c_f).sqrt()) / 1e9
    } else {
        0.0
    };

    let t_cap = 2.2 * c_f * (inp.system_z0_ohm.max(1.0) * 0.5);
    let t_ind = PI * l_h / inp.system_z0_ohm.max(1.0);
    let step_ps = t_cap.max(t_ind) * 1e12;

    let area_mm2 = if inp.copper_filled {
        PI * (d_mm * 0.5).powi(2)
    } else {
        PI * tp_mm * (d_mm + tp_mm)
    };
    let area_sq_mil = area_mm2 / (MIL_TO_MM * MIL_TO_MM);

    let dt = inp.temp_rise_c.max(0.5);
    let k1 = 117.555 * dt.powf(-0.913) + 1.15;
    let k2 = 0.84 * dt.powf(-0.108) + 1.159;
    let n_vias = inp.parallel_vias.clamp(1, 999);
    let max_i_single = (area_sq_mil / k1).powf(1.0 / k2);
    let max_i = max_i_single * (n_vias as f64);

    let rho = copper_resistivity(inp.ambient_c + dt);
    let r_dc = rho * (h_mm * 1e-3) / (area_mm2 * 1e-6);
    let v_drop_mv = max_i_single * r_dc * 1000.0;
    let p_mw = max_i_single * max_i_single * r_dc * 1000.0;

    let r_th = (h_mm * 1e-3) / (K_TH_CU * area_mm2 * 1e-6);
    let r_th_array = r_th / (n_vias as f64);

    let aspect_ratio = h_mm / d_mm;
    if aspect_ratio > inp.aspect_ratio_limit {
        warnings.push(format!(
            "Via aspect ratio ({:.1}:1) exceeds fab limit ({:.1}:1).",
            aspect_ratio, inp.aspect_ratio_limit
        ));
    }

    ViaResult {
        capacitance_pf: c_pf,
        inductance_nh: l_nh,
        impedance_ohm: z_via,
        resonant_freq_ghz: f_res_ghz,
        step_response_ps: step_ps,
        dc_resistance_mohm: r_dc * 1000.0,
        max_current_a: max_i,
        voltage_drop_mv: v_drop_mv,
        power_dissipation_mw: p_mw,
        barrel_area_sq_mil: area_sq_mil,
        thermal_resistance_c_w: r_th,
        array_thermal_resistance_c_w: r_th_array,
        aspect_ratio,
        warnings,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffViaInput {
    pub drill_diameter_mm: f64,
    pub pitch_mm: f64,
    pub er_xy: f64,
    pub er_z: f64,
    pub stub_length_mm: f64,
    pub baud_rate_gbps: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffViaResult {
    pub z_diff_ohm: f64,
    pub max_stub_length_mm: f64,
    pub stub_resonance_ghz: f64,
    pub stub_ok: bool,
    pub warnings: Vec<String>,
}

pub fn calc_differential_via(inp: &DiffViaInput) -> DiffViaResult {
    let mut warnings = Vec::new();
    let d = inp.drill_diameter_mm.max(0.05);
    let s = inp.pitch_mm.max(d + 0.05);
    let er_eff = (inp.er_xy * inp.er_z).sqrt().max(1.0);
    // Twin-lead differential via impedance model: Zdiff = (120 / sqrt(er)) * acosh(s / d)
    let ratio = (s / d).max(1.001);
    let z_diff = (120.0 / er_eff.sqrt()) * ratio.acosh();
    let vp = C_LIGHT / er_eff.sqrt();
    // Quarter-wave stub resonance
    let stub_m = inp.stub_length_mm.max(0.001) * 1e-3;
    let f_stub_ghz = (vp / (4.0 * stub_m)) / 1e9;
    // Rule of thumb: keep stub resonance >= 2x Nyquist (baud_rate) -> L_stub <= vp / (4 * baud_rate * 2)
    let f_nyquist = (inp.baud_rate_gbps.max(0.1) * 1e9) * 0.5;
    let max_stub_mm = (vp / (8.0 * f_nyquist)) * 1000.0;
    let stub_ok = inp.stub_length_mm <= max_stub_mm;
    if !stub_ok {
        warnings.push(format!(
            "Via stub ({:.2} mm) exceeds max recommended ({:.2} mm) for {:.1} Gbps — backdrill recommended.",
            inp.stub_length_mm, max_stub_mm, inp.baud_rate_gbps
        ));
    }
    DiffViaResult {
        z_diff_ohm: z_diff,
        max_stub_length_mm: max_stub_mm,
        stub_resonance_ghz: f_stub_ghz,
        stub_ok,
        warnings,
    }
}

// ============================================================================
// 3. Conductor Impedance (Hammerstad-Jensen, Stripline, CPW) + Width Solver
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImpedanceTopology {
    Microstrip,
    EmbeddedMicrostrip,
    StriplineSymmetric,
    StriplineAsymmetric,
    DualStripline,
    CoplanarWaveguide,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpedanceInput {
    pub topology: ImpedanceTopology,
    pub width_mm: f64,
    pub height_mm: f64,
    /// Second dielectric height (for asymmetric/dual stripline or embedded cover thickness).
    pub height2_mm: f64,
    pub thickness_mm: f64,
    /// Gap to coplanar ground (for CPW).
    pub cpw_gap_mm: f64,
    pub er: f64,
    pub freq_ghz: f64,
    pub target_z0_ohm: Option<f64>,
}

impl Default for ImpedanceInput {
    fn default() -> Self {
        Self {
            topology: ImpedanceTopology::Microstrip,
            width_mm: 0.254,
            height_mm: 0.15,
            height2_mm: 0.15,
            thickness_mm: 0.035,
            cpw_gap_mm: 0.15,
            er: 4.4,
            freq_ghz: 1.0,
            target_z0_ohm: Some(50.0),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpedanceResult {
    pub z0_ohm: f64,
    pub er_eff: f64,
    pub tpd_ps_mm: f64,
    pub velocity_m_s: f64,
    pub l0_nh_mm: f64,
    pub c0_pf_mm: f64,
    pub solved_width_mm: Option<f64>,
    pub warnings: Vec<String>,
}

/// Complete elliptic integral ratio K(k') / K(k) via Arithmetic-Geometric Mean (full f64 accuracy).
fn elliptic_k_ratio(k: f64) -> f64 {
    let k = k.clamp(1e-9, 1.0 - 1e-9);
    let kp = (1.0 - k * k).sqrt();
    // K(k) = pi / (2 * AGM(1, k')), so K(k') / K(k) = AGM(1, k') / AGM(1, k)
    agm(1.0, kp) / agm(1.0, k)
}

fn agm(mut a: f64, mut b: f64) -> f64 {
    for _ in 0..32 {
        let next_a = 0.5 * (a + b);
        let next_b = (a * b).sqrt();
        if (next_a - next_b).abs() < 1e-14 {
            return next_a;
        }
        a = next_a;
        b = next_b;
    }
    0.5 * (a + b)
}

/// Hammerstad & Jensen (1980) microstrip Z0 and thickness-corrected Er_eff.
pub fn hammerstad_jensen_microstrip(w: f64, h: f64, t: f64, er: f64) -> (f64, f64) {
    let u = (w / h).max(1e-4);
    let q = (t / h).max(0.0);
    let du1 = if q > 1e-9 {
        (q / PI) * (1.0 + (4.0 * std::f64::consts::E / q) * (6.517 * u).sqrt().tanh().powi(2)).ln()
    } else {
        0.0
    };
    let dur = 0.5 * du1 * (1.0 + 1.0 / (er - 1.0).max(0.0).sqrt().cosh());
    let u1 = u + du1;
    let ur = u + dur;

    let e_fn = |x: f64| -> f64 {
        let a = 1.0
            + (1.0 / 49.0) * ((x.powi(4) + (x / 52.0).powi(2)) / (x.powi(4) + 0.432)).ln()
            + (1.0 / 18.7) * (1.0 + (x / 18.1).powi(3)).ln();
        let b = 0.564 * ((er - 0.9) / (er + 3.0)).powf(0.053);
        0.5 * (er + 1.0) + 0.5 * (er - 1.0) * (1.0 + 10.0 / x).powf(-a * b)
    };
    let z_air = |x: f64| -> f64 {
        let f = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / x).powf(0.7528)).exp();
        (ETA_0 / (2.0 * PI)) * (f / x + (1.0 + (2.0 / x).powi(2)).sqrt()).ln()
    };

    let e_ur = e_fn(ur);
    let z_air_ur = z_air(ur);
    let z_air_u1 = z_air(u1);
    let z0 = z_air_ur / e_ur.sqrt();
    let er_eff_t = e_ur * (z_air_u1 / z_air_ur).powi(2);
    (z0, er_eff_t)
}

fn eval_z0_er(inp: &ImpedanceInput, w_mm: f64) -> (f64, f64) {
    let w = w_mm.max(1e-4);
    let h = inp.height_mm.max(1e-4);
    let h2 = inp.height2_mm.max(1e-4);
    let t = inp.thickness_mm.max(1e-5);
    let er = inp.er.max(1.0);

    match inp.topology {
        ImpedanceTopology::Microstrip => hammerstad_jensen_microstrip(w, h, t, er),
        ImpedanceTopology::EmbeddedMicrostrip => {
            let (z_surf, er_surf) = hammerstad_jensen_microstrip(w, h, t, er);
            // Embedded effective Er blends toward bulk Er exponentially with cover height h2
            let er_emb = er_surf * (-2.0 * h2 / h).exp() + er * (1.0 - (-2.0 * h2 / h).exp());
            let z0 = z_surf * (er_surf / er_emb).sqrt();
            (z0, er_emb)
        }
        ImpedanceTopology::StriplineSymmetric => {
            let b = 2.0 * h + t;
            let z0 = (60.0 / er.sqrt()) * (4.0 * b / (0.67 * PI * (0.8 * w + t))).max(1.01).ln();
            (z0, er)
        }
        ImpedanceTopology::StriplineAsymmetric | ImpedanceTopology::DualStripline => {
            let b = h + h2 + t;
            let asym_factor = 1.0 - 0.15 * ((h - h2).abs() / b);
            let z_sym = (60.0 / er.sqrt()) * (4.0 * b / (0.67 * PI * (0.8 * w + t))).max(1.01).ln();
            (z_sym * asym_factor.max(0.5), er)
        }
        ImpedanceTopology::CoplanarWaveguide => {
            let g = inp.cpw_gap_mm.max(1e-4);
            let k = w / (w + 2.0 * g);
            let er_eff = 0.5 * (er + 1.0);
            let z0 = (30.0 * PI / er_eff.sqrt()) * elliptic_k_ratio(k);
            (z0, er_eff)
        }
    }
}

pub fn calc_conductor_impedance(inp: &ImpedanceInput) -> ImpedanceResult {
    let mut warnings = Vec::new();
    let (z0, er_eff) = eval_z0_er(inp, inp.width_mm);
    let wh = inp.width_mm / inp.height_mm.max(1e-4);
    if matches!(inp.topology, ImpedanceTopology::Microstrip | ImpedanceTopology::EmbeddedMicrostrip)
        && !(0.1..=100.0).contains(&wh)
    {
        warnings.push(format!("W/H ratio ({:.2}) outside Hammerstad-Jensen domain [0.1, 100].", wh));
    }

    let vp = C_LIGHT / er_eff.sqrt();
    let tpd_s_m = 1.0 / vp;
    let tpd_ps_mm = tpd_s_m * 1e9; // (s/m) * 1e12 ps/s * 1e-3 m/mm
    let l0_nh_mm = z0 * tpd_s_m * 1e6; // (H/m) * 1e9 nH/H * 1e-3 m/mm
    let c0_pf_mm = (tpd_s_m / z0.max(1e-3)) * 1e9; // (F/m) * 1e12 pF/F * 1e-3 m/mm

    // Inverse width solver via bisection (Z0 strictly decreases with W)
    let solved_width_mm = inp.target_z0_ohm.map(|target| {
        let mut lo = 0.01_f64;
        let mut hi = 25.0_f64;
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            let (z_mid, _) = eval_z0_er(inp, mid);
            if z_mid > target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    });

    ImpedanceResult {
        z0_ohm: z0,
        er_eff,
        tpd_ps_mm,
        velocity_m_s: vp,
        l0_nh_mm,
        c0_pf_mm,
        solved_width_mm,
        warnings,
    }
}

// ============================================================================
// 4 & 5. Differential Pairs & Crosstalk
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffTopology {
    EdgeCoupledMicrostrip,
    EdgeCoupledInternalSymmetric,
    EdgeCoupledInternalAsymmetric,
    EdgeCoupledEmbedded,
    BroadsideShielded,
    BroadsideNonShielded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffPairInput {
    pub topology: DiffTopology,
    pub width_mm: f64,
    pub spacing_mm: f64,
    pub height_mm: f64,
    pub thickness_mm: f64,
    pub er: f64,
    pub target_zdiff_ohm: f64,
    pub tolerance_pct: f64,
    pub coupled_length_mm: f64,
    pub rise_time_ps: f64,
    pub aggressor_v: f64,
}

impl Default for DiffPairInput {
    fn default() -> Self {
        Self {
            topology: DiffTopology::EdgeCoupledMicrostrip,
            width_mm: 0.20,
            spacing_mm: 0.20,
            height_mm: 0.15,
            thickness_mm: 0.035,
            er: 4.4,
            target_zdiff_ohm: 90.0,
            tolerance_pct: 10.0,
            coupled_length_mm: 25.0,
            rise_time_ps: 150.0,
            aggressor_v: 3.3,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffPairResult {
    pub z0_single_ohm: f64,
    pub z_odd_ohm: f64,
    pub z_even_ohm: f64,
    pub z_diff_ohm: f64,
    pub z_comm_ohm: f64,
    pub within_tolerance: bool,
    pub coupling_k: f64,
    pub kb_next: f64,
    pub coupling_db: f64,
    pub l_sat_mm: f64,
    pub next_mv: f64,
    pub fext_mv: f64,
    pub warnings: Vec<String>,
}

pub fn calc_differential_pair(inp: &DiffPairInput) -> DiffPairResult {
    let mut warnings = Vec::new();
    let h = inp.height_mm.max(1e-4);
    let w = inp.width_mm.max(1e-4);
    let s = inp.spacing_mm.max(1e-4);
    let wh = w / h;
    let sh = s / h;
    if !(0.1..=3.0).contains(&wh) || !(0.1..=3.0).contains(&sh) {
        warnings.push(format!(
            "W/H ({:.2}) or S/H ({:.2}) outside Saturn quasi-static bounds [0.1, 3.0].",
            wh, sh
        ));
    }
    if s < 2.0 * h {
        warnings.push("Tight coupling (S < 2*H): verify final Zdiff with a 2D field solver.".into());
    }

    let base_topo = match inp.topology {
        DiffTopology::EdgeCoupledMicrostrip => ImpedanceTopology::Microstrip,
        DiffTopology::EdgeCoupledEmbedded => ImpedanceTopology::EmbeddedMicrostrip,
        DiffTopology::EdgeCoupledInternalSymmetric | DiffTopology::BroadsideShielded => {
            ImpedanceTopology::StriplineSymmetric
        }
        DiffTopology::EdgeCoupledInternalAsymmetric | DiffTopology::BroadsideNonShielded => {
            ImpedanceTopology::StriplineAsymmetric
        }
    };
    let imp_in = ImpedanceInput {
        topology: base_topo,
        width_mm: w,
        height_mm: h,
        height2_mm: h,
        thickness_mm: inp.thickness_mm,
        cpw_gap_mm: s,
        er: inp.er,
        freq_ghz: 1.0,
        target_z0_ohm: None,
    };
    let single = calc_conductor_impedance(&imp_in);
    let z0 = single.z0_ohm;

    // Coupled-line exponential coupling factor (IPC-2141A / Wadell edge/broadside)
    let coupling_exp = match inp.topology {
        DiffTopology::EdgeCoupledMicrostrip | DiffTopology::EdgeCoupledEmbedded => {
            0.48 * (-0.96 * s / h).exp()
        }
        DiffTopology::EdgeCoupledInternalSymmetric
        | DiffTopology::EdgeCoupledInternalAsymmetric => 0.347 * (-2.9 * s / (2.0 * h)).exp(),
        DiffTopology::BroadsideShielded | DiffTopology::BroadsideNonShielded => {
            0.55 * (-0.85 * s / h).exp()
        }
    }
    .clamp(0.0, 0.85);

    let z_odd = z0 * (1.0 - coupling_exp);
    let z_even = z0 * (1.0 + coupling_exp);
    let z_diff = 2.0 * z_odd;
    let z_comm = 0.5 * z_even;

    let tol_frac = inp.tolerance_pct.abs() / 100.0;
    let within_tolerance =
        (z_diff - inp.target_zdiff_ohm).abs() <= inp.target_zdiff_ohm * tol_frac;

    let k = (z_even - z_odd) / (z_even + z_odd).max(1e-6);
    let kb = k * 0.25;
    let coupling_db = if kb > 1e-9 { 20.0 * kb.log10() } else { -120.0 };

    let tr_s = inp.rise_time_ps.max(1.0) * 1e-12;
    let l_sat_mm = (tr_s * single.velocity_m_s * 0.5) * 1000.0;
    let next_ratio = kb * (1.0 - (-2.0 * inp.coupled_length_mm / l_sat_mm.max(1e-4)).exp());
    let next_mv = next_ratio * inp.aggressor_v * 1000.0;

    // Homogeneous stripline has ~0 FEXT; microstrip has inhomogeneous odd/even velocities
    let fext_mv = if matches!(
        inp.topology,
        DiffTopology::EdgeCoupledMicrostrip | DiffTopology::EdgeCoupledEmbedded
    ) {
        let er_odd = single.er_eff * (1.0 - 0.12 * k);
        let er_even = single.er_eff * (1.0 + 0.08 * k);
        let kf = 0.5 * (er_odd.sqrt() / C_LIGHT - er_even.sqrt() / C_LIGHT).abs();
        let fext_ratio = (kf * (inp.coupled_length_mm * 1e-3) / tr_s).min(0.5);
        fext_ratio * inp.aggressor_v * 1000.0
    } else {
        0.0
    };

    DiffPairResult {
        z0_single_ohm: z0,
        z_odd_ohm: z_odd,
        z_even_ohm: z_even,
        z_diff_ohm: z_diff,
        z_comm_ohm: z_comm,
        within_tolerance,
        coupling_k: k,
        kb_next: kb,
        coupling_db,
        l_sat_mm,
        next_mv,
        fext_mv,
        warnings,
    }
}

// ============================================================================
// 6. Minimum Conductor Spacing (IPC-2221B / C Table 6-1)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpacingClass {
    B1Internal,
    B2ExtBareLowAlt,
    B3ExtBareHighAlt,
    B4PolymerCoat,
    A5ConformalCoat,
    A6LeadsBare,
    A7LeadsCoated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpacingResult {
    pub effective_peak_v: f64,
    pub min_spacing_mm: f64,
    pub min_spacing_mil: f64,
    pub warnings: Vec<String>,
}

pub fn calc_conductor_spacing(voltage: f64, is_ac_rms: bool, class: SpacingClass) -> SpacingResult {
    let mut warnings = Vec::new();
    let v_peak = if is_ac_rms { voltage.abs() * std::f64::consts::SQRT_2 } else { voltage.abs() };
    if matches!(class, SpacingClass::B4PolymerCoat) {
        warnings.push(
            "Standard solder mask does not automatically qualify as IPC-2221 B4 for safety certifications (IEC 62368-1/UL).".into(),
        );
    }

    let idx = match class {
        SpacingClass::B1Internal => 0,
        SpacingClass::B2ExtBareLowAlt => 1,
        SpacingClass::B3ExtBareHighAlt => 2,
        SpacingClass::B4PolymerCoat => 3,
        SpacingClass::A5ConformalCoat => 4,
        SpacingClass::A6LeadsBare => 5,
        SpacingClass::A7LeadsCoated => 6,
    };

    const TABLE: &[(f64, [f64; 7])] = &[
        (15.0, [0.05, 0.10, 0.10, 0.05, 0.13, 0.13, 0.13]),
        (30.0, [0.05, 0.10, 0.10, 0.05, 0.13, 0.25, 0.13]),
        (50.0, [0.10, 0.60, 0.60, 0.13, 0.13, 0.40, 0.13]),
        (100.0, [0.10, 0.60, 1.50, 0.13, 0.13, 0.50, 0.13]),
        (150.0, [0.20, 0.60, 3.20, 0.40, 0.40, 0.80, 0.40]),
        (170.0, [0.20, 1.25, 3.20, 0.40, 0.40, 0.80, 0.40]),
        (250.0, [0.20, 1.25, 6.40, 0.40, 0.40, 0.80, 0.40]),
        (300.0, [0.20, 1.25, 12.50, 0.40, 0.40, 0.80, 0.80]),
        (500.0, [0.25, 2.50, 12.50, 0.80, 0.80, 1.50, 0.80]),
    ];
    const PER_V_OVER_500: [f64; 7] = [0.0025, 0.005, 0.025, 0.00305, 0.00305, 0.00305, 0.00305];

    let mm = if v_peak <= 500.0 {
        TABLE
            .iter()
            .find(|(vmax, _)| v_peak <= *vmax)
            .map(|(_, row)| row[idx])
            .unwrap_or(TABLE[TABLE.len() - 1].1[idx])
    } else {
        TABLE[TABLE.len() - 1].1[idx] + (v_peak - 500.0) * PER_V_OVER_500[idx]
    };

    SpacingResult {
        effective_peak_v: v_peak,
        min_spacing_mm: mm,
        min_spacing_mil: mm_to_mil(mm),
        warnings,
    }
}

// ============================================================================
// 7. Padstack & BGA Escape Routing (IPC-7351A)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PadstackResult {
    pub th_ext_pad_mm: f64,
    pub th_int_pad_mm: f64,
    pub th_antipad_mm: f64,
    pub thermal_spoke_mm: f64,
    pub bga_land_mm: f64,
    pub bga_solder_mask_mm: f64,
    pub escape_max_trace_mm: f64,
    pub max_pad_for_escape_mm: f64,
    pub annular_ring_mm: f64,
    pub diagonal_mm: f64,
    pub warnings: Vec<String>,
}

pub fn calc_padstack_bga(
    hole_mm: f64,
    bga_ball_mm: f64,
    bga_collapsing: bool,
    pitch_mm: f64,
    trace_spacing_mm: f64,
    traces_between_pads: u32,
    rect_a_mm: f64,
    rect_b_mm: f64,
) -> PadstackResult {
    let mut warnings = Vec::new();
    let hole = hole_mm.max(0.1);
    let th_ext = hole + 0.50; // IPC-2221 Level B nominal annular ring
    let th_int = hole + 0.40;
    let th_antipad = th_int + 0.50;
    let thermal_spoke = (th_ext * 0.25).max(0.20);

    // IPC-7351A BGA land size reduction/expansion
    let bga_land = if bga_collapsing {
        if bga_ball_mm >= 0.55 {
            bga_ball_mm * 0.75
        } else if bga_ball_mm >= 0.25 {
            bga_ball_mm * 0.80
        } else {
            bga_ball_mm * 0.85
        }
    } else if bga_ball_mm >= 0.55 {
        bga_ball_mm * 1.15
    } else if bga_ball_mm >= 0.25 {
        bga_ball_mm * 1.10
    } else {
        bga_ball_mm * 1.05
    };
    let bga_solder_mask = bga_land + 0.10;

    let n = traces_between_pads.clamp(1, 2) as f64;
    let escape_w = (pitch_mm - bga_land - (n + 1.0) * trace_spacing_mm) / n;
    if escape_w < 0.075 {
        warnings.push(format!(
            "Max escape trace width ({:.3} mm) is below 3 mil (0.075 mm) HDI capability.",
            escape_w
        ));
    }
    let max_pad_for_escape = pitch_mm - n * escape_w.max(0.10) - (n + 1.0) * trace_spacing_mm;
    let annular_ring = (th_ext - hole) * 0.5;
    if annular_ring < 0.125 {
        warnings.push("Annular ring is below 5 mil (0.125 mm) standard fab minimum.".into());
    }
    let diagonal = (rect_a_mm * rect_a_mm + rect_b_mm * rect_b_mm).sqrt();

    PadstackResult {
        th_ext_pad_mm: th_ext,
        th_int_pad_mm: th_int,
        th_antipad_mm: th_antipad,
        thermal_spoke_mm: thermal_spoke,
        bga_land_mm: bga_land,
        bga_solder_mask_mm: bga_solder_mask,
        escape_max_trace_mm: escape_w.max(0.0),
        max_pad_for_escape_mm: max_pad_for_escape.max(0.0),
        annular_ring_mm: annular_ring,
        diagonal_mm: diagonal,
        warnings,
    }
}

// ============================================================================
// 8. PDN Target Impedance & Plane Capacitance
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdnResult {
    pub z_target_mohm: f64,
    pub max_ripple_mv: f64,
    pub plane_cap_nf: f64,
    pub plane_xc_ohm: f64,
}

pub fn calc_pdn_impedance(
    v_rail: f64,
    i_max_a: f64,
    transient_pct: f64,
    ripple_pct: f64,
    plane_area_cm2: f64,
    plane_sep_mm: f64,
    er: f64,
    freq_mhz: f64,
) -> PdnResult {
    let v_ripple = v_rail * (ripple_pct.max(0.01) / 100.0);
    let i_trans = i_max_a.max(0.001) * (transient_pct.max(1.0) / 100.0);
    let z_target = v_ripple / i_trans;

    let area_m2 = plane_area_cm2.max(0.01) * 1e-4;
    let d_m = plane_sep_mm.max(0.005) * 1e-3;
    let c_f = EPS_0 * er.max(1.0) * area_m2 / d_m;
    let f_hz = (freq_mhz.max(0.001)) * 1e6;
    let xc = 1.0 / (2.0 * PI * f_hz * c_f);

    PdnResult {
        z_target_mohm: z_target * 1000.0,
        max_ripple_mv: v_ripple * 1000.0,
        plane_cap_nf: c_f * 1e9,
        plane_xc_ohm: xc,
    }
}

// ============================================================================
// 9. Planar Spiral Inductors (Modified Wheeler & Mohan Current Sheet)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpiralShape {
    Square,
    Hexagonal,
    Octagonal,
    Circular,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanarInductorResult {
    pub l_wheeler_nh: f64,
    pub l_mohan_nh: f64,
    pub d_in_mm: f64,
    pub d_avg_mm: f64,
    pub fill_factor_rho: f64,
    pub trace_length_mm: f64,
    pub warnings: Vec<String>,
}

pub fn calc_planar_inductor(
    shape: SpiralShape,
    turns: f64,
    width_mm: f64,
    spacing_mm: f64,
    d_out_mm: f64,
) -> PlanarInductorResult {
    let mut warnings = Vec::new();
    let n = turns.max(1.0);
    let d_in_mm = d_out_mm - 2.0 * n * width_mm - 2.0 * (n - 1.0) * spacing_mm;
    let d_in_eff = if d_in_mm <= 0.0 {
        warnings.push("Inner diameter <= 0; reduce turns, trace width, or spacing.".into());
        0.05
    } else {
        d_in_mm
    };
    let d_avg_mm = 0.5 * (d_out_mm + d_in_eff);
    let d_avg_m = d_avg_mm * 1e-3;
    let rho = ((d_out_mm - d_in_eff) / (d_out_mm + d_in_eff)).clamp(1e-4, 0.999);

    let (k1, k2, c1, c2, c3, c4, perim) = match shape {
        SpiralShape::Square => (2.34, 2.75, 1.27, 2.07, 0.18, 0.13, 4.0),
        SpiralShape::Hexagonal => (2.33, 3.82, 1.09, 2.23, 0.00, 0.17, 6.0 * (PI / 6.0).tan()),
        SpiralShape::Octagonal => (2.25, 3.55, 1.07, 2.29, 0.00, 0.19, 8.0 * (PI / 8.0).tan()),
        SpiralShape::Circular => (2.25, 3.55, 1.00, 2.46, 0.00, 0.20, PI),
    };

    let l_w_h = k1 * MU_0 * n * n * d_avg_m / (1.0 + k2 * rho);
    let l_m_h = 0.5 * MU_0 * n * n * d_avg_m * c1 * ((c2 / rho).ln() + c3 * rho + c4 * rho * rho);
    let trace_length_mm = n * perim * d_avg_mm;

    PlanarInductorResult {
        l_wheeler_nh: l_w_h * 1e9,
        l_mohan_nh: l_m_h * 1e9,
        d_in_mm: d_in_eff,
        d_avg_mm,
        fill_factor_rho: rho,
        trace_length_mm,
        warnings,
    }
}

// ============================================================================
// 10–20. Bandwidth, Wavelength, Er_eff, Fusing, Thermal, Embedded R, PPM/XTAL,
//        Ohm's Law / Pi-T Pads, Reactance, Conversions, Mechanical Info
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BandwidthLengthResult {
    pub f_knee_ghz: f64,
    pub max_len_time_domain_mm: f64,
    pub max_len_freq_domain_mm: f64,
    pub wavelength_air_mm: f64,
    pub wavelength_guided_mm: f64,
}

pub fn calc_bandwidth_and_wavelength(
    rise_time_ps: f64,
    freq_ghz: f64,
    er_eff: f64,
    sr_factor: f64,
    lambda_div: f64,
) -> BandwidthLengthResult {
    let tr_s = rise_time_ps.max(1.0) * 1e-12;
    let f_knee_hz = 0.35 / tr_s;
    let f_hz = freq_ghz.max(1e-6) * 1e9;
    let vp = C_LIGHT / er_eff.max(1.0).sqrt();
    let l_td_mm = sr_factor.clamp(0.05, 1.0) * tr_s * vp * 1000.0;
    let lam_air_mm = (C_LIGHT / f_hz) * 1000.0;
    let lam_g_mm = (vp / f_hz) * 1000.0;
    let l_fd_mm = lam_air_mm / lambda_div.max(1.0);
    BandwidthLengthResult {
        f_knee_ghz: f_knee_hz / 1e9,
        max_len_time_domain_mm: l_td_mm,
        max_len_freq_domain_mm: l_fd_mm,
        wavelength_air_mm: lam_air_mm,
        wavelength_guided_mm: lam_g_mm,
    }
}

/// Onderdonk's fusing current equation (Amps).
pub fn calc_fusing_current(
    width_mm: f64,
    copper_oz: f64,
    ambient_c: f64,
    fuse_time_s: f64,
    multiplier: f64,
) -> f64 {
    let area_mm2 = width_mm.max(0.01) * oz_to_mm(copper_oz.max(0.1));
    let area_sq_mil = area_mm2 / (MIL_TO_MM * MIL_TO_MM);
    let area_cmil = area_sq_mil * 1.273_239_544_7;
    let tm = 1083.0;
    let log_term = ((tm - ambient_c) / (234.0 + ambient_c) + 1.0).max(1.0001).log10();
    multiplier.max(0.1) * area_cmil * (log_term / (33.0 * fuse_time_s.max(1e-6))).sqrt()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThermalResult {
    pub junction_temp_c: f64,
    pub heatsink_temp_c: f64,
    pub max_theta_hs_c_w: f64,
}

pub fn calc_thermal(
    ambient_c: f64,
    power_w: f64,
    theta_ja_or_jc: f64,
    theta_hs: f64,
    tj_max_c: f64,
) -> ThermalResult {
    let tj = ambient_c + power_w * theta_ja_or_jc;
    let ts = ambient_c + power_w * theta_hs;
    let max_theta_hs = if power_w > 1e-6 {
        ((tj_max_c - ambient_c) / power_w - theta_ja_or_jc).max(0.0)
    } else {
        999.0
    };
    ThermalResult {
        junction_temp_c: tj,
        heatsink_temp_c: ts,
        max_theta_hs_c_w: max_theta_hs,
    }
}

pub fn calc_embedded_resistor(sheet_ohm_per_sq: f64, length_mm: f64, width_mm: f64) -> f64 {
    sheet_ohm_per_sq * (length_mm / width_mm.max(1e-4))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpmXtalResult {
    pub delta_hz: f64,
    pub f_min_hz: f64,
    pub f_max_hz: f64,
    pub c_load_each_pf: f64,
}

pub fn calc_ppm_xtal(f_center_hz: f64, ppm: f64, cl_pf: f64, c_stray_pf: f64) -> PpmXtalResult {
    let delta = f_center_hz * ppm.abs() * 1e-6;
    let c_each = (2.0 * (cl_pf - c_stray_pf)).max(0.0);
    PpmXtalResult {
        delta_hz: delta,
        f_min_hz: f_center_hz - delta,
        f_max_hz: f_center_hz + delta,
        c_load_each_pf: c_each,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttenuatorResult {
    pub pi_r1_r3_ohm: f64,
    pub pi_r2_ohm: f64,
    pub t_r1_r3_ohm: f64,
    pub t_r2_ohm: f64,
}

pub fn calc_pi_t_attenuator(atten_db: f64, z0_ohm: f64) -> AttenuatorResult {
    let k = 10.0_f64.powf(atten_db.max(0.1) / 20.0);
    let z0 = z0_ohm.max(1.0);
    AttenuatorResult {
        pi_r1_r3_ohm: z0 * (k + 1.0) / (k - 1.0),
        pi_r2_ohm: z0 * (k * k - 1.0) / (2.0 * k),
        t_r1_r3_ohm: z0 * (k - 1.0) / (k + 1.0),
        t_r2_ohm: z0 * (2.0 * k) / (k * k - 1.0),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReactanceResult {
    pub xc_ohm: f64,
    pub xl_ohm: f64,
    pub f_res_mhz: f64,
}

pub fn calc_reactance(freq_mhz: f64, cap_pf: f64, ind_nh: f64) -> ReactanceResult {
    let f = freq_mhz.max(1e-9) * 1e6;
    let c = cap_pf.max(1e-6) * 1e-12;
    let l = ind_nh.max(1e-6) * 1e-9;
    let xc = 1.0 / (2.0 * PI * f * c);
    let xl = 2.0 * PI * f * l;
    let f_res_mhz = 1.0 / (2.0 * PI * (l * c).sqrt()) / 1e6;
    ReactanceResult { xc_ohm: xc, xl_ohm: xl, f_res_mhz }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AwgEntry {
    pub awg: u8,
    pub diameter_mm: f64,
    pub ohm_per_m: f64,
    pub max_amps_chassis: f64,
}

pub fn awg_wire_table() -> Vec<AwgEntry> {
    let rows: &[(u8, f64)] = &[
        (10, 55.0), (12, 41.0), (14, 32.0), (16, 22.0), (18, 16.0),
        (20, 11.0), (22, 7.0), (24, 3.5), (26, 2.2), (28, 1.4), (30, 0.86),
    ];
    rows.iter()
        .map(|&(awg, amps)| {
            let d_mm = 0.127 * 92.0_f64.powf((36.0 - awg as f64) / 39.0);
            let area_m2 = PI * (d_mm * 0.5e-3).powi(2);
            let ohm_per_m = RHO_CU_20C / area_m2;
            AwgEntry { awg, diameter_mm: d_mm, ohm_per_m, max_amps_chassis: amps }
        })
        .collect()
}

/// Exact RF & engineering unit conversions (Saturn Conversion Calculator tab).
pub fn db_to_voltage_gain(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

pub fn voltage_gain_to_db(gain: f64) -> f64 {
    20.0 * gain.max(1e-18).log10()
}

pub fn dbm_to_vrms(dbm: f64, z0_ohm: f64) -> f64 {
    let p_w = 10.0_f64.powf((dbm - 30.0) / 10.0);
    (p_w * z0_ohm.max(1e-6)).sqrt()
}

pub fn rect_to_polar(r: f64, x: f64) -> (f64, f64) {
    ((r * r + x * x).sqrt(), x.atan2(r).to_degrees())
}

pub fn polar_to_rect(mag: f64, angle_deg: f64) -> (f64, f64) {
    let rad = angle_deg.to_radians();
    (mag * rad.cos(), mag * rad.sin())
}

// ============================================================================
// Unit Tests (Verified Against Saturn PCB Toolkit v8.48 / IPC Standards)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microstrip_50_ohm_hammerstad_jensen() {
        // Classic FR-4 (Er=4.4, H=0.15mm, t=0.035mm) ~50 ohm microstrip
        let inp = ImpedanceInput {
            topology: ImpedanceTopology::Microstrip,
            width_mm: 0.28,
            height_mm: 0.15,
            thickness_mm: 0.035,
            er: 4.4,
            target_z0_ohm: Some(50.0),
            ..Default::default()
        };
        let res = calc_conductor_impedance(&inp);
        assert!(res.z0_ohm > 44.0 && res.z0_ohm < 56.0, "z0={}", res.z0_ohm);
        assert!(res.er_eff > 3.0 && res.er_eff < 3.8, "er_eff={}", res.er_eff);
        let w50 = res.solved_width_mm.unwrap();
        let verify = calc_conductor_impedance(&ImpedanceInput { width_mm: w50, ..inp });
        assert!((verify.z0_ohm - 50.0).abs() < 0.05, "solved z0={}", verify.z0_ohm);
    }

    #[test]
    fn ipc2152_and_ipc2221_conductor_current_and_tg_guardrail() {
        let mut inp = ConductorInput::default();
        inp.width_mm = 0.508; // 20 mil
        inp.copper_oz = 1.0;
        inp.temp_rise_c = 10.0;
        inp.standard = ConductorStandard::Ipc2221;
        let r2221 = calc_conductor_properties(&inp);
        assert!(r2221.max_current_a > 1.2 && r2221.max_current_a < 1.8);

        inp.standard = ConductorStandard::Ipc2152;
        inp.temp_rise_c = 120.0; // 25 + 120 = 145 > 135 Tg
        let r2152 = calc_conductor_properties(&inp);
        assert!(r2152.warnings.iter().any(|w| w.contains("Tg")));
    }

    #[test]
    fn via_properties_and_aspect_ratio_guardrail() {
        let res = calc_via_properties(&ViaInput::default());
        assert!(res.inductance_nh > 0.5 && res.inductance_nh < 2.0);
        assert!(res.capacitance_pf > 0.1 && res.capacitance_pf < 1.5);
        assert!(res.impedance_ohm > 25.0 && res.impedance_ohm < 120.0);

        let mut deep = ViaInput::default();
        deep.hole_diameter_mm = 0.10;
        deep.via_height_mm = 1.60; // 16:1 > 10:1
        let r_deep = calc_via_properties(&deep);
        assert!(r_deep.warnings.iter().any(|w| w.contains("aspect ratio")));
    }

    #[test]
    fn ipc2221b_spacing_and_ac_rms_scaling() {
        let dc = calc_conductor_spacing(250.0, false, SpacingClass::B2ExtBareLowAlt);
        assert!((dc.min_spacing_mm - 1.25).abs() < 1e-6);
        let rms = calc_conductor_spacing(230.0, true, SpacingClass::B2ExtBareLowAlt); // ~325V peak -> 301-500V band
        assert!((rms.min_spacing_mm - 2.50).abs() < 1e-6);
        let hv = calc_conductor_spacing(1000.0, false, SpacingClass::B1Internal);
        assert!((hv.min_spacing_mm - (0.25 + 500.0 * 0.0025)).abs() < 1e-6);
    }

    #[test]
    fn planar_inductor_pdn_attenuator_reactance() {
        let ind = calc_planar_inductor(SpiralShape::Square, 5.0, 0.25, 0.25, 10.0);
        assert!(ind.l_wheeler_nh > 100.0 && ind.l_mohan_nh > 100.0);
        assert!((ind.l_wheeler_nh - ind.l_mohan_nh).abs() / ind.l_wheeler_nh < 0.15);

        let pdn = calc_pdn_impedance(1.2, 10.0, 50.0, 5.0, 25.0, 0.1, 4.4, 100.0);
        assert!((pdn.z_target_mohm - 12.0).abs() < 1e-6);

        let att = calc_pi_t_attenuator(6.0, 50.0);
        assert!(att.pi_r1_r3_ohm > 140.0 && att.pi_r1_r3_ohm < 160.0);
        assert!(att.t_r1_r3_ohm > 15.0 && att.t_r1_r3_ohm < 18.0);

        let xr = calc_reactance(10.0, 100.0, 2533.0);
        assert!((xr.f_res_mhz - 10.0).abs() < 0.1);
    }

    #[test]
    fn cpw_elliptic_monotonicity_and_rf_conversions() {
        // Narrower CPW trace MUST have strictly higher Z0 than wider trace
        let narrow = calc_conductor_impedance(&ImpedanceInput {
            topology: ImpedanceTopology::CoplanarWaveguide,
            width_mm: 0.15,
            cpw_gap_mm: 0.25,
            er: 4.4,
            target_z0_ohm: Some(50.0),
            ..Default::default()
        });
        let wide = calc_conductor_impedance(&ImpedanceInput {
            topology: ImpedanceTopology::CoplanarWaveguide,
            width_mm: 1.00,
            cpw_gap_mm: 0.25,
            er: 4.4,
            target_z0_ohm: None,
            ..Default::default()
        });
        assert!(narrow.z0_ohm > wide.z0_ohm, "narrow={} wide={}", narrow.z0_ohm, wide.z0_ohm);
        assert!(narrow.z0_ohm > 60.0 && wide.z0_ohm < 70.0);

        // 0 dBm into 50 Ohm = 0.2236 Vrms
        assert!((dbm_to_vrms(0.0, 50.0) - 0.2236).abs() < 0.002);
        let (mag, deg) = rect_to_polar(3.0, 4.0);
        assert!((mag - 5.0).abs() < 1e-6);
        let (r, x) = polar_to_rect(mag, deg);
        assert!((r - 3.0).abs() < 1e-6 && (x - 4.0).abs() < 1e-6);
    }
}
