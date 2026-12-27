pub mod ihex;
pub mod mcu;
pub mod mcu_multi;
pub mod registers;
pub mod spice_parser;

use crate::mcu::McuCore;
use crate::mcu_multi::MultiMcu;
use brodus_core::{parse_eng_value, ComponentKind, Project};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use thiserror::Error;

const GMIN: f64 = 1e-12;
const VT: f64 = 0.02585; // Thermal voltage at 300 K
const DIODE_IS: f64 = 1e-14;

#[derive(Debug, Error)]
pub enum SimError {
    #[error("Circuit has no Ground (GND) reference node")]
    NoGround,
    #[error("Matrix is singular or circuit is floating")]
    SingularMatrix,
    #[error("Nonlinear Newton-Raphson solver did not converge after {iterations} iterations (residual {residual:.2e})")]
    NonConvergence { iterations: usize, residual: f64 },
    #[error("Invalid component value on {0}: {1}")]
    InvalidValue(String, String),
    #[error("Invalid simulation parameter: {0}")]
    InvalidParam(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DcResult {
    pub node_voltages: BTreeMap<String, f64>,
    pub iterations: usize,
    pub residual: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransientResult {
    pub time: Vec<f64>,
    pub traces: BTreeMap<String, Vec<f64>>,
}

impl TransientResult {
    pub fn to_csv(&self) -> String {
        let keys: Vec<&String> = self.traces.keys().collect();
        let mut out = String::from("time_s");
        for k in &keys {
            out.push(',');
            out.push_str(k);
        }
        out.push('\n');
        for (i, &t) in self.time.iter().enumerate() {
            out.push_str(&format!("{t:.9e}"));
            for k in &keys {
                let v = self.traces[*k].get(i).copied().unwrap_or(0.0);
                out.push_str(&format!(",{v:.6}"));
            }
            out.push('\n');
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcPoint {
    pub freq_hz: f64,
    pub mag_db: f64,
    pub phase_deg: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcResult {
    pub frequencies: Vec<f64>,
    pub traces: BTreeMap<String, Vec<AcPoint>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DcSweepPoint {
    pub value: String,
    pub numeric_value: f64,
    pub node_voltages: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DcSweepResult {
    pub component_id: String,
    pub points: Vec<DcSweepPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MixedSignalResult {
    pub time: Vec<f64>,
    pub traces: BTreeMap<String, Vec<f64>>,
    pub uart_output: String,
    pub port_b_history: Vec<u8>,
    pub pin_b_history: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
enum GateOp {
    And,
    Or,
    Nand,
    Nor,
    Xor,
    Not,
}

#[derive(Debug, Clone)]
enum CompiledElem {
    Resistor { n1: usize, n2: usize, r: f64 },
    Capacitor { n1: usize, n2: usize, c: f64 },
    Inductor { n1: usize, n2: usize, l: f64, branch: usize },
    Diode { n1: usize, n2: usize, is: f64, n_ideality: f64, led_id: Option<String> },
    Switch { id: String, n1: usize, n2: usize, pressed: bool },
    BjtNpn { col: usize, base: usize, emit: usize, is: f64, bf: f64, br: f64 },
    Mosfet { drain: usize, gate: usize, source: usize, kp: f64, vth: f64, lambda: f64, is_pmos: bool },
    OpAmp { inp: usize, inn: usize, out: usize, gain: f64, vrail: f64, rout: f64 },
    LogicGate { in1: usize, in2: usize, out: usize, op: GateOp, vdd: f64 },
    McuPin { node: usize, bit: u8 },
    VoltageDc { n1: usize, n2: usize, v: f64, ac_mag: Option<f64>, branch: usize },
    VoltagePulse { n1: usize, n2: usize, v_hi: f64, ac_mag: Option<f64>, branch: usize },
    VoltageSine { n1: usize, n2: usize, amp: f64, freq: f64, ac_mag: Option<f64>, branch: usize },
    CurrentDc { n1: usize, n2: usize, i: f64 },
}

struct CompiledCircuit {
    node_names: Vec<String>,
    num_nodes: usize,
    num_branches: usize,
    elems: Vec<CompiledElem>,
    has_explicit_ac: bool,
}

fn compile(project: &Project) -> Result<CompiledCircuit, SimError> {
    let netlist = project.build_netlist();
    if !netlist.net_to_pins.contains_key("GND") {
        return Err(SimError::NoGround);
    }

    let mut node_names = vec!["GND".to_string()];
    let mut name_to_idx: BTreeMap<String, usize> = BTreeMap::new();
    name_to_idx.insert("GND".to_string(), 0);
    for net in netlist.net_to_pins.keys() {
        if net != "GND" {
            let idx = node_names.len();
            node_names.push(net.clone());
            name_to_idx.insert(net.clone(), idx);
        }
    }
    let num_nodes = node_names.len() - 1;

    let pin_node = |id: &str, pin: usize| -> usize {
        netlist
            .pin_to_net
            .get(&format!("{id}:{pin}"))
            .and_then(|n| name_to_idx.get(n))
            .copied()
            .unwrap_or(0)
    };

    let mut elems = Vec::new();
    let mut num_branches = 0usize;
    let mut has_explicit_ac = false;

    for c in &project.components {
        if c.dnp {
            continue;
        }
        let n1 = pin_node(&c.id, 1);
        let n2 = pin_node(&c.id, 2);
        let ac_mag = c
            .parameters
            .get("ac_mag")
            .and_then(|s| parse_eng_value(s).ok());
        if ac_mag.is_some() {
            has_explicit_ac = true;
        }

        match c.kind {
            ComponentKind::Resistor => {
                let r = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                elems.push(CompiledElem::Resistor { n1, n2, r: r.max(1e-9) });
            }
            ComponentKind::Capacitor => {
                let cap = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                elems.push(CompiledElem::Capacitor { n1, n2, c: cap.max(1e-18) });
            }
            ComponentKind::Inductor => {
                let ind = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                let branch = num_nodes + num_branches;
                num_branches += 1;
                elems.push(CompiledElem::Inductor { n1, n2, l: ind.max(1e-15), branch });
            }
            ComponentKind::Diode => {
                elems.push(CompiledElem::Diode {
                    n1,
                    n2,
                    is: DIODE_IS,
                    n_ideality: 1.0,
                    led_id: None,
                });
            }
            ComponentKind::Led => {
                // LED forward-drop model (~1.8V at 15mA with n_ideality=2.2, is=1e-17)
                elems.push(CompiledElem::Diode {
                    n1,
                    n2,
                    is: 1e-16,
                    n_ideality: 2.2,
                    led_id: Some(c.id.clone()),
                });
            }
            ComponentKind::PushButton => {
                let pressed = c
                    .parameters
                    .get("pressed")
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                elems.push(CompiledElem::Switch {
                    id: c.id.clone(),
                    n1,
                    n2,
                    pressed,
                });
            }
            ComponentKind::BjtNpn => {
                let n3 = pin_node(&c.id, 3);
                let bf = c
                    .parameters
                    .get("bf")
                    .and_then(|s| parse_eng_value(s).ok())
                    .unwrap_or(100.0);
                elems.push(CompiledElem::BjtNpn {
                    col: n1,
                    base: n2,
                    emit: n3,
                    is: 1e-14,
                    bf,
                    br: 1.0,
                });
            }
            ComponentKind::MosfetN | ComponentKind::MosfetP => {
                let n3 = pin_node(&c.id, 3);
                let is_pmos = matches!(c.kind, ComponentKind::MosfetP);
                let kp_base = c
                    .parameters
                    .get("kp")
                    .and_then(|s| parse_eng_value(s).ok())
                    .unwrap_or(if is_pmos { 1e-3 } else { 2e-3 });
                let w = c.parameters.get("w").and_then(|s| parse_eng_value(s).ok()).unwrap_or(1.0);
                let l = c.parameters.get("l").and_then(|s| parse_eng_value(s).ok()).unwrap_or(1.0).max(1e-9);
                let vth = c
                    .parameters
                    .get("vto")
                    .or_else(|| c.parameters.get("vth"))
                    .and_then(|s| parse_eng_value(s).ok())
                    .map(f64::abs)
                    .unwrap_or(1.5);
                let lambda = c
                    .parameters
                    .get("lambda")
                    .and_then(|s| parse_eng_value(s).ok())
                    .unwrap_or(0.01);
                elems.push(CompiledElem::Mosfet {
                    drain: n1,
                    gate: n2,
                    source: n3,
                    kp: kp_base * (w / l),
                    vth,
                    lambda,
                    is_pmos,
                });
            }
            ComponentKind::OpAmp => {
                let n3 = pin_node(&c.id, 3);
                let vrail = c
                    .parameters
                    .get("vrail")
                    .and_then(|s| parse_eng_value(s).ok())
                    .unwrap_or(15.0);
                elems.push(CompiledElem::OpAmp {
                    inp: n1,
                    inn: n2,
                    out: n3,
                    gain: 1e5,
                    vrail,
                    rout: 75.0,
                });
            }
            ComponentKind::LogicGate => {
                let n3 = pin_node(&c.id, 3);
                let gstr = c
                    .parameters
                    .get("gate_type")
                    .map(String::as_str)
                    .unwrap_or(c.value.as_str())
                    .to_ascii_uppercase();
                let op = match gstr.as_str() {
                    "OR" => GateOp::Or,
                    "NAND" => GateOp::Nand,
                    "NOR" => GateOp::Nor,
                    "XOR" => GateOp::Xor,
                    "NOT" | "INV" => GateOp::Not,
                    _ => GateOp::And,
                };
                elems.push(CompiledElem::LogicGate {
                    in1: n1,
                    in2: n2,
                    out: n3,
                    op,
                    vdd: 5.0,
                });
            }
            ComponentKind::Mcu => {
                for p in 1..=8usize {
                    let node = pin_node(&c.id, p);
                    if node > 0 {
                        elems.push(CompiledElem::McuPin {
                            node,
                            bit: (p - 1) as u8,
                        });
                    }
                }
            }
            ComponentKind::DcVoltage => {
                let v = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                let branch = num_nodes + num_branches;
                num_branches += 1;
                elems.push(CompiledElem::VoltageDc { n1, n2, v, ac_mag, branch });
            }
            ComponentKind::PulseVoltage => {
                let v_hi = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                let branch = num_nodes + num_branches;
                num_branches += 1;
                elems.push(CompiledElem::VoltagePulse { n1, n2, v_hi, ac_mag, branch });
            }
            ComponentKind::SineVoltage => {
                let amp = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                let freq = c
                    .parameters
                    .get("freq")
                    .and_then(|s| parse_eng_value(s).ok())
                    .unwrap_or(1000.0);
                let branch = num_nodes + num_branches;
                num_branches += 1;
                elems.push(CompiledElem::VoltageSine { n1, n2, amp, freq, ac_mag, branch });
            }
            ComponentKind::DcCurrent => {
                let i = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                elems.push(CompiledElem::CurrentDc { n1, n2, i });
            }
            _ => {}
        }
    }

    Ok(CompiledCircuit {
        node_names,
        num_nodes,
        num_branches,
        elems,
        has_explicit_ac,
    })
}

fn solve_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Result<Vec<f64>, SimError> {
    let n = b.len();
    for i in 0..n {
        let mut pivot = i;
        let mut max_val = a[i][i].abs();
        for r in (i + 1)..n {
            let v = a[r][i].abs();
            if v > max_val {
                max_val = v;
                pivot = r;
            }
        }
        if max_val < 1e-18 {
            return Err(SimError::SingularMatrix);
        }
        if pivot != i {
            a.swap(i, pivot);
            b.swap(i, pivot);
        }
        let diag = a[i][i];
        for r in (i + 1)..n {
            let factor = a[r][i] / diag;
            if factor.abs() < 1e-30 {
                continue;
            }
            for c in i..n {
                a[r][c] -= factor * a[i][c];
            }
            b[r] -= factor * b[i];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for c in (i + 1)..n {
            sum -= a[i][c] * x[c];
        }
        x[i] = sum / a[i][i];
    }
    Ok(x)
}

#[derive(Debug, Clone, Copy)]
struct C64(f64, f64);

impl C64 {
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1)
    }
    fn sub(self, o: Self) -> Self {
        Self(self.0 - o.0, self.1 - o.1)
    }
    fn mul(self, o: Self) -> Self {
        Self(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
    fn div(self, o: Self) -> Self {
        let d = o.0 * o.0 + o.1 * o.1;
        Self(
            (self.0 * o.0 + self.1 * o.1) / d,
            (self.1 * o.0 - self.0 * o.1) / d,
        )
    }
    fn abs(self) -> f64 {
        self.0.hypot(self.1)
    }
    fn arg_deg(self) -> f64 {
        self.1.atan2(self.0).to_degrees()
    }
}

fn solve_complex_linear(mut a: Vec<Vec<C64>>, mut b: Vec<C64>) -> Result<Vec<C64>, SimError> {
    let n = b.len();
    for i in 0..n {
        let mut pivot = i;
        let mut max_val = a[i][i].abs();
        for r in (i + 1)..n {
            let v = a[r][i].abs();
            if v > max_val {
                max_val = v;
                pivot = r;
            }
        }
        if max_val < 1e-18 {
            return Err(SimError::SingularMatrix);
        }
        if pivot != i {
            a.swap(i, pivot);
            b.swap(i, pivot);
        }
        let diag = a[i][i];
        for r in (i + 1)..n {
            let factor = a[r][i].div(diag);
            if factor.abs() < 1e-30 {
                continue;
            }
            for c in i..n {
                a[r][c] = a[r][c].sub(factor.mul(a[i][c]));
            }
            b[r] = b[r].sub(factor.mul(b[i]));
        }
    }
    let mut x = vec![C64(0.0, 0.0); n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for c in (i + 1)..n {
            sum = sum.sub(a[i][c].mul(x[c]));
        }
        x[i] = sum.div(a[i][i]);
    }
    Ok(x)
}

fn pulse_voltage(v_hi: f64, t: f64) -> f64 {
    let delay = 100e-6;
    let tr = 1e-6;
    let tf = 1e-6;
    let pw = 450e-6;
    let period = 1e-3;
    if t < delay {
        return 0.0;
    }
    let tau = (t - delay).rem_euclid(period);
    if tau < tr {
        v_hi * (tau / tr)
    } else if tau < tr + pw {
        v_hi
    } else if tau < tr + pw + tf {
        v_hi * (1.0 - (tau - tr - pw) / tf)
    } else {
        0.0
    }
}

/// Smooth exponential junction model with C1 linear continuation above v_crit (prevents overflow & kinks).
fn junction_iv(v: f64, is: f64, nvt: f64) -> (f64, f64) {
    let v_crit = (0.85 * (nvt / VT)).max(0.85);
    if v <= v_crit {
        let e = (v.max(-5.0) / nvt).exp();
        let i = is * (e - 1.0);
        let g = (is / nvt) * e + GMIN;
        (i, g)
    } else {
        let e = (v_crit / nvt).exp();
        let i_c = is * (e - 1.0);
        let g_c = (is / nvt) * e + GMIN;
        (i_c + g_c * (v - v_crit), g_c)
    }
}

fn stamp_g(a: &mut [Vec<f64>], n1: usize, n2: usize, g: f64) {
    if n1 > 0 {
        a[n1 - 1][n1 - 1] += g;
    }
    if n2 > 0 {
        a[n2 - 1][n2 - 1] += g;
    }
    if n1 > 0 && n2 > 0 {
        a[n1 - 1][n2 - 1] -= g;
        a[n2 - 1][n1 - 1] -= g;
    }
}

fn stamp_vccs(a: &mut [Vec<f64>], out_p: usize, out_m: usize, ctrl_p: usize, ctrl_m: usize, gm: f64) {
    if out_p > 0 && ctrl_p > 0 {
        a[out_p - 1][ctrl_p - 1] += gm;
    }
    if out_p > 0 && ctrl_m > 0 {
        a[out_p - 1][ctrl_m - 1] -= gm;
    }
    if out_m > 0 && ctrl_p > 0 {
        a[out_m - 1][ctrl_p - 1] -= gm;
    }
    if out_m > 0 && ctrl_m > 0 {
        a[out_m - 1][ctrl_m - 1] += gm;
    }
}

fn stamp_i(b: &mut [f64], n1: usize, n2: usize, i_val: f64) {
    if n1 > 0 {
        b[n1 - 1] -= i_val;
    }
    if n2 > 0 {
        b[n2 - 1] += i_val;
    }
}

fn stamp_v(a: &mut [Vec<f64>], b: &mut [f64], n1: usize, n2: usize, branch: usize, v: f64) {
    if n1 > 0 {
        a[n1 - 1][branch] += 1.0;
        a[branch][n1 - 1] += 1.0;
    }
    if n2 > 0 {
        a[n2 - 1][branch] -= 1.0;
        a[branch][n2 - 1] -= 1.0;
    }
    b[branch] += v;
}

fn node_v(x: &[f64], node: usize) -> f64 {
    if node == 0 {
        0.0
    } else {
        x[node - 1]
    }
}

fn solve_operating_step(
    circuit: &CompiledCircuit,
    prev_x: &[f64],
    dt: Option<f64>,
    time: f64,
    pin_driver: Option<&dyn Fn(u8) -> (f64, f64)>,
) -> Result<(Vec<f64>, usize, f64), SimError> {
    let dim = circuit.num_nodes + circuit.num_branches;
    let mut x = prev_x.to_vec();
    if x.len() != dim {
        x = vec![0.0; dim];
    }

    let max_iter = 120usize;
    let mut last_diff = f64::INFINITY;

    for iter in 1..=max_iter {
        let mut a = vec![vec![0.0; dim]; dim];
        let mut b = vec![0.0; dim];

        for i in 0..circuit.num_nodes {
            a[i][i] += GMIN;
        }

        for elem in &circuit.elems {
            match elem {
                &CompiledElem::Resistor { n1, n2, r } => {
                    stamp_g(&mut a, n1, n2, 1.0 / r);
                }
                &CompiledElem::Capacitor { n1, n2, c } => {
                    if let Some(step) = dt {
                        let geq = c / step;
                        let v_prev = node_v(prev_x, n1) - node_v(prev_x, n2);
                        stamp_g(&mut a, n1, n2, geq);
                        stamp_i(&mut b, n1, n2, -geq * v_prev);
                    }
                }
                &CompiledElem::Inductor { n1, n2, l, branch } => {
                    if let Some(step) = dt {
                        let req = l / step;
                        let i_prev = prev_x.get(branch).copied().unwrap_or(0.0);
                        if n1 > 0 {
                            a[n1 - 1][branch] += 1.0;
                            a[branch][n1 - 1] += 1.0;
                        }
                        if n2 > 0 {
                            a[n2 - 1][branch] -= 1.0;
                            a[branch][n2 - 1] -= 1.0;
                        }
                        a[branch][branch] -= req;
                        b[branch] -= req * i_prev;
                    } else {
                        stamp_v(&mut a, &mut b, n1, n2, branch, 0.0);
                    }
                }
                &CompiledElem::Diode {
                    n1,
                    n2,
                    is,
                    n_ideality,
                    ..
                } => {
                    let vd = node_v(&x, n1) - node_v(&x, n2);
                    let (id, gd) = junction_iv(vd, is, n_ideality * VT);
                    let ieq = id - gd * vd;
                    stamp_g(&mut a, n1, n2, gd);
                    stamp_i(&mut b, n1, n2, ieq);
                }
                CompiledElem::Switch { n1, n2, pressed, .. } => {
                    let (n1, n2, pressed) = (*n1, *n2, *pressed);
                    let r = if pressed { 1.0 } else { 1e7 };
                    stamp_g(&mut a, n1, n2, 1.0 / r);
                }
                &CompiledElem::BjtNpn {
                    col,
                    base,
                    emit,
                    is,
                    bf,
                    br,
                } => {
                    let vbe = node_v(&x, base) - node_v(&x, emit);
                    let vbc = node_v(&x, base) - node_v(&x, col);
                    let (i_f, g_f) = junction_iv(vbe, is, VT);
                    let (i_r, g_r) = junction_iv(vbc, is, VT);

                    let ic = i_f - i_r * (1.0 + 1.0 / br);
                    let ib = i_f / bf + i_r / br;
                    let ie = -ic - ib;

                    let d_ic_vbe = g_f;
                    let d_ic_vbc = -g_r * (1.0 + 1.0 / br);
                    let d_ib_vbe = g_f / bf;
                    let d_ib_vbc = g_r / br;

                    let ic_eq = ic - d_ic_vbe * vbe - d_ic_vbc * vbc;
                    let ib_eq = ib - d_ib_vbe * vbe - d_ib_vbc * vbc;
                    let ie_eq = ie - (-d_ic_vbe - d_ib_vbe) * vbe - (-d_ic_vbc - d_ib_vbc) * vbc;

                    // Collector current row (entering col -> positive in KCL)
                    stamp_vccs(&mut a, col, 0, base, emit, d_ic_vbe);
                    stamp_vccs(&mut a, col, 0, base, col, d_ic_vbc);
                    if col > 0 {
                        b[col - 1] -= ic_eq;
                    }
                    // Base current row
                    stamp_vccs(&mut a, base, 0, base, emit, d_ib_vbe);
                    stamp_vccs(&mut a, base, 0, base, col, d_ib_vbc);
                    if base > 0 {
                        b[base - 1] -= ib_eq;
                    }
                    // Emitter current row
                    stamp_vccs(&mut a, emit, 0, base, emit, -d_ic_vbe - d_ib_vbe);
                    stamp_vccs(&mut a, emit, 0, base, col, -d_ic_vbc - d_ib_vbc);
                    if emit > 0 {
                        b[emit - 1] -= ie_eq;
                    }
                }
                &CompiledElem::Mosfet {
                    drain,
                    gate,
                    source,
                    kp,
                    vth,
                    lambda,
                    is_pmos,
                } => {
                    let s = if is_pmos { -1.0 } else { 1.0 };
                    let raw_vgs = s * (node_v(&x, gate) - node_v(&x, source));
                    let raw_vds = s * (node_v(&x, drain) - node_v(&x, source));
                    let (d_eff, s_eff, vgs, vds, rev) = if raw_vds < 0.0 {
                        (source, drain, raw_vgs - raw_vds, -raw_vds, -1.0)
                    } else {
                        (drain, source, raw_vgs, raw_vds, 1.0)
                    };
                    let vov = vgs - vth;
                    let (id_p, gm, gds) = if vov <= 0.0 {
                        (GMIN * vds, 0.0, GMIN)
                    } else if vds < vov {
                        let quad = vov * vds - 0.5 * vds * vds;
                        let clm = 1.0 + lambda * vds;
                        let id_p = kp * quad * clm + GMIN * vds;
                        let gm = kp * vds * clm;
                        let gds = kp * (vov - vds) * clm + kp * lambda * quad + GMIN;
                        (id_p, gm, gds)
                    } else {
                        let clm = 1.0 + lambda * vds;
                        let id_p = 0.5 * kp * vov * vov * clm + GMIN * vds;
                        let gm = kp * vov * clm;
                        let gds = 0.5 * kp * vov * vov * lambda + GMIN;
                        (id_p, gm, gds)
                    };
                    let _ = rev;
                    let ieq_p = id_p - gm * vgs - gds * vds;
                    // For PMOS (s=-1), Id enters source (leaves drain with -id_p), signs cancel in G and flip in b
                    stamp_g(&mut a, d_eff, s_eff, gds);
                    stamp_vccs(&mut a, d_eff, s_eff, gate, s_eff, gm);
                    stamp_i(&mut b, d_eff, s_eff, s * ieq_p);
                }
                &CompiledElem::OpAmp {
                    inp,
                    inn,
                    out,
                    gain,
                    vrail,
                    rout,
                } => {
                    let vdiff = node_v(&x, inp) - node_v(&x, inn);
                    let arg = (gain * vdiff / vrail).clamp(-20.0, 20.0);
                    let th = arg.tanh();
                    let v_target = vrail * th;
                    let sech2 = 1.0 - th * th;
                    let g_eff = gain * sech2;
                    let g_o = 1.0 / rout;
                    // Out current leaving node: g_o * (v_out - (v_target + g_eff * (vdiff_new - vdiff)))
                    stamp_g(&mut a, out, 0, g_o);
                    stamp_vccs(&mut a, out, 0, inp, inn, -g_o * g_eff);
                    if out > 0 {
                        b[out - 1] += g_o * (v_target - g_eff * vdiff);
                    }
                }
                &CompiledElem::LogicGate {
                    in1,
                    in2,
                    out,
                    op,
                    vdd,
                } => {
                    let a_hi = node_v(&x, in1) >= 0.5 * vdd;
                    let b_hi = node_v(&x, in2) >= 0.5 * vdd;
                    let y = match op {
                        GateOp::And => a_hi && b_hi,
                        GateOp::Or => a_hi || b_hi,
                        GateOp::Nand => !(a_hi && b_hi),
                        GateOp::Nor => !(a_hi || b_hi),
                        GateOp::Xor => a_hi ^ b_hi,
                        GateOp::Not => !a_hi,
                    };
                    let v_out = if y { vdd } else { 0.0 };
                    let g_o = 1.0 / 25.0;
                    stamp_g(&mut a, in1, 0, 1e-7);
                    stamp_g(&mut a, in2, 0, 1e-7);
                    stamp_g(&mut a, out, 0, g_o);
                    if out > 0 {
                        b[out - 1] += g_o * v_out;
                    }
                }
                &CompiledElem::McuPin { node, bit } => {
                    let (v_th, g_drv) = pin_driver
                        .map(|f| f(bit))
                        .unwrap_or((0.0, 1e-7));
                    stamp_g(&mut a, node, 0, g_drv);
                    if node > 0 {
                        b[node - 1] += g_drv * v_th;
                    }
                }
                &CompiledElem::VoltageDc { n1, n2, v, branch, .. } => {
                    stamp_v(&mut a, &mut b, n1, n2, branch, v);
                }
                &CompiledElem::VoltagePulse {
                    n1,
                    n2,
                    v_hi,
                    branch,
                    ..
                } => {
                    let v = if dt.is_some() {
                        pulse_voltage(v_hi, time)
                    } else {
                        0.0
                    };
                    stamp_v(&mut a, &mut b, n1, n2, branch, v);
                }
                &CompiledElem::VoltageSine {
                    n1,
                    n2,
                    amp,
                    freq,
                    branch,
                    ..
                } => {
                    let v = if dt.is_some() {
                        amp * (2.0 * PI * freq * time).sin()
                    } else {
                        0.0
                    };
                    stamp_v(&mut a, &mut b, n1, n2, branch, v);
                }
                &CompiledElem::CurrentDc { n1, n2, i } => {
                    stamp_i(&mut b, n1, n2, i);
                }
            }
        }

        let next_x = solve_linear(a, b)?;
        let mut max_v_delta = 0.0f64;
        let mut max_diff = 0.0f64;
        for i in 0..dim {
            let d = (next_x[i] - x[i]).abs();
            max_diff = max_diff.max(d);
            if i < circuit.num_nodes {
                max_v_delta = max_v_delta.max(d);
            }
        }
        // Uniform Newton vector damping preserves exact descent direction
        let alpha = if max_v_delta > 0.75 {
            0.75 / max_v_delta
        } else {
            1.0
        };
        for i in 0..dim {
            x[i] += alpha * (next_x[i] - x[i]);
        }
        last_diff = max_diff;
        if max_diff < 1e-7 {
            return Ok((x, iter, max_diff));
        }
    }

    Err(SimError::NonConvergence {
        iterations: max_iter,
        residual: last_diff,
    })
}

/// Runs nonlinear DC operating-point analysis.
pub fn simulate_dc(project: &Project) -> Result<DcResult, SimError> {
    let circuit = compile(project)?;
    let init = vec![0.0; circuit.num_nodes + circuit.num_branches];
    let (x, iterations, residual) = solve_operating_step(&circuit, &init, None, 0.0, None)?;
    let mut node_voltages = BTreeMap::new();
    for i in 1..=circuit.num_nodes {
        node_voltages.insert(circuit.node_names[i].clone(), x[i - 1]);
    }
    Ok(DcResult {
        node_voltages,
        iterations,
        residual,
    })
}

/// Runs DC parameter sweep over a target component value list.
pub fn simulate_dc_sweep(
    project: &Project,
    component_id: &str,
    values: &[String],
) -> Result<DcSweepResult, SimError> {
    if values.is_empty() {
        return Err(SimError::InvalidParam("Sweep values cannot be empty".into()));
    }
    let mut points = Vec::with_capacity(values.len());
    for val in values {
        let num = parse_eng_value(val)
            .map_err(|e| SimError::InvalidValue(component_id.into(), e.to_string()))?;
        let mut cloned = project.clone();
        let comp = cloned
            .components
            .iter_mut()
            .find(|c| c.id == component_id)
            .ok_or_else(|| SimError::InvalidParam(format!("Component '{component_id}' not found")))?;
        comp.value = val.clone();
        let dc = simulate_dc(&cloned)?;
        points.push(DcSweepPoint {
            value: val.clone(),
            numeric_value: num,
            node_voltages: dc.node_voltages,
        });
    }
    Ok(DcSweepResult {
        component_id: component_id.to_string(),
        points,
    })
}

/// Runs nonlinear Backward-Euler transient analysis (initialized from DC operating point).
pub fn simulate_transient(
    project: &Project,
    step_s: f64,
    duration_s: f64,
) -> Result<TransientResult, SimError> {
    if !step_s.is_finite() || step_s <= 0.0 || !duration_s.is_finite() || duration_s <= 0.0 {
        return Err(SimError::InvalidParam(
            "step_s and duration_s must be positive finite numbers".into(),
        ));
    }
    let circuit = compile(project)?;
    let steps = ((duration_s / step_s).ceil() as usize).clamp(1, 20_000);
    let mut time = Vec::with_capacity(steps + 1);
    let mut traces: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for i in 1..=circuit.num_nodes {
        traces.insert(circuit.node_names[i].clone(), Vec::with_capacity(steps + 1));
    }

    let init = vec![0.0; circuit.num_nodes + circuit.num_branches];
    let mut state = solve_operating_step(&circuit, &init, None, 0.0, None)
        .map(|(x, _, _)| x)
        .unwrap_or(init);

    for s in 0..=steps {
        let t = s as f64 * step_s;
        let (next_state, _, _) = solve_operating_step(&circuit, &state, Some(step_s), t, None)?;
        state = next_state;
        time.push(t);
        for i in 1..=circuit.num_nodes {
            traces
                .get_mut(&circuit.node_names[i])
                .unwrap()
                .push(state[i - 1]);
        }
    }

    Ok(TransientResult { time, traces })
}

/// Runs mixed-signal co-simulation coupling AVR8 McuCore GPIO Norton drivers + Schmitt triggers
/// with Backward-Euler analog SPICE transient solving.
pub fn simulate_mixed_signal(
    project: &Project,
    mcu: &mut McuCore,
    step_s: f64,
    duration_s: f64,
) -> Result<MixedSignalResult, SimError> {
    if !step_s.is_finite() || step_s <= 0.0 || !duration_s.is_finite() || duration_s <= 0.0 {
        return Err(SimError::InvalidParam(
            "step_s and duration_s must be positive finite numbers".into(),
        ));
    }
    let circuit = compile(project)?;
    let steps = ((duration_s / step_s).ceil() as usize).clamp(1, 20_000);
    let mut time = Vec::with_capacity(steps + 1);
    let mut traces: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for i in 1..=circuit.num_nodes {
        traces.insert(circuit.node_names[i].clone(), Vec::with_capacity(steps + 1));
    }
    let mut port_b_history = Vec::with_capacity(steps + 1);
    let mut pin_b_history = Vec::with_capacity(steps + 1);

    let mut state = vec![0.0; circuit.num_nodes + circuit.num_branches];
    for s in 0..=steps {
        let t = s as f64 * step_s;
        let target_ticks = (t * mcu.clock_hz).floor() as u64;
        while mcu.ticks < target_ticks && !mcu.halted {
            mcu.step_instruction();
        }
        let (next_state, _, _) =
            solve_operating_step(&circuit, &state, Some(step_s), t, Some(&|bit| mcu.pin_drive(bit)))?;
        state = next_state;

        // Feed analog pin voltages back to MCU via Schmitt trigger
        for elem in &circuit.elems {
            if let CompiledElem::McuPin { node, bit } = *elem {
                mcu.sample_analog_pin(bit, node_v(&state, node));
            }
        }

        time.push(t);
        port_b_history.push(mcu.port_b);
        pin_b_history.push((mcu.port_b & mcu.ddr_b) | (mcu.pin_b_ext & !mcu.ddr_b));
        for i in 1..=circuit.num_nodes {
            traces
                .get_mut(&circuit.node_names[i])
                .unwrap()
                .push(state[i - 1]);
        }
    }

    Ok(MixedSignalResult {
        time,
        traces,
        uart_output: String::from_utf8_lossy(&mcu.uart_tx).to_string(),
        port_b_history,
        pin_b_history,
    })
}


/// Stateful real-time mixed-signal session for Live 3D Simulation and MCP `sim_live_step`.
pub struct MixedSignalSession {
    circuit: CompiledCircuit,
    state: Vec<f64>,
    pub t_s: f64,
    pub step_s: f64,
}

impl MixedSignalSession {
    pub fn new(project: &Project, step_s: f64) -> Result<Self, SimError> {
        if !step_s.is_finite() || step_s <= 0.0 {
            return Err(SimError::InvalidParam("step_s must be positive finite".into()));
        }
        let circuit = compile(project)?;
        let dim = circuit.num_nodes + circuit.num_branches;
        Ok(Self {
            circuit,
            state: vec![0.0; dim],
            t_s: 0.0,
            step_s,
        })
    }

    /// Toggle an interactive push-button switch inside the live circuit.
    pub fn set_button_pressed(&mut self, comp_id: &str, pressed: bool) {
        for elem in &mut self.circuit.elems {
            if let CompiledElem::Switch { id, pressed: p, .. } = elem {
                if id == comp_id {
                    *p = pressed;
                }
            }
        }
    }

    /// Advance one Backward-Euler analog step coupled with `MultiMcu` execution.
    pub fn step_multi(&mut self, mcu: &mut MultiMcu) -> Result<BTreeMap<String, f64>, SimError> {
        self.t_s += self.step_s;
        let target_ticks = (self.t_s * mcu.clock_hz()).floor() as u64;
        let mut budget = 0usize;
        while mcu.ticks() < target_ticks && budget < 2048 {
            mcu.step();
            budget += 1;
        }
        let (next_state, _, _) = solve_operating_step(
            &self.circuit,
            &self.state,
            Some(self.step_s),
            self.t_s,
            Some(&|bit| mcu.pin_drive(bit)),
        )?;
        self.state = next_state;

        for elem in &self.circuit.elems {
            if let CompiledElem::McuPin { node, bit } = *elem {
                mcu.sample_analog_pin(bit, node_v(&self.state, node));
            }
        }
        Ok(self.node_voltages())
    }

    /// Snapshot of all current node voltages keyed by net name.
    pub fn node_voltages(&self) -> BTreeMap<String, f64> {
        let mut map = BTreeMap::new();
        map.insert("GND".to_string(), 0.0);
        for i in 1..=self.circuit.num_nodes {
            map.insert(self.circuit.node_names[i].clone(), self.state[i - 1]);
        }
        map
    }

    /// Compute live forward current (in Amps) for every LED component in the circuit.
    pub fn led_currents(&self) -> BTreeMap<String, f64> {
        let mut out = BTreeMap::new();
        for elem in &self.circuit.elems {
            if let CompiledElem::Diode {
                n1,
                n2,
                is,
                n_ideality,
                led_id: Some(id),
            } = elem
            {
                let vd = node_v(&self.state, *n1) - node_v(&self.state, *n2);
                let (i_led, _) = junction_iv(vd, *is, *n_ideality * VT);
                out.insert(id.clone(), i_led.max(0.0));
            }
        }
        out
    }
}

/// Runs mixed-signal co-simulation with ANY supported `MultiMcu` architecture
/// (AVR8, Arduino .ino, ARM Cortex-M, PIC14, ESP32-C3 RV32I, ESP-IDF).
pub fn simulate_mixed_signal_multi(
    project: &Project,
    mcu: &mut MultiMcu,
    step_s: f64,
    duration_s: f64,
) -> Result<MixedSignalResult, SimError> {
    if !step_s.is_finite() || step_s <= 0.0 || !duration_s.is_finite() || duration_s <= 0.0 {
        return Err(SimError::InvalidParam(
            "step_s and duration_s must be positive finite numbers".into(),
        ));
    }
    let mut session = MixedSignalSession::new(project, step_s)?;
    let steps = ((duration_s / step_s).ceil() as usize).clamp(1, 20_000);
    let mut time = Vec::with_capacity(steps);
    let mut traces: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut port_b_history = Vec::with_capacity(steps);
    let mut pin_b_history = Vec::with_capacity(steps);

    for _ in 0..steps {
        let voltages = session.step_multi(mcu)?;
        time.push(session.t_s);
        port_b_history.push(mcu.gpio_out());
        pin_b_history.push((mcu.gpio_out() & mcu.gpio_dir()) | (mcu.gpio_in() & !mcu.gpio_dir()));
        for (net, v) in voltages {
            if net != "GND" {
                traces.entry(net).or_default().push(v);
            }
        }
    }

    Ok(MixedSignalResult {
        time,
        traces,
        uart_output: mcu.uart_string(),
        port_b_history,
        pin_b_history,
    })
}

/// Runs small-signal AC logarithmic frequency sweep linearized around the DC operating point.
pub fn simulate_ac(
    project: &Project,
    start_hz: f64,
    stop_hz: f64,
    points: usize,
) -> Result<AcResult, SimError> {
    if !start_hz.is_finite() || !stop_hz.is_finite() || start_hz <= 0.0 || stop_hz <= start_hz {
        return Err(SimError::InvalidParam(
            "AC sweep requires 0 < start_hz < stop_hz".into(),
        ));
    }
    let circuit = compile(project)?;
    let dim = circuit.num_nodes + circuit.num_branches;
    let pts = points.clamp(2, 4096);

    // Linearize nonlinear devices around DC operating point
    let init = vec![0.0; dim];
    let dc_x = solve_operating_step(&circuit, &init, None, 0.0, None)
        .map(|(x, _, _)| x)
        .unwrap_or(init);

    let log_start = start_hz.log10();
    let log_stop = stop_hz.log10();

    let mut frequencies = Vec::with_capacity(pts);
    let mut traces: BTreeMap<String, Vec<AcPoint>> = BTreeMap::new();
    for i in 1..=circuit.num_nodes {
        traces.insert(circuit.node_names[i].clone(), Vec::with_capacity(pts));
    }

    for k in 0..pts {
        let frac = k as f64 / (pts - 1) as f64;
        let f = 10f64.powf(log_start + frac * (log_stop - log_start));
        let omega = 2.0 * PI * f;
        frequencies.push(f);

        let mut a = vec![vec![C64(0.0, 0.0); dim]; dim];
        let mut b = vec![C64(0.0, 0.0); dim];

        for i in 0..circuit.num_nodes {
            a[i][i] = a[i][i].add(C64(GMIN, 0.0));
        }

        let stamp_y = |mat: &mut [Vec<C64>], n1: usize, n2: usize, y: C64| {
            if n1 > 0 {
                mat[n1 - 1][n1 - 1] = mat[n1 - 1][n1 - 1].add(y);
            }
            if n2 > 0 {
                mat[n2 - 1][n2 - 1] = mat[n2 - 1][n2 - 1].add(y);
            }
            if n1 > 0 && n2 > 0 {
                mat[n1 - 1][n2 - 1] = mat[n1 - 1][n2 - 1].sub(y);
                mat[n2 - 1][n1 - 1] = mat[n2 - 1][n1 - 1].sub(y);
            }
        };

        for elem in &circuit.elems {
            match elem {
                &CompiledElem::Resistor { n1, n2, r } => {
                    stamp_y(&mut a, n1, n2, C64(1.0 / r, 0.0));
                }
                &CompiledElem::Capacitor { n1, n2, c } => {
                    stamp_y(&mut a, n1, n2, C64(0.0, omega * c));
                }
                &CompiledElem::Inductor { n1, n2, l, branch } => {
                    if n1 > 0 {
                        a[n1 - 1][branch] = a[n1 - 1][branch].add(C64(1.0, 0.0));
                        a[branch][n1 - 1] = a[branch][n1 - 1].add(C64(1.0, 0.0));
                    }
                    if n2 > 0 {
                        a[n2 - 1][branch] = a[n2 - 1][branch].sub(C64(1.0, 0.0));
                        a[branch][n2 - 1] = a[branch][n2 - 1].sub(C64(1.0, 0.0));
                    }
                    a[branch][branch] = a[branch][branch].sub(C64(0.0, omega * l));
                }
                &CompiledElem::Diode {
                    n1,
                    n2,
                    is,
                    n_ideality,
                    ..
                } => {
                    let vd = node_v(&dc_x, n1) - node_v(&dc_x, n2);
                    let (_, gd) = junction_iv(vd, is, n_ideality * VT);
                    stamp_y(&mut a, n1, n2, C64(gd, 0.0));
                }
                &CompiledElem::VoltageDc {
                    n1,
                    n2,
                    v,
                    ac_mag,
                    branch,
                } => {
                    let stim = if circuit.has_explicit_ac {
                        ac_mag.unwrap_or(0.0)
                    } else {
                        v
                    };
                    if n1 > 0 {
                        a[n1 - 1][branch] = a[n1 - 1][branch].add(C64(1.0, 0.0));
                        a[branch][n1 - 1] = a[branch][n1 - 1].add(C64(1.0, 0.0));
                    }
                    if n2 > 0 {
                        a[n2 - 1][branch] = a[n2 - 1][branch].sub(C64(1.0, 0.0));
                        a[branch][n2 - 1] = a[branch][n2 - 1].sub(C64(1.0, 0.0));
                    }
                    b[branch] = b[branch].add(C64(stim, 0.0));
                }
                &CompiledElem::VoltagePulse {
                    n1,
                    n2,
                    v_hi,
                    ac_mag,
                    branch,
                }
                | &CompiledElem::VoltageSine {
                    n1,
                    n2,
                    amp: v_hi,
                    ac_mag,
                    branch,
                    ..
                } => {
                    let stim = if circuit.has_explicit_ac {
                        ac_mag.unwrap_or(0.0)
                    } else {
                        v_hi
                    };
                    if n1 > 0 {
                        a[n1 - 1][branch] = a[n1 - 1][branch].add(C64(1.0, 0.0));
                        a[branch][n1 - 1] = a[branch][n1 - 1].add(C64(1.0, 0.0));
                    }
                    if n2 > 0 {
                        a[n2 - 1][branch] = a[n2 - 1][branch].sub(C64(1.0, 0.0));
                        a[branch][n2 - 1] = a[branch][n2 - 1].sub(C64(1.0, 0.0));
                    }
                    b[branch] = b[branch].add(C64(stim, 0.0));
                }
                &CompiledElem::CurrentDc { n1, n2, i } => {
                    if !circuit.has_explicit_ac {
                        if n1 > 0 {
                            b[n1 - 1] = b[n1 - 1].sub(C64(i, 0.0));
                        }
                        if n2 > 0 {
                            b[n2 - 1] = b[n2 - 1].add(C64(i, 0.0));
                        }
                    }
                }
                _ => {}
            }
        }

        let x = solve_complex_linear(a, b)?;
        for i in 1..=circuit.num_nodes {
            let v = x[i - 1];
            let mag = v.abs().max(1e-18);
            traces
                .get_mut(&circuit.node_names[i])
                .unwrap()
                .push(AcPoint {
                    freq_hz: f,
                    mag_db: 20.0 * mag.log10(),
                    phase_deg: v.arg_deg(),
                });
        }
    }

    Ok(AcResult {
        frequencies,
        traces,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use brodus_core::{Component, DesignRules, Wire};

    #[test]
    fn golden_nonlinear_diode_forward_drop() {
        let proj = Project::demo_diode_rectifier();
        let dc = simulate_dc(&proj).unwrap();
        let vd = dc.node_voltages["VD"];
        assert!(
            vd > 0.60 && vd < 0.78,
            "Expected silicon diode forward drop ~0.68V, got {vd:.4}V"
        );
    }

    #[test]
    fn golden_ac_diode_small_signal_linearization() {
        let mut proj = Project::demo_diode_rectifier();
        proj.components[0]
            .parameters
            .insert("ac_mag".into(), "1".into());
        let ac = simulate_ac(&proj, 100.0, 10_000.0, 5).unwrap();
        let gain_db = ac.traces["VD"][2].mag_db;
        // r_d ~ 6 Ohm, R1 = 1k -> |H| ~ 6/1006 ~ -44.5 dB
        assert!(
            gain_db < -35.0 && gain_db > -55.0,
            "Expected small-signal diode attenuation ~-44dB, got {gain_db:.2}dB"
        );
    }

    #[test]
    fn golden_rc_ac_minus_3db_cutoff() {
        let mut proj = Project::demo_rc_filter();
        proj.components[0].value = "1".into();
        let fc = 1.0 / (2.0 * PI * 1000.0 * 100e-9);
        let ac = simulate_ac(&proj, fc * 0.5, fc * 2.0, 51).unwrap();
        let mid = &ac.traces["VOUT"][25];
        assert!(
            (mid.mag_db - (-3.0103)).abs() < 0.15,
            "Expected -3.01 dB at fc, got {:.3} dB",
            mid.mag_db
        );
    }

    #[test]
    fn golden_rc_transient_response() {
        let proj = Project::demo_rc_filter();
        let tr = simulate_transient(&proj, 10e-6, 1.5e-3).unwrap();
        let vout = &tr.traces["VOUT"];
        let max_v = vout.iter().cloned().fold(0.0f64, f64::max);
        assert!(max_v > 4.5 && max_v <= 5.05, "Expected RC peak ~4.9V, got {max_v}");
    }

    #[test]
    fn golden_ihex_avr_blink_uart() {
        let mut mcu = McuCore::from_intel_hex(McuCore::demo_avr_hex(), 1_000_000.0).unwrap();
        let res = mcu.run(45, 1);
        assert_eq!(res.uart_output, "OK\n");
        assert_eq!(mcu.ddr_b, 0x01);
        let toggles: Vec<u8> = res.samples.iter().map(|s| s.port_b & 1).collect();
        assert!(toggles.contains(&0) && toggles.contains(&1));
    }

    #[test]
    fn golden_opamp_inverting() {
        let proj = Project::demo_opamp_inverter();
        let dc = simulate_dc(&proj).unwrap();
        let vout = dc.node_voltages["VOUT"];
        assert!(
            (vout - (-2.0)).abs() < 0.05,
            "Expected -2.0V inverting amp output, got {vout:.4}V"
        );
    }

    #[test]
    fn golden_npn_ce_bias() {
        let proj = Project {
            version: 2,
            title: "NPN CE Bias".into(),
            width: 60.0,
            height: 40.0,
            clearance: 0.2,
            min_width: 0.25,
            layers: vec!["F.Cu".into(), "B.Cu".into()],
            components: vec![
                Component { id: "VCC".into(), kind: ComponentKind::DcVoltage, value: "10".into(), x: 0.0, y: 0.0, angle: 0.0, bx: 10.0, by: 10.0, board_angle: 0.0, sheet: "Main".into(), dnp: false, parameters: BTreeMap::new() },
                Component { id: "VB".into(), kind: ComponentKind::DcVoltage, value: "5".into(), x: 0.0, y: 0.0, angle: 0.0, bx: 10.0, by: 20.0, board_angle: 0.0, sheet: "Main".into(), dnp: false, parameters: BTreeMap::new() },
                Component { id: "RC".into(), kind: ComponentKind::Resistor, value: "1k".into(), x: 0.0, y: 0.0, angle: 0.0, bx: 20.0, by: 10.0, board_angle: 0.0, sheet: "Main".into(), dnp: false, parameters: BTreeMap::new() },
                Component { id: "RB".into(), kind: ComponentKind::Resistor, value: "100k".into(), x: 0.0, y: 0.0, angle: 0.0, bx: 20.0, by: 20.0, board_angle: 0.0, sheet: "Main".into(), dnp: false, parameters: BTreeMap::new() },
                Component { id: "Q1".into(), kind: ComponentKind::BjtNpn, value: "2N2222".into(), x: 0.0, y: 0.0, angle: 0.0, bx: 30.0, by: 15.0, board_angle: 0.0, sheet: "Main".into(), dnp: false, parameters: BTreeMap::new() },
                Component { id: "G1".into(), kind: ComponentKind::Ground, value: "".into(), x: 0.0, y: 0.0, angle: 0.0, bx: 10.0, by: 30.0, board_angle: 0.0, sheet: "Main".into(), dnp: false, parameters: BTreeMap::new() },
            ],
            wires: vec![
                Wire { from: "VCC:1".into(), to: "RC:1".into(), net: Some("N_VCC".into()) },
                Wire { from: "RC:2".into(), to: "Q1:1".into(), net: Some("VC".into()) },
                Wire { from: "VB:1".into(), to: "RB:1".into(), net: Some("N_VB".into()) },
                Wire { from: "RB:2".into(), to: "Q1:2".into(), net: Some("VBE".into()) },
                Wire { from: "Q1:3".into(), to: "G1:1".into(), net: Some("GND".into()) },
                Wire { from: "VCC:2".into(), to: "G1:1".into(), net: Some("GND".into()) },
                Wire { from: "VB:2".into(), to: "G1:1".into(), net: Some("GND".into()) },
            ],
            traces: vec![],
            vias: vec![],
            zones: vec![],
            rules: DesignRules::default(),
        };
        let dc = simulate_dc(&proj).unwrap();
        let vbe = dc.node_voltages["VBE"];
        let vc = dc.node_voltages["VC"];
        assert!(vbe > 0.62 && vbe < 0.78, "Expected Vbe ~0.70V, got {vbe:.4}V");
        assert!(vc > 5.0 && vc < 6.4, "Expected Vc ~5.7V, got {vc:.4}V");
    }

    #[test]
    fn golden_logic_gate_and_dc_sweep() {
        let mut proj = Project::demo_diode_rectifier();
        proj.components[2] = Component {
            id: "R2".into(),
            kind: ComponentKind::Resistor,
            value: "1k".into(),
            x: 320.0,
            y: 160.0,
            angle: 90.0,
            bx: 38.0,
            by: 20.0,
            board_angle: 0.0,
            sheet: "Main".into(),
            dnp: false,
            parameters: BTreeMap::new(),
        };
        proj.wires[1] = Wire { from: "R1:2".into(), to: "R2:1".into(), net: Some("MID".into()) };
        proj.wires[2] = Wire { from: "R2:2".into(), to: "G1:1".into(), net: Some("GND".into()) };
        let sweep = simulate_dc_sweep(&proj, "R2", &["1k".into(), "3k".into()]).unwrap();
        assert!((sweep.points[0].node_voltages["MID"] - 2.5).abs() < 1e-4);
        assert!((sweep.points[1].node_voltages["MID"] - 3.75).abs() < 1e-4);
    }

    #[test]
    fn golden_mixed_signal_mcu_rc() {
        let proj = Project::demo_mcu_blink_rc();
        let mut mcu = McuCore::from_intel_hex(McuCore::demo_avr_hex(), 100_000.0).unwrap();
        let res = simulate_mixed_signal(&proj, &mut mcu, 10e-6, 600e-6).unwrap();
        assert_eq!(res.uart_output, "OK\n");
        let max_rc = res.traces["RC_NODE"].iter().cloned().fold(0.0f64, f64::max);
        assert!(max_rc > 2.5, "Expected MCU PB0 to charge RC_NODE > 2.5V, got {max_rc:.3}V");
    }

    #[test]
    fn multi_mcu_all_six_architectures_uart_and_gpio() {
        use crate::mcu_multi::{McuArch, MultiMcu};
        let expectations = [
            (McuArch::Avr8, "OK\n"),
            (McuArch::Arduino, "ARDUINO\n"),
            (McuArch::ArmCortexM, "ARM\n"),
            (McuArch::Pic14, "PIC\n"),
            (McuArch::Esp32Rv32, "ESP\n"),
            (McuArch::EspIdf, "ESP-IDF\n"),
        ];
        for (arch, expected_uart) in expectations {
            let mut mcu = MultiMcu::from_arch_and_input(arch, None, 1_000_000.0)
                .unwrap_or_else(|e| panic!("{arch:?} failed to load: {e}"));
            let res = mcu.run_standalone(120, 1);
            assert!(
                res.uart_output.contains(expected_uart),
                "{arch:?} UART '{}' missing '{expected_uart}'",
                res.uart_output
            );
            let hi = res.samples.iter().any(|t| (t.port_b & 1) != 0);
            let lo = res.samples.iter().any(|t| (t.port_b & 1) == 0);
            assert!(hi && lo, "{arch:?} did not toggle GPIO0");
        }
    }

    #[test]
    fn mosfet_nmos_switch_and_spice_subckt_import() {
        let proj = Project::demo_mosfet_switch();
        let dc = simulate_dc(&proj).expect("NMOS DC solve");
        // With VG=3.3V > Vth=1.5V, NMOS conducts and pulls VDRAIN well below 5V
        let vdrain = dc.node_voltages["VDRAIN"];
        assert!(vdrain < 1.5, "Expected NMOS pull-down < 1.5V, got {vdrain}");

        // SPICE .subckt flattening test
        let netlist = r#"
* Voltage divider inside a .subckt
.SUBCKT VDIV IN OUT
R1 IN OUT 1k
R2 OUT 0 1k
.ENDS VDIV
V1 VIN 0 DC 10
X1 VIN VMID VDIV
"#;
        let imp = crate::spice_parser::parse_spice_netlist(netlist).expect("SPICE import");
        assert_eq!(imp.subckts, vec!["VDIV".to_string()]);
        let dc2 = simulate_dc(&imp.project).expect("Subckt DC solve");
        assert!((dc2.node_voltages["VMID"] - 5.0).abs() < 0.05);
    }

    #[test]
    fn live_mixed_signal_session_led_current_and_button() {
        use crate::mcu_multi::{McuArch, MultiMcu};
        let proj = Project::demo_mcu_3d_live();
        let mut session = MixedSignalSession::new(&proj, 10e-6).expect("live session");
        let mut mcu = MultiMcu::from_arch_and_input(McuArch::ArmCortexM, None, 1_000_000.0).unwrap();
        let mut max_led_ma = 0.0f64;
        for _ in 0..40 {
            let _ = session.step_multi(&mut mcu).expect("step");
            if let Some(&i_a) = session.led_currents().get("LED1") {
                max_led_ma = max_led_ma.max(i_a * 1000.0);
            }
        }
        assert!(mcu.uart_string().contains("ARM\n"));
        assert!(max_led_ma > 1.0, "Expected live LED1 current > 1mA, got {max_led_ma}");
        session.set_button_pressed("SW1", true);
        let _ = session.step_multi(&mut mcu).expect("step after button");
    }

    #[test]
    fn register_bidirectional_arm_avr_pic_esp32() {
        use crate::mcu_multi::McuArch;
        use crate::registers::{find_register, generate_register_code, registers_for_arch};

        // ARM Cortex-M
        let mut arm = MultiMcu::from_arch_and_input(McuArch::ArmCortexM, None, 1_000_000.0).unwrap();
        let moder = find_register(McuArch::ArmCortexM, "GPIOA_MODER").unwrap();
        let odr = find_register(McuArch::ArmCortexM, "GPIOA_ODR").unwrap();
        arm.write_register(moder.addr, 0x0000_0001);
        arm.write_register(odr.addr, 0x0000_0001);
        assert_eq!(arm.peek_register(moder.addr), 0x0000_0001);
        assert_eq!(arm.peek_register(odr.addr), 0x0000_0001);
        assert_eq!(arm.gpio_out() & 1, 1);
        let code = generate_register_code(McuArch::ArmCortexM, moder, 0x0000_0001);
        assert!(code.contains("GPIOA->MODER = 0x00000001U;"));

        // AVR8 PINB write-1 toggle
        let mut avr = MultiMcu::from_arch_and_input(McuArch::Avr8, None, 1_000_000.0).unwrap();
        avr.write_register(0x24, 0x01); // DDRB
        avr.write_register(0x25, 0x00); // PORTB
        avr.write_register(0x23, 0x01); // PINB toggle
        assert_eq!(avr.peek_register(0x25), 0x01);

        // PIC14 inverted TRISB
        let mut pic = MultiMcu::from_arch_and_input(McuArch::Pic14, None, 1_000_000.0).unwrap();
        pic.write_register(0x86, 0xFE); // TRISB.0 = 0 (Output)
        pic.write_register(0x06, 0x01); // PORTB.0 = 1
        assert_eq!(pic.gpio_dir() & 1, 1);
        assert_eq!(pic.gpio_out() & 1, 1);

        // ESP32-C3
        let mut esp = MultiMcu::from_arch_and_input(McuArch::Esp32Rv32, None, 1_000_000.0).unwrap();
        esp.write_register(0x6000_4020, 0x01);
        esp.write_register(0x6000_4004, 0x01);
        assert_eq!(esp.gpio_out() & 1, 1);
        assert!(registers_for_arch(McuArch::Esp32Rv32).len() >= 6);
    }

}
