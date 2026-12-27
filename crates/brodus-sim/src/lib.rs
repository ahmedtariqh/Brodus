pub mod mcu;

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
    #[error("Nonlinear Newton-Raphson solver did not converge after {0} iterations")]
    NonConvergence(usize),
    #[error("Invalid component value on {0}: {1}")]
    InvalidValue(String, String),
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

#[derive(Debug, Clone)]
enum CompiledElem {
    Resistor { n1: usize, n2: usize, r: f64 },
    Capacitor { n1: usize, n2: usize, c: f64 },
    Inductor { n1: usize, n2: usize, l: f64, branch: usize },
    Diode { n1: usize, n2: usize, is: f64, n_ideality: f64 },
    MosfetN { drain: usize, gate: usize, source: usize, kp: f64, vth: f64 },
    VoltageDc { n1: usize, n2: usize, v: f64, branch: usize },
    VoltagePulse { n1: usize, n2: usize, v_hi: f64, branch: usize },
    VoltageSine { n1: usize, n2: usize, amp: f64, freq: f64, branch: usize },
    CurrentDc { n1: usize, n2: usize, i: f64 },
}

struct CompiledCircuit {
    node_names: Vec<String>, // index 0 = "GND", 1..=num_nodes
    num_nodes: usize,
    num_branches: usize,
    elems: Vec<CompiledElem>,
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

    for c in &project.components {
        if c.dnp {
            continue;
        }
        let n1 = pin_node(&c.id, 1);
        let n2 = pin_node(&c.id, 2);
        match c.kind {
            ComponentKind::Resistor => {
                let r = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                elems.push(CompiledElem::Resistor {
                    n1,
                    n2,
                    r: r.max(1e-9),
                });
            }
            ComponentKind::Capacitor => {
                let cap = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                elems.push(CompiledElem::Capacitor {
                    n1,
                    n2,
                    c: cap.max(1e-18),
                });
            }
            ComponentKind::Inductor => {
                let ind = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                let branch = num_nodes + num_branches;
                num_branches += 1;
                elems.push(CompiledElem::Inductor {
                    n1,
                    n2,
                    l: ind.max(1e-15),
                    branch,
                });
            }
            ComponentKind::Diode => {
                elems.push(CompiledElem::Diode {
                    n1,
                    n2,
                    is: DIODE_IS,
                    n_ideality: 1.0,
                });
            }
            ComponentKind::MosfetN => {
                let n3 = pin_node(&c.id, 3);
                elems.push(CompiledElem::MosfetN {
                    drain: n1,
                    gate: n2,
                    source: n3,
                    kp: 2e-3,
                    vth: 1.5,
                });
            }
            ComponentKind::DcVoltage => {
                let v = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                let branch = num_nodes + num_branches;
                num_branches += 1;
                elems.push(CompiledElem::VoltageDc { n1, n2, v, branch });
            }
            ComponentKind::PulseVoltage => {
                let v_hi = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                let branch = num_nodes + num_branches;
                num_branches += 1;
                elems.push(CompiledElem::VoltagePulse {
                    n1,
                    n2,
                    v_hi,
                    branch,
                });
            }
            ComponentKind::SineVoltage => {
                let amp = parse_eng_value(&c.value)
                    .map_err(|e| SimError::InvalidValue(c.id.clone(), e.to_string()))?;
                let branch = num_nodes + num_branches;
                num_branches += 1;
                elems.push(CompiledElem::VoltageSine {
                    n1,
                    n2,
                    amp,
                    freq: 1000.0,
                    branch,
                });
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
        Self((self.0 * o.0 + self.1 * o.1) / d, (self.1 * o.0 - self.0 * o.1) / d)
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
    let tau = (t - delay) % period;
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
) -> Result<(Vec<f64>, usize, f64), SimError> {
    let dim = circuit.num_nodes + circuit.num_branches;
    let mut x = prev_x.to_vec();
    if x.len() != dim {
        x = vec![0.0; dim];
    }

    let max_iter = 80usize;
    let mut last_diff = 0.0;

    for iter in 1..=max_iter {
        let mut a = vec![vec![0.0; dim]; dim];
        let mut b = vec![0.0; dim];

        // GMIN stabilization on every voltage node
        for i in 0..circuit.num_nodes {
            a[i][i] += GMIN;
        }

        for elem in &circuit.elems {
            match *elem {
                CompiledElem::Resistor { n1, n2, r } => {
                    stamp_g(&mut a, n1, n2, 1.0 / r);
                }
                CompiledElem::Capacitor { n1, n2, c } => {
                    if let Some(step) = dt {
                        let geq = c / step;
                        let v_prev = node_v(prev_x, n1) - node_v(prev_x, n2);
                        stamp_g(&mut a, n1, n2, geq);
                        stamp_i(&mut b, n1, n2, -geq * v_prev);
                    }
                }
                CompiledElem::Inductor { n1, n2, l, branch } => {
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
                        // DC steady state: inductor is a 0V short
                        stamp_v(&mut a, &mut b, n1, n2, branch, 0.0);
                    }
                }
                CompiledElem::Diode {
                    n1,
                    n2,
                    is,
                    n_ideality,
                } => {
                    let vd = (node_v(&x, n1) - node_v(&x, n2)).clamp(-5.0, 0.95);
                    let nvt = n_ideality * VT;
                    let exp_term = (vd / nvt).exp();
                    let id = is * (exp_term - 1.0);
                    let gd = (is / nvt) * exp_term + GMIN;
                    let ieq = id - gd * vd;
                    stamp_g(&mut a, n1, n2, gd);
                    stamp_i(&mut b, n1, n2, ieq);
                }
                CompiledElem::MosfetN {
                    drain,
                    gate,
                    source,
                    kp,
                    vth,
                } => {
                    let vgs = node_v(&x, gate) - node_v(&x, source);
                    let vds = (node_v(&x, drain) - node_v(&x, source)).max(0.0);
                    let (id, gm, gds) = if vgs <= vth {
                        (0.0, 0.0, GMIN)
                    } else if vds < vgs - vth {
                        let id = kp * ((vgs - vth) * vds - 0.5 * vds * vds);
                        let gm = kp * vds;
                        let gds = kp * (vgs - vth - vds) + GMIN;
                        (id, gm, gds)
                    } else {
                        let ov = vgs - vth;
                        let id = 0.5 * kp * ov * ov;
                        let gm = kp * ov;
                        (id, gm, GMIN)
                    };
                    let ieq = id - gm * vgs - gds * vds;
                    stamp_g(&mut a, drain, source, gds);
                    if drain > 0 && gate > 0 {
                        a[drain - 1][gate - 1] += gm;
                    }
                    if drain > 0 && source > 0 {
                        a[drain - 1][source - 1] -= gm;
                    }
                    if source > 0 && gate > 0 {
                        a[source - 1][gate - 1] -= gm;
                    }
                    if source > 0 {
                        a[source - 1][source - 1] += gm;
                    }
                    stamp_i(&mut b, drain, source, ieq);
                }
                CompiledElem::VoltageDc { n1, n2, v, branch } => {
                    stamp_v(&mut a, &mut b, n1, n2, branch, v);
                }
                CompiledElem::VoltagePulse {
                    n1,
                    n2,
                    v_hi,
                    branch,
                } => {
                    let v = if dt.is_some() {
                        pulse_voltage(v_hi, time)
                    } else {
                        0.0
                    };
                    stamp_v(&mut a, &mut b, n1, n2, branch, v);
                }
                CompiledElem::VoltageSine {
                    n1,
                    n2,
                    amp,
                    freq,
                    branch,
                } => {
                    let v = if dt.is_some() {
                        amp * (2.0 * PI * freq * time).sin()
                    } else {
                        0.0
                    };
                    stamp_v(&mut a, &mut b, n1, n2, branch, v);
                }
                CompiledElem::CurrentDc { n1, n2, i } => {
                    stamp_i(&mut b, n1, n2, i);
                }
            }
        }

        let next_x = solve_linear(a, b)?;
        let mut max_diff = 0.0f64;
        for i in 0..dim {
            let delta = next_x[i] - x[i];
            // Damped step for nonlinear stability
            let step = if delta.abs() > 0.5 {
                delta.signum() * 0.5
            } else {
                delta
            };
            max_diff = max_diff.max(delta.abs());
            x[i] += step;
        }
        last_diff = max_diff;
        if max_diff < 1e-7 {
            return Ok((x, iter, max_diff));
        }
    }

    Err(SimError::NonConvergence(max_iter))
}

/// Runs nonlinear DC operating-point analysis.
pub fn simulate_dc(project: &Project) -> Result<DcResult, SimError> {
    let circuit = compile(project)?;
    let init = vec![0.0; circuit.num_nodes + circuit.num_branches];
    let (x, iterations, residual) = solve_operating_step(&circuit, &init, None, 0.0)?;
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

/// Runs nonlinear Backward-Euler transient analysis.
pub fn simulate_transient(
    project: &Project,
    step_s: f64,
    duration_s: f64,
) -> Result<TransientResult, SimError> {
    let circuit = compile(project)?;
    let steps = ((duration_s / step_s).ceil() as usize).clamp(1, 20_000);
    let mut time = Vec::with_capacity(steps + 1);
    let mut traces: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for i in 1..=circuit.num_nodes {
        traces.insert(circuit.node_names[i].clone(), Vec::with_capacity(steps + 1));
    }

    let mut state = vec![0.0; circuit.num_nodes + circuit.num_branches];
    for s in 0..=steps {
        let t = s as f64 * step_s;
        let (next_state, _, _) = solve_operating_step(&circuit, &state, Some(step_s), t)?;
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

/// Runs small-signal AC logarithmic frequency sweep.
pub fn simulate_ac(
    project: &Project,
    start_hz: f64,
    stop_hz: f64,
    points: usize,
) -> Result<AcResult, SimError> {
    let circuit = compile(project)?;
    let dim = circuit.num_nodes + circuit.num_branches;
    let pts = points.clamp(2, 2000);
    let log_start = start_hz.max(1e-3).log10();
    let log_stop = stop_hz.max(start_hz * 1.01).log10();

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
            match *elem {
                CompiledElem::Resistor { n1, n2, r } => {
                    stamp_y(&mut a, n1, n2, C64(1.0 / r, 0.0));
                }
                CompiledElem::Capacitor { n1, n2, c } => {
                    stamp_y(&mut a, n1, n2, C64(0.0, omega * c));
                }
                CompiledElem::Inductor { n1, n2, l, branch } => {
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
                CompiledElem::VoltageDc { n1, n2, v, branch }
                | CompiledElem::VoltagePulse {
                    n1,
                    n2,
                    v_hi: v,
                    branch,
                }
                | CompiledElem::VoltageSine {
                    n1,
                    n2,
                    amp: v,
                    branch,
                    ..
                } => {
                    if n1 > 0 {
                        a[n1 - 1][branch] = a[n1 - 1][branch].add(C64(1.0, 0.0));
                        a[branch][n1 - 1] = a[branch][n1 - 1].add(C64(1.0, 0.0));
                    }
                    if n2 > 0 {
                        a[n2 - 1][branch] = a[n2 - 1][branch].sub(C64(1.0, 0.0));
                        a[branch][n2 - 1] = a[branch][n2 - 1].sub(C64(1.0, 0.0));
                    }
                    b[branch] = b[branch].add(C64(v, 0.0));
                }
                CompiledElem::CurrentDc { n1, n2, i } => {
                    if n1 > 0 {
                        b[n1 - 1] = b[n1 - 1].sub(C64(i, 0.0));
                    }
                    if n2 > 0 {
                        b[n2 - 1] = b[n2 - 1].add(C64(i, 0.0));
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
    use crate::mcu::McuCore;
    use brodus_core::{Component, Wire};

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
    fn golden_rc_ac_minus_3db_cutoff() {
        let mut proj = Project::demo_rc_filter();
        // Set V1 = 1V AC stimulus so |VOUT| directly equals |H(jw)|
        proj.components[0].value = "1".into();
        let fc = 1.0 / (2.0 * PI * 1000.0 * 100e-9); // ~1591.55 Hz
        let ac = simulate_ac(&proj, fc * 0.5, fc * 2.0, 51).unwrap();
        let mid = &ac.traces["VOUT"][25]; // geometric midpoint = fc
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
        assert!(max_v > 4.5 && max_v <= 5.05, "Expected RC pulse peak ~4.9V, got {max_v}");
    }

    #[test]
    fn golden_virtual_mcu_blink_and_uart() {
        let mut mcu = McuCore::demo_blink_uart(10);
        let res = mcu.run(80, 5);
        assert_eq!(res.uart_output, "BRODUS\n");
        let toggles: Vec<u8> = res.samples.iter().map(|s| s.port_b & 1).collect();
        assert!(toggles.contains(&0) && toggles.contains(&1));
    }

    #[test]
    fn golden_dc_voltage_divider() {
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
        proj.wires[1] = Wire {
            from: "R1:2".into(),
            to: "R2:1".into(),
            net: Some("MID".into()),
        };
        proj.wires[2] = Wire {
            from: "R2:2".into(),
            to: "G1:1".into(),
            net: Some("GND".into()),
        };
        let dc = simulate_dc(&proj).unwrap();
        assert!((dc.node_voltages["MID"] - 2.5).abs() < 1e-5);
    }
}
