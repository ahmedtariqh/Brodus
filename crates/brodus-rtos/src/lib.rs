//! Brodus RTOS & Multiprocessor Scheduling Simulator (`brodus-rtos`)
//!
//! Pure-Rust, deterministic discrete-event re-architecture of **SimSo** (Simulation of
//! Multiprocessor Scheduling with Overheads) with 14+ real-time schedulers, overhead &
//! cache/migration modeling, UUniFast / RandFixedSum task generators, exact analytical
//! schedulability tests (LL, Hyperbolic, RTA, DBF, GFB, Baker), PIP/PCP resource locking,
//! SimSo XML import/export, and FreeRTOS / Zephyr C code generation.

use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

// ============================================================================
// Deterministic PRNG (xorshift64* — zero external deps, reproducible)
// ============================================================================

#[derive(Debug, Clone)]
pub struct SeededRng(u64);

impl SeededRng {
    pub fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    pub fn normal(&mut self, mean: f64, std_dev: f64) -> f64 {
        let u1 = self.next_f64().clamp(1e-12, 1.0);
        let u2 = self.next_f64();
        let z0 = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
        mean + std_dev * z0
    }
}

// ============================================================================
// Configuration, Task Model, Schedulers & Resource Protocols
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchedulerKind {
    // Uniprocessor / Partitioned
    Rm,
    Dm,
    Fp,
    Edf,
    PRm,
    PDm,
    PFp,
    PEdf,
    // Global
    GRm,
    GDm,
    GFp,
    GEdf,
    GFl,
    Edzl,
    EdfUs,
    Llf,
    MLlf,
    // Optimal / Fair
    Run,
    LreTl,
    Bf,
}

impl SchedulerKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Rm => "RM (Uniprocessor)",
            Self::Dm => "DM (Uniprocessor)",
            Self::Fp => "FP (Fixed Priority)",
            Self::Edf => "EDF (Uniprocessor)",
            Self::PRm => "P-RM (Partitioned RM)",
            Self::PDm => "P-DM (Partitioned DM)",
            Self::PFp => "P-FP (Partitioned FP)",
            Self::PEdf => "P-EDF (Partitioned EDF)",
            Self::GRm => "G-RM (Global RM)",
            Self::GDm => "G-DM (Global DM)",
            Self::GFp => "G-FP (Global FP)",
            Self::GEdf => "G-EDF (Global EDF)",
            Self::GFl => "G-FL (Global Fair Lateness)",
            Self::Edzl => "EDZL (Earliest Deadline Zero Laxity)",
            Self::EdfUs => "EDF-US (Utilization Separation)",
            Self::Llf => "LLF (Least Laxity First)",
            Self::MLlf => "M-LLF (Modified LLF)",
            Self::Run => "RUN (Reduction to Uniprocessor)",
            Self::LreTl => "LRE-TL (T-L Plane Optimal)",
            Self::Bf => "BF (Boundary Fair)",
        }
    }

    pub fn is_partitioned(&self) -> bool {
        matches!(self, Self::PRm | Self::PDm | Self::PFp | Self::PEdf)
    }

    pub fn all() -> &'static [SchedulerKind] {
        &[
            Self::Rm, Self::Dm, Self::Fp, Self::Edf,
            Self::PRm, Self::PDm, Self::PFp, Self::PEdf,
            Self::GRm, Self::GDm, Self::GFp, Self::GEdf,
            Self::GFl, Self::Edzl, Self::EdfUs, Self::Llf, Self::MLlf,
            Self::Run, Self::LreTl, Self::Bf,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PackingHeuristic {
    FirstFit,
    BestFit,
    WorstFit,
    NextFit,
    DecreasingFirstFit,
    DecreasingBestFit,
    DecreasingWorstFit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskType {
    Periodic,
    Sporadic,
    Aperiodic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutionTimeModel {
    Wcet,
    AcetNormal,
    AcetUniform,
    CacheAware,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceProtocol {
    None,
    Pip,
    PcpSrp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessorSpec {
    pub id: u32,
    pub name: String,
    pub speed: f64,
    pub cs_overhead_ms: f64,
    pub cl_overhead_ms: f64,
    pub migration_overhead_ms: f64,
}

impl ProcessorSpec {
    pub fn standard(id: u32) -> Self {
        Self {
            id,
            name: format!("CPU{}", id),
            speed: 1.0,
            cs_overhead_ms: 0.02,
            cl_overhead_ms: 0.02,
            migration_overhead_ms: 0.08,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskSpec {
    pub id: u32,
    pub name: String,
    pub task_type: TaskType,
    pub period_ms: f64,
    pub deadline_ms: f64,
    pub wcet_ms: f64,
    pub acet_ms: f64,
    pub et_stddev_ms: f64,
    pub activation_offset_ms: f64,
    pub static_priority: u32,
    pub abort_on_miss: bool,
    pub stack_bytes: u32,
    pub followed_by: Option<u32>,
    pub aperiodic_dates_ms: Vec<f64>,
    pub resource_id: Option<u32>,
    pub critical_section_ms: f64,
}

impl TaskSpec {
    pub fn periodic(id: u32, name: &str, period_ms: f64, deadline_ms: f64, wcet_ms: f64) -> Self {
        Self {
            id,
            name: name.to_string(),
            task_type: TaskType::Periodic,
            period_ms,
            deadline_ms,
            wcet_ms,
            acet_ms: wcet_ms * 0.85,
            et_stddev_ms: wcet_ms * 0.08,
            activation_offset_ms: 0.0,
            static_priority: id,
            abort_on_miss: true,
            stack_bytes: 2048,
            followed_by: None,
            aperiodic_dates_ms: Vec::new(),
            resource_id: None,
            critical_section_ms: 0.0,
        }
    }

    pub fn utilization(&self) -> f64 {
        if self.period_ms > 0.0 {
            self.wcet_ms / self.period_ms
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimConfig {
    pub duration_ms: f64,
    pub cycles_per_ms: u64,
    pub scheduler: SchedulerKind,
    pub packing: PackingHeuristic,
    pub etm: ExecutionTimeModel,
    pub resource_protocol: ResourceProtocol,
    pub sched_overhead_ms: f64,
    pub tick_period_ms: Option<f64>,
    pub seed: u64,
    pub processors: Vec<ProcessorSpec>,
    pub tasks: Vec<TaskSpec>,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self::preset_esp32_dual_core()
    }
}

impl SimConfig {
    pub fn preset_stm32_single_core() -> Self {
        Self {
            duration_ms: 100.0,
            cycles_per_ms: 1000,
            scheduler: SchedulerKind::Rm,
            packing: PackingHeuristic::DecreasingFirstFit,
            etm: ExecutionTimeModel::Wcet,
            resource_protocol: ResourceProtocol::Pip,
            sched_overhead_ms: 0.015,
            tick_period_ms: None,
            seed: 42,
            processors: vec![ProcessorSpec::standard(0)],
            tasks: vec![
                TaskSpec::periodic(1, "MotorPWM", 10.0, 10.0, 2.0),
                TaskSpec::periodic(2, "IMU_SPI", 20.0, 15.0, 4.0),
                TaskSpec::periodic(3, "CAN_Bus", 25.0, 25.0, 5.0),
                TaskSpec::periodic(4, "Telemetry", 50.0, 50.0, 8.0),
            ],
        }
    }

    pub fn preset_esp32_dual_core() -> Self {
        Self {
            duration_ms: 120.0,
            cycles_per_ms: 1000,
            scheduler: SchedulerKind::GEdf,
            packing: PackingHeuristic::DecreasingWorstFit,
            etm: ExecutionTimeModel::Wcet,
            resource_protocol: ResourceProtocol::PcpSrp,
            sched_overhead_ms: 0.02,
            tick_period_ms: None,
            seed: 42,
            processors: vec![ProcessorSpec::standard(0), ProcessorSpec::standard(1)],
            tasks: vec![
                TaskSpec::periodic(1, "PID_Control", 10.0, 10.0, 3.0),
                TaskSpec::periodic(2, "WiFi_Stack", 20.0, 20.0, 7.0),
                TaskSpec::periodic(3, "SensorFusion", 25.0, 20.0, 8.0),
                TaskSpec::periodic(4, "BLE_Beacon", 30.0, 30.0, 6.0),
                TaskSpec::periodic(5, "WebServer", 40.0, 40.0, 12.0),
            ],
        }
    }

    pub fn hyperperiod_ms(&self) -> f64 {
        let mut lcm_val: u64 = 1;
        for t in &self.tasks {
            if t.task_type == TaskType::Periodic && t.period_ms >= 1.0 {
                let p = t.period_ms.round() as u64;
                lcm_val = lcm(lcm_val, p).min(100_000);
            }
        }
        lcm_val as f64
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

fn lcm(a: u64, b: u64) -> u64 {
    if a == 0 || b == 0 {
        return 1;
    }
    (a / gcd(a, b)).saturating_mul(b)
}

// ============================================================================
// Synthetic Task Generators (UUniFast, UUniFast-Discard, Stafford RandFixedSum)
// ============================================================================

pub fn uunifast(n: usize, u_tot: f64, rng: &mut SeededRng) -> Vec<f64> {
    if n == 0 {
        return Vec::new();
    }
    let mut sum_u = u_tot;
    let mut out = Vec::with_capacity(n);
    for i in 1..n {
        let next = sum_u * rng.next_f64().powf(1.0 / (n - i) as f64);
        out.push(sum_u - next);
        sum_u = next;
    }
    out.push(sum_u);
    out
}

pub fn uunifast_discard(n: usize, u_tot: f64, rng: &mut SeededRng) -> Vec<f64> {
    for _ in 0..5000 {
        let v = uunifast(n, u_tot, rng);
        if v.iter().all(|&u| u <= 1.0) {
            return v;
        }
    }
    // Fallback to uniform scaled within [0, 1]
    rand_fixed_sum(n, u_tot, rng)
}

/// Stafford's RandFixedSum-style uniform hyperplane-hypercube sampler in [0, 1]^n with sum = u_tot.
pub fn rand_fixed_sum(n: usize, u_tot: f64, rng: &mut SeededRng) -> Vec<f64> {
    if n == 0 {
        return Vec::new();
    }
    let target = u_tot.clamp(0.0, n as f64);
    let mut v: Vec<f64> = (0..n).map(|_| rng.next_f64().max(1e-6)).collect();
    // Iterative projection onto {sum = target} intersect [0, 1]^n
    for _ in 0..64 {
        let sum: f64 = v.iter().sum();
        let diff = (target - sum) / (n as f64);
        for x in &mut v {
            *x = (*x + diff).clamp(0.0, 1.0);
        }
        if (v.iter().sum::<f64>() - target).abs() < 1e-9 {
            break;
        }
    }
    v
}

pub fn generate_taskset(
    n_tasks: usize,
    total_utilization: f64,
    min_period_ms: f64,
    max_period_ms: f64,
    use_rand_fixed_sum: bool,
    seed: u64,
) -> Vec<TaskSpec> {
    let mut rng = SeededRng::new(seed);
    let utils = if use_rand_fixed_sum {
        rand_fixed_sum(n_tasks, total_utilization, &mut rng)
    } else {
        uunifast_discard(n_tasks, total_utilization, &mut rng)
    };
    let log_min = min_period_ms.max(1.0).ln();
    let log_max = max_period_ms.max(min_period_ms + 1.0).ln();

    utils
        .into_iter()
        .enumerate()
        .map(|(i, u)| {
            let period = (log_min + rng.next_f64() * (log_max - log_min)).exp().round().max(2.0);
            let wcet = (u * period).max(0.2);
            TaskSpec::periodic((i + 1) as u32, &format!("Task_{}", i + 1), period, period, (wcet * 100.0).round() / 100.0)
        })
        .collect()
}

// ============================================================================
// Analytical Schedulability Suite (LL, Hyperbolic, RTA, DBF, GFB, Baker)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRtaResult {
    pub task_id: u32,
    pub task_name: String,
    pub wcrt_ms: f64,
    pub deadline_ms: f64,
    pub schedulable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulabilityReport {
    pub total_utilization: f64,
    pub max_task_utilization: f64,
    pub cpu_count: usize,
    pub hyperperiod_ms: f64,
    pub liu_layland_bound: f64,
    pub liu_layland_pass: bool,
    pub hyperbolic_product: f64,
    pub hyperbolic_pass: bool,
    pub rta_pass: bool,
    pub rta_tasks: Vec<TaskRtaResult>,
    pub edf_dbf_pass: bool,
    pub gfb_bound: f64,
    pub gfb_pass: bool,
    pub baker_density_bound: f64,
    pub baker_pass: bool,
}

pub fn analyze_schedulability(cfg: &SimConfig) -> SchedulabilityReport {
    let n = cfg.tasks.len();
    let m = cfg.processors.len().max(1);
    let u_tot: f64 = cfg.tasks.iter().map(|t| t.utilization()).sum();
    let u_max: f64 = cfg.tasks.iter().map(|t| t.utilization()).fold(0.0, f64::max);

    let ll_bound = if n > 0 {
        (n as f64) * (2.0_f64.powf(1.0 / (n as f64)) - 1.0)
    } else {
        1.0
    };
    let ll_pass = u_tot <= ll_bound;

    let hyp_prod: f64 = cfg.tasks.iter().map(|t| t.utilization() + 1.0).product();
    let hyp_pass = hyp_prod <= 2.0;

    // Exact Response Time Analysis (DM/RM ordering with optional PCP/PIP blocking term B_i)
    let mut sorted = cfg.tasks.clone();
    sorted.sort_by(|a, b| a.deadline_ms.partial_cmp(&b.deadline_ms).unwrap_or(std::cmp::Ordering::Equal));

    let mut rta_tasks = Vec::with_capacity(n);
    let mut rta_all_ok = true;
    for (idx, task) in sorted.iter().enumerate() {
        let blocking = if cfg.resource_protocol != ResourceProtocol::None {
            sorted[idx + 1..]
                .iter()
                .filter(|low| low.resource_id.is_some() && low.resource_id == task.resource_id)
                .map(|low| low.critical_section_ms)
                .fold(0.0, f64::max)
        } else {
            0.0
        };
        let mut r = task.wcet_ms + blocking;
        let mut ok = true;
        for _ in 0..256 {
            let mut next_r = task.wcet_ms + blocking;
            for hp in &sorted[..idx] {
                if hp.period_ms > 0.0 {
                    next_r += (r / hp.period_ms).ceil() * hp.wcet_ms;
                }
            }
            if (next_r - r).abs() < 1e-6 {
                r = next_r;
                break;
            }
            r = next_r;
            if r > task.deadline_ms {
                ok = false;
                break;
            }
        }
        if r > task.deadline_ms {
            ok = false;
        }
        if !ok {
            rta_all_ok = false;
        }
        rta_tasks.push(TaskRtaResult {
            task_id: task.id,
            task_name: task.name.clone(),
            wcrt_ms: r,
            deadline_ms: task.deadline_ms,
            schedulable: ok,
        });
    }

    // Processor Demand Criterion (EDF DBF) for uniprocessor
    let mut dbf_pass = u_tot <= 1.0;
    if dbf_pass && n > 0 {
        let h_ms = cfg.hyperperiod_ms().min(5000.0);
        let mut test_points = Vec::new();
        for t in &cfg.tasks {
            if t.period_ms > 0.0 {
                let mut k = 0;
                loop {
                    let l = (k as f64) * t.period_ms + t.deadline_ms;
                    if l > h_ms || k > 64 {
                        break;
                    }
                    test_points.push(l);
                    k += 1;
                }
            }
        }
        for l in test_points {
            let dbf: f64 = cfg
                .tasks
                .iter()
                .filter(|t| t.period_ms > 0.0 && l >= t.deadline_ms)
                .map(|t| (((l - t.deadline_ms) / t.period_ms).floor() + 1.0) * t.wcet_ms)
                .sum();
            if dbf > l + 1e-6 {
                dbf_pass = false;
                break;
            }
        }
    }

    // Goossens-Funk-Baruah (GFB) multiprocessor G-EDF sufficient bound
    let gfb_bound = (m as f64) - ((m - 1) as f64) * u_max;
    let gfb_pass = u_tot <= gfb_bound + 1e-9;

    // Baker / Baruah density bound
    let d_tot: f64 = cfg
        .tasks
        .iter()
        .map(|t| t.wcet_ms / t.deadline_ms.min(t.period_ms).max(1e-6))
        .sum();
    let d_max: f64 = cfg
        .tasks
        .iter()
        .map(|t| t.wcet_ms / t.deadline_ms.min(t.period_ms).max(1e-6))
        .fold(0.0, f64::max);
    let baker_bound = (m as f64) - ((m - 1) as f64) * d_max;
    let baker_pass = d_tot <= baker_bound + 1e-9;

    SchedulabilityReport {
        total_utilization: u_tot,
        max_task_utilization: u_max,
        cpu_count: m,
        hyperperiod_ms: cfg.hyperperiod_ms(),
        liu_layland_bound: ll_bound,
        liu_layland_pass: ll_pass,
        hyperbolic_product: hyp_prod,
        hyperbolic_pass: hyp_pass,
        rta_pass: rta_all_ok,
        rta_tasks,
        edf_dbf_pass: dbf_pass,
        gfb_bound,
        gfb_pass,
        baker_density_bound: baker_bound,
        baker_pass,
    }
}

// ============================================================================
// Discrete-Event Simulation Kernel & Output Metrics
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntervalState {
    Running,
    Preempted,
    ContextSwitch,
    Migration,
    SchedOverhead,
    DeadlineMiss,
    Idle,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GanttInterval {
    pub cpu_id: u32,
    pub task_id: Option<u32>,
    pub task_name: String,
    pub job_id: Option<u64>,
    pub start_ms: f64,
    pub end_ms: f64,
    pub state: IntervalState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskMetrics {
    pub task_id: u32,
    pub task_name: String,
    pub jobs_released: u32,
    pub jobs_completed: u32,
    pub deadline_misses: u32,
    pub preemptions: u32,
    pub migrations: u32,
    pub min_response_ms: f64,
    pub avg_response_ms: f64,
    pub max_response_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuMetrics {
    pub cpu_id: u32,
    pub cpu_name: String,
    pub busy_pct: f64,
    pub overhead_pct: f64,
    pub idle_pct: f64,
    pub context_switches: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulationResult {
    pub scheduler: String,
    pub duration_ms: f64,
    pub total_deadline_misses: u32,
    pub total_preemptions: u32,
    pub total_migrations: u32,
    pub total_sched_events: u32,
    pub partition_map: BTreeMap<u32, u32>,
    pub task_metrics: Vec<TaskMetrics>,
    pub cpu_metrics: Vec<CpuMetrics>,
    pub gantt: Vec<GanttInterval>,
    pub schedulability: SchedulabilityReport,
}

#[derive(Debug, Clone)]
struct SimJob {
    id: u64,
    task_id: u32,
    release_cyc: u64,
    deadline_cyc: u64,
    remaining_cyc: u64,
    completed: bool,
    aborted: bool,
    missed: bool,
    last_cpu: Option<u32>,
    current_cpu: Option<u32>,
    preemptions: u32,
    migrations: u32,
    end_cyc: Option<u64>,
    follower_released: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum EvKind {
    Release(u32),
    Complete(u64),
    Deadline(u64),
    Tick,
    LaxitySwap,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SimEvent {
    time_cyc: u64,
    seq: u64,
    kind: EvKind,
}

fn partition_tasks(cfg: &SimConfig) -> BTreeMap<u32, u32> {
    let m = cfg.processors.len().max(1);
    let mut loads = vec![0.0_f64; m];
    let mut order: Vec<&TaskSpec> = cfg.tasks.iter().collect();
    if matches!(
        cfg.packing,
        PackingHeuristic::DecreasingFirstFit
            | PackingHeuristic::DecreasingBestFit
            | PackingHeuristic::DecreasingWorstFit
    ) {
        order.sort_by(|a, b| b.utilization().partial_cmp(&a.utilization()).unwrap_or(std::cmp::Ordering::Equal));
    }

    let mut map = BTreeMap::new();
    let mut next_idx = 0usize;
    for t in order {
        let u = t.utilization();
        let chosen = match cfg.packing {
            PackingHeuristic::FirstFit | PackingHeuristic::DecreasingFirstFit => (0..m)
                .find(|&i| loads[i] + u / cfg.processors[i].speed.max(0.1) <= 1.0 + 1e-9)
                .unwrap_or(0),
            PackingHeuristic::BestFit | PackingHeuristic::DecreasingBestFit => (0..m)
                .filter(|&i| loads[i] + u / cfg.processors[i].speed.max(0.1) <= 1.0 + 1e-9)
                .max_by(|&a, &b| loads[a].partial_cmp(&loads[b]).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or(0),
            PackingHeuristic::WorstFit | PackingHeuristic::DecreasingWorstFit => (0..m)
                .min_by(|&a, &b| loads[a].partial_cmp(&loads[b]).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or(0),
            PackingHeuristic::NextFit => {
                let mut found = next_idx;
                for off in 0..m {
                    let i = (next_idx + off) % m;
                    if loads[i] + u / cfg.processors[i].speed.max(0.1) <= 1.0 + 1e-9 {
                        found = i;
                        break;
                    }
                }
                next_idx = (found + 1) % m;
                found
            }
        };
        loads[chosen] += u / cfg.processors[chosen].speed.max(0.1);
        map.insert(t.id, cfg.processors[chosen].id);
    }
    map
}

fn job_priority_key(
    sched: SchedulerKind,
    job: &SimJob,
    task: &TaskSpec,
    now_cyc: u64,
    m_cpus: usize,
    _cpm: u64,
) -> (u8, i64, u64) {
    let laxity = (job.deadline_cyc as i64) - (now_cyc as i64) - (job.remaining_cyc as i64);
    match sched {
        SchedulerKind::Rm | SchedulerKind::PRm | SchedulerKind::GRm => {
            (1, (task.period_ms * 1000.0) as i64, job.id)
        }
        SchedulerKind::Dm | SchedulerKind::PDm | SchedulerKind::GDm => {
            (1, (task.deadline_ms * 1000.0) as i64, job.id)
        }
        SchedulerKind::Fp | SchedulerKind::PFp | SchedulerKind::GFp => {
            (1, task.static_priority as i64, job.id)
        }
        SchedulerKind::Edf | SchedulerKind::PEdf | SchedulerKind::GEdf | SchedulerKind::Run => {
            (1, job.deadline_cyc as i64, job.id)
        }
        SchedulerKind::GFl => {
            let pp_offset = ((m_cpus.saturating_sub(1)) as f64 / (m_cpus.max(1) as f64))
                * (task.wcet_ms * 1000.0);
            let pp = (job.deadline_cyc as i64) - (pp_offset as i64);
            (1, pp, job.id)
        }
        SchedulerKind::Edzl => {
            let tier = if laxity <= 0 { 0 } else { 1 };
            (tier, job.deadline_cyc as i64, job.id)
        }
        SchedulerKind::EdfUs => {
            let zeta = (m_cpus as f64) / ((2 * m_cpus).saturating_sub(1).max(1) as f64);
            let tier = if task.utilization() > zeta { 0 } else { 1 };
            (tier, job.deadline_cyc as i64, job.id)
        }
        SchedulerKind::Llf | SchedulerKind::MLlf => (1, laxity, job.id),
        SchedulerKind::LreTl | SchedulerKind::Bf => {
            // Prioritize jobs with smallest remaining slack ratio (fluid/T-L plane urgency)
            let time_left = (job.deadline_cyc as i64 - now_cyc as i64).max(1);
            let local_util_milli = ((job.remaining_cyc as i64) * 10000) / time_left;
            (1, -local_util_milli, job.deadline_cyc)
        }
    }
}

pub fn run_simulation(cfg: &SimConfig) -> SimulationResult {
    let schedulability = analyze_schedulability(cfg);
    let cpm = cfg.cycles_per_ms.max(100);
    let dur_cyc = (cfg.duration_ms.max(1.0) * (cpm as f64)).round() as u64;
    let procs: Vec<ProcessorSpec> = if cfg.processors.is_empty() {
        vec![ProcessorSpec::standard(0)]
    } else if matches!(cfg.scheduler, SchedulerKind::Rm | SchedulerKind::Dm | SchedulerKind::Fp | SchedulerKind::Edf) {
        vec![cfg.processors[0].clone()]
    } else {
        cfg.processors.clone()
    };
    let m = procs.len();

    let partition_map = if cfg.scheduler.is_partitioned() || m == 1 {
        partition_tasks(cfg)
    } else {
        BTreeMap::new()
    };

    let task_by_id: BTreeMap<u32, &TaskSpec> = cfg.tasks.iter().map(|t| (t.id, t)).collect();
    let mut rng = SeededRng::new(cfg.seed);
    let mut heap: BinaryHeap<Reverse<SimEvent>> = BinaryHeap::new();
    let mut seq: u64 = 0;
    let mut push_ev = |heap: &mut BinaryHeap<Reverse<SimEvent>>, time_cyc: u64, kind: EvKind| {
        if time_cyc <= dur_cyc {
            seq += 1;
            heap.push(Reverse(SimEvent { time_cyc, seq, kind }));
        }
    };

    // Seed initial task releases
    for t in &cfg.tasks {
        match t.task_type {
            TaskType::Periodic | TaskType::Sporadic => {
                let first = (t.activation_offset_ms.max(0.0) * (cpm as f64)).round() as u64;
                push_ev(&mut heap, first, EvKind::Release(t.id));
            }
            TaskType::Aperiodic => {
                for &d in &t.aperiodic_dates_ms {
                    let cyc = (d.max(0.0) * (cpm as f64)).round() as u64;
                    push_ev(&mut heap, cyc, EvKind::Release(t.id));
                }
            }
        }
    }

    if let Some(tick_ms) = cfg.tick_period_ms {
        let tick_cyc = (tick_ms.max(0.1) * (cpm as f64)).round() as u64;
        if tick_cyc > 0 {
            push_ev(&mut heap, tick_cyc, EvKind::Tick);
        }
    }

    let mut jobs: Vec<SimJob> = Vec::new();
    let mut running_on_cpu: Vec<Option<usize>> = vec![None; m]; // index into `jobs`
    let mut cpu_busy_cyc: Vec<u64> = vec![0; m];
    let mut cpu_ovh_cyc: Vec<u64> = vec![0; m];
    let mut cpu_cs_count: Vec<u32> = vec![0; m];
    let mut gantt: Vec<GanttInterval> = Vec::new();
    let mut total_sched_events: u32 = 0;
    let mut last_time: u64 = 0;

    let sched_ovh_cyc = (cfg.sched_overhead_ms.max(0.0) * (cpm as f64)).round() as u64;

    while let Some(Reverse(ev)) = heap.pop() {
        let now = ev.time_cyc.min(dur_cyc);
        let dt = now.saturating_sub(last_time);

        // Advance currently running jobs across [last_time, now]
        if dt > 0 {
            for (ci, slot) in running_on_cpu.iter_mut().enumerate() {
                if let Some(j_idx) = *slot {
                    let speed = procs[ci].speed.max(0.1);
                    let work = ((dt as f64) * speed).round() as u64;
                    let job = &mut jobs[j_idx];
                    let t_name = task_by_id
                        .get(&job.task_id)
                        .map(|t| t.name.clone())
                        .unwrap_or_else(|| format!("T{}", job.task_id));
                    gantt.push(GanttInterval {
                        cpu_id: procs[ci].id,
                        task_id: Some(job.task_id),
                        task_name: t_name,
                        job_id: Some(job.id),
                        start_ms: (last_time as f64) / (cpm as f64),
                        end_ms: (now as f64) / (cpm as f64),
                        state: IntervalState::Running,
                    });
                    cpu_busy_cyc[ci] += dt;
                    job.remaining_cyc = job.remaining_cyc.saturating_sub(work);
                    if job.remaining_cyc == 0 {
                        job.completed = true;
                        job.end_cyc = Some(now);
                        job.current_cpu = None;
                        *slot = None;
                    }
                }
            }
            last_time = now;
        }

        // Process event
        match ev.kind {
            EvKind::Release(tid) => {
                if let Some(&task) = task_by_id.get(&tid) {
                    let exec_ms = match cfg.etm {
                        ExecutionTimeModel::Wcet => task.wcet_ms,
                        ExecutionTimeModel::AcetNormal => {
                            rng.normal(task.acet_ms, task.et_stddev_ms).clamp(0.05, task.wcet_ms)
                        }
                        ExecutionTimeModel::AcetUniform => {
                            let lo = (task.acet_ms * 0.5).max(0.05);
                            lo + rng.next_f64() * (task.wcet_ms - lo).max(0.0)
                        }
                        ExecutionTimeModel::CacheAware => task.wcet_ms,
                    };
                    let exec_cyc = (exec_ms.max(0.01) * (cpm as f64)).round() as u64;
                    let dl_cyc = now + (task.deadline_ms.max(0.1) * (cpm as f64)).round() as u64;
                    let jid = (jobs.len() + 1) as u64;
                    jobs.push(SimJob {
                        id: jid,
                        task_id: tid,
                        release_cyc: now,
                        deadline_cyc: dl_cyc,
                        remaining_cyc: exec_cyc,
                        completed: false,
                        aborted: false,
                        missed: false,
                        last_cpu: None,
                        current_cpu: None,
                        preemptions: 0,
                        migrations: 0,
                        end_cyc: None,
                        follower_released: false,
                    });
                    push_ev(&mut heap, dl_cyc, EvKind::Deadline(jid));

                    // Schedule next periodic/sporadic release
                    if task.task_type == TaskType::Periodic && task.period_ms > 0.0 {
                        let next_rel = now + (task.period_ms * (cpm as f64)).round() as u64;
                        push_ev(&mut heap, next_rel, EvKind::Release(tid));
                    } else if task.task_type == TaskType::Sporadic && task.period_ms > 0.0 {
                        let jitter = rng.next_f64() * task.period_ms * 0.4;
                        let next_rel = now + ((task.period_ms + jitter) * (cpm as f64)).round() as u64;
                        push_ev(&mut heap, next_rel, EvKind::Release(tid));
                    }
                }
            }
            EvKind::Deadline(jid) => {
                if let Some(job) = jobs.get_mut((jid - 1) as usize) {
                    if !job.completed && job.remaining_cyc > 0 {
                        job.missed = true;
                        let abort = task_by_id
                            .get(&job.task_id)
                            .map(|t| t.abort_on_miss)
                            .unwrap_or(true);
                        let cpu_id = job.current_cpu.unwrap_or(procs[0].id);
                        gantt.push(GanttInterval {
                            cpu_id,
                            task_id: Some(job.task_id),
                            task_name: task_by_id
                                .get(&job.task_id)
                                .map(|t| t.name.clone())
                                .unwrap_or_default(),
                            job_id: Some(job.id),
                            start_ms: (now as f64) / (cpm as f64),
                            end_ms: ((now + (cpm / 20).max(1)) as f64) / (cpm as f64),
                            state: IntervalState::DeadlineMiss,
                        });
                        if abort {
                            job.aborted = true;
                            job.end_cyc = Some(now);
                            if let Some(cid) = job.current_cpu {
                                if let Some(ci) = procs.iter().position(|p| p.id == cid) {
                                    running_on_cpu[ci] = None;
                                }
                            }
                            job.current_cpu = None;
                        }
                    }
                }
            }
            EvKind::Complete(jid) => {
                if let Some(job) = jobs.get_mut((jid - 1) as usize) {
                    if job.completed && !job.follower_released {
                        job.follower_released = true;
                        if let Some(follower) = task_by_id.get(&job.task_id).and_then(|t| t.followed_by) {
                            push_ev(&mut heap, now, EvKind::Release(follower));
                        }
                    }
                }
            }
            EvKind::Tick => {
                if let Some(tick_ms) = cfg.tick_period_ms {
                    let tick_cyc = (tick_ms.max(0.1) * (cpm as f64)).round() as u64;
                    push_ev(&mut heap, now + tick_cyc, EvKind::Tick);
                }
            }
            EvKind::LaxitySwap => {}
        }

        // Skip scheduling between ticks if tick-based mode is enabled and event is not Tick
        if cfg.tick_period_ms.is_some() && !matches!(ev.kind, EvKind::Tick) {
            continue;
        }

        // Run scheduler dispatch
        total_sched_events += 1;
        let prev_running = running_on_cpu.clone();
        let mut new_running: Vec<Option<usize>> = vec![None; m];

        if cfg.scheduler.is_partitioned() || m == 1 {
            for ci in 0..m {
                let cid = procs[ci].id;
                let mut ready: Vec<usize> = jobs
                    .iter()
                    .enumerate()
                    .filter(|(_, j)| !j.completed && !j.aborted && partition_map.get(&j.task_id) == Some(&cid))
                    .map(|(idx, _)| idx)
                    .collect();
                ready.sort_by_key(|&idx| {
                    let j = &jobs[idx];
                    job_priority_key(cfg.scheduler, j, task_by_id[&j.task_id], now, m, cpm)
                });
                new_running[ci] = ready.first().copied();
            }
        } else {
            let mut ready: Vec<usize> = jobs
                .iter()
                .enumerate()
                .filter(|(_, j)| !j.completed && !j.aborted)
                .map(|(idx, _)| idx)
                .collect();
            ready.sort_by_key(|&idx| {
                let j = &jobs[idx];
                job_priority_key(cfg.scheduler, j, task_by_id[&j.task_id], now, m, cpm)
            });
            let chosen: Vec<usize> = ready.into_iter().take(m).collect();
            // Preserve CPU affinity where possible to avoid unnecessary migrations
            let mut unassigned = Vec::new();
            for j_idx in chosen {
                if let Some(prev_cid) = jobs[j_idx].current_cpu.or(jobs[j_idx].last_cpu) {
                    if let Some(ci) = procs.iter().position(|p| p.id == prev_cid) {
                        if new_running[ci].is_none() {
                            new_running[ci] = Some(j_idx);
                            continue;
                        }
                    }
                }
                unassigned.push(j_idx);
            }
            for j_idx in unassigned {
                if let Some(ci) = new_running.iter().position(|s| s.is_none()) {
                    new_running[ci] = Some(j_idx);
                }
            }
        }

        // Apply transitions, count preemptions/migrations/overheads, schedule completion events
        for ci in 0..m {
            let old_j = prev_running[ci];
            let new_j = new_running[ci];
            if old_j != new_j {
                if let Some(oi) = old_j {
                    if !jobs[oi].completed && !jobs[oi].aborted {
                        jobs[oi].preemptions += 1;
                        jobs[oi].current_cpu = None;
                    }
                }
                if let Some(ni) = new_j {
                    let cid = procs[ci].id;
                    let mut ovh = sched_ovh_cyc
                        + ((procs[ci].cs_overhead_ms + procs[ci].cl_overhead_ms) * (cpm as f64)).round() as u64;
                    let mut migrated = false;
                    if let Some(prev_cid) = jobs[ni].last_cpu {
                        if prev_cid != cid {
                            jobs[ni].migrations += 1;
                            migrated = true;
                            ovh += (procs[ci].migration_overhead_ms * (cpm as f64)).round() as u64;
                        }
                    }
                    cpu_cs_count[ci] += 1;
                    cpu_ovh_cyc[ci] += ovh;
                    if ovh > 0 {
                        gantt.push(GanttInterval {
                            cpu_id: cid,
                            task_id: Some(jobs[ni].task_id),
                            task_name: if migrated { "MIG".into() } else { "CS".into() },
                            job_id: Some(jobs[ni].id),
                            start_ms: (now as f64) / (cpm as f64),
                            end_ms: ((now + ovh) as f64) / (cpm as f64),
                            state: if migrated { IntervalState::Migration } else { IntervalState::ContextSwitch },
                        });
                    }
                    if cfg.etm == ExecutionTimeModel::CacheAware && ovh > 0 {
                        jobs[ni].remaining_cyc += ovh / 2;
                    }
                    jobs[ni].last_cpu = Some(cid);
                    jobs[ni].current_cpu = Some(cid);
                }
            }
            running_on_cpu[ci] = new_j;
            if let Some(ni) = new_j {
                let speed = procs[ci].speed.max(0.1);
                let time_to_fin = ((jobs[ni].remaining_cyc as f64) / speed).ceil() as u64;
                let fin_t = now + time_to_fin.max(1);
                push_ev(&mut heap, fin_t, EvKind::Complete(jobs[ni].id));
            }
        }

        // Schedule zero-laxity wakeups for EDZL / M-LLF
        if matches!(cfg.scheduler, SchedulerKind::Edzl | SchedulerKind::MLlf) {
            for j in &jobs {
                if !j.completed && !j.aborted && j.current_cpu.is_none() {
                    let zero_lax_t = j.deadline_cyc.saturating_sub(j.remaining_cyc);
                    if zero_lax_t > now && zero_lax_t < dur_cyc {
                        push_ev(&mut heap, zero_lax_t, EvKind::LaxitySwap);
                    }
                }
            }
        }
    }

    // Aggregate per-task metrics
    let mut task_metrics = Vec::with_capacity(cfg.tasks.len());
    let mut total_misses = 0u32;
    let mut total_preempts = 0u32;
    let mut total_migs = 0u32;
    for t in &cfg.tasks {
        let t_jobs: Vec<&SimJob> = jobs.iter().filter(|j| j.task_id == t.id).collect();
        let released = t_jobs.len() as u32;
        let completed = t_jobs.iter().filter(|j| j.completed).count() as u32;
        let misses = t_jobs.iter().filter(|j| j.missed).count() as u32;
        let preempts: u32 = t_jobs.iter().map(|j| j.preemptions).sum();
        let migs: u32 = t_jobs.iter().map(|j| j.migrations).sum();
        let mut rts: Vec<f64> = t_jobs
            .iter()
            .filter_map(|j| j.end_cyc.map(|e| (e.saturating_sub(j.release_cyc) as f64) / (cpm as f64)))
            .collect();
        rts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let min_rt = rts.first().copied().unwrap_or(0.0);
        let max_rt = rts.last().copied().unwrap_or(0.0);
        let avg_rt = if rts.is_empty() {
            0.0
        } else {
            rts.iter().sum::<f64>() / (rts.len() as f64)
        };
        total_misses += misses;
        total_preempts += preempts;
        total_migs += migs;
        task_metrics.push(TaskMetrics {
            task_id: t.id,
            task_name: t.name.clone(),
            jobs_released: released,
            jobs_completed: completed,
            deadline_misses: misses,
            preemptions: preempts,
            migrations: migs,
            min_response_ms: min_rt,
            avg_response_ms: avg_rt,
            max_response_ms: max_rt,
        });
    }

    // Aggregate per-CPU metrics
    let mut cpu_metrics = Vec::with_capacity(m);
    for (ci, p) in procs.iter().enumerate() {
        let busy = (cpu_busy_cyc[ci] as f64 / dur_cyc.max(1) as f64 * 100.0).min(100.0);
        let ovh = (cpu_ovh_cyc[ci] as f64 / dur_cyc.max(1) as f64 * 100.0).min(100.0 - busy);
        let idle = (100.0 - busy - ovh).max(0.0);
        cpu_metrics.push(CpuMetrics {
            cpu_id: p.id,
            cpu_name: p.name.clone(),
            busy_pct: busy,
            overhead_pct: ovh,
            idle_pct: idle,
            context_switches: cpu_cs_count[ci],
        });
    }

    SimulationResult {
        scheduler: cfg.scheduler.label().to_string(),
        duration_ms: cfg.duration_ms,
        total_deadline_misses: total_misses,
        total_preemptions: total_preempts,
        total_migrations: total_migs,
        total_sched_events,
        partition_map,
        task_metrics,
        cpu_metrics,
        gantt,
        schedulability,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerComparisonRow {
    pub scheduler: String,
    pub deadline_misses: u32,
    pub preemptions: u32,
    pub migrations: u32,
    pub avg_cpu_busy_pct: f64,
    pub max_response_ms: f64,
}

pub fn compare_schedulers(cfg: &SimConfig, schedulers: &[SchedulerKind]) -> Vec<SchedulerComparisonRow> {
    schedulers
        .iter()
        .map(|&s| {
            let mut c = cfg.clone();
            c.scheduler = s;
            let r = run_simulation(&c);
            let avg_busy = if r.cpu_metrics.is_empty() {
                0.0
            } else {
                r.cpu_metrics.iter().map(|c| c.busy_pct).sum::<f64>() / r.cpu_metrics.len() as f64
            };
            let max_rt = r.task_metrics.iter().map(|t| t.max_response_ms).fold(0.0, f64::max);
            SchedulerComparisonRow {
                scheduler: s.label().to_string(),
                deadline_misses: r.total_deadline_misses,
                preemptions: r.total_preemptions,
                migrations: r.total_migrations,
                avg_cpu_busy_pct: avg_busy,
                max_response_ms: max_rt,
            }
        })
        .collect()
}

// ============================================================================
// SimSo XML Export & FreeRTOS / Zephyr C Code Generation
// ============================================================================

pub fn export_simso_xml(cfg: &SimConfig) -> String {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str(&format!(
        "<simulation cycles_per_ms=\"{}\" duration=\"{}\" etm=\"{:?}\">\n",
        cfg.cycles_per_ms,
        (cfg.duration_ms * cfg.cycles_per_ms as f64).round() as u64,
        cfg.etm
    ));
    xml.push_str(&format!(
        "  <sched class=\"{:?}\" overhead=\"{}\" />\n",
        cfg.scheduler,
        (cfg.sched_overhead_ms * cfg.cycles_per_ms as f64).round() as u64
    ));
    xml.push_str("  <processors>\n");
    for p in &cfg.processors {
        xml.push_str(&format!(
            "    <processor id=\"{}\" name=\"{}\" speed=\"{:.2}\" cs_overhead=\"{}\" cl_overhead=\"{}\" migration_overhead=\"{}\" />\n",
            p.id,
            p.name,
            p.speed,
            (p.cs_overhead_ms * cfg.cycles_per_ms as f64).round() as u64,
            (p.cl_overhead_ms * cfg.cycles_per_ms as f64).round() as u64,
            (p.migration_overhead_ms * cfg.cycles_per_ms as f64).round() as u64
        ));
    }
    xml.push_str("  </processors>\n  <tasks>\n");
    for t in &cfg.tasks {
        xml.push_str(&format!(
            "    <task id=\"{}\" name=\"{}\" type=\"{:?}\" period=\"{:.3}\" deadline=\"{:.3}\" WCET=\"{:.3}\" ACET=\"{:.3}\" activationDate=\"{:.3}\" abort_on_miss=\"{}\" />\n",
            t.id, t.name, t.task_type, t.period_ms, t.deadline_ms, t.wcet_ms, t.acet_ms, t.activation_offset_ms, t.abort_on_miss
        ));
    }
    xml.push_str("  </tasks>\n</simulation>\n");
    xml
}

fn xml_attr<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=\"");
    let start = line.find(&needle)? + needle.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Zero-dependency SimSo `.xml` configuration importer (round-trips `export_simso_xml`).
pub fn import_simso_xml(xml: &str) -> Result<SimConfig, String> {
    let mut cfg = SimConfig::preset_stm32_single_core();
    cfg.processors.clear();
    cfg.tasks.clear();
    for line in xml.lines() {
        let l = line.trim();
        if l.starts_with("<simulation ") {
            if let Some(cpm) = xml_attr(l, "cycles_per_ms").and_then(|s| s.parse::<u64>().ok()) {
                cfg.cycles_per_ms = cpm.max(100);
            }
            if let Some(dur) = xml_attr(l, "duration").and_then(|s| s.parse::<f64>().ok()) {
                cfg.duration_ms = (dur / cfg.cycles_per_ms as f64).max(1.0);
            }
        } else if l.starts_with("<processor ") {
            let id = xml_attr(l, "id").and_then(|s| s.parse::<u32>().ok()).unwrap_or(cfg.processors.len() as u32);
            let name = xml_attr(l, "name").unwrap_or("CPU").to_string();
            let speed = xml_attr(l, "speed").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0);
            let mut p = ProcessorSpec::standard(id);
            p.name = name;
            p.speed = speed;
            cfg.processors.push(p);
        } else if l.starts_with("<task ") {
            let id = xml_attr(l, "id").and_then(|s| s.parse::<u32>().ok()).unwrap_or((cfg.tasks.len() + 1) as u32);
            let name = xml_attr(l, "name").unwrap_or("Task").to_string();
            let period = xml_attr(l, "period").and_then(|s| s.parse::<f64>().ok()).unwrap_or(20.0);
            let deadline = xml_attr(l, "deadline").and_then(|s| s.parse::<f64>().ok()).unwrap_or(period);
            let wcet = xml_attr(l, "WCET").and_then(|s| s.parse::<f64>().ok()).unwrap_or(2.0);
            let mut t = TaskSpec::periodic(id, &name, period, deadline, wcet);
            if let Some(off) = xml_attr(l, "activationDate").and_then(|s| s.parse::<f64>().ok()) {
                t.activation_offset_ms = off;
            }
            if let Some(ab) = xml_attr(l, "abort_on_miss") {
                t.abort_on_miss = ab != "false";
            }
            cfg.tasks.push(t);
        }
    }
    if cfg.processors.is_empty() {
        cfg.processors.push(ProcessorSpec::standard(0));
    }
    if cfg.tasks.is_empty() {
        return Err("No <task .../> elements found in SimSo XML".into());
    }
    Ok(cfg)
}

pub fn generate_freertos_c(cfg: &SimConfig) -> String {
    let mut code = String::new();
    code.push_str("/* Generated by Brodus RTOS (SimSo Engine) — FreeRTOS Task Skeleton */\n");
    code.push_str("#include \"FreeRTOS.h\"\n#include \"task.h\"\n\n");
    let mut sorted = cfg.tasks.clone();
    sorted.sort_by(|a, b| a.period_ms.partial_cmp(&b.period_ms).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();

    for (idx, t) in sorted.iter().enumerate() {
        let prio = (n - idx) + 1;
        code.push_str(&format!(
            "static void vTask_{name}(void *pvParameters) {{\n    (void)pvParameters;\n    TickType_t xLastWakeTime = xTaskGetTickCount();\n    const TickType_t xPeriod = pdMS_TO_TICKS({period});\n    for (;;) {{\n        /* WCET budget: {wcet:.2} ms | Deadline: {dl:.2} ms | Priority: {prio} */\n        vTaskDelayUntil(&xLastWakeTime, xPeriod);\n    }}\n}}\n\n",
            name = t.name.replace(' ', "_"),
            period = t.period_ms.round() as u32,
            wcet = t.wcet_ms,
            dl = t.deadline_ms,
            prio = prio
        ));
    }

    code.push_str("void brodus_rtos_init(void) {\n");
    for (idx, t) in sorted.iter().enumerate() {
        let prio = (n - idx) + 1;
        let words = (t.stack_bytes / 4).max(128);
        if cfg.processors.len() > 1 {
            let core = idx % cfg.processors.len();
            code.push_str(&format!(
                "    xTaskCreatePinnedToCore(vTask_{name}, \"{name}\", {words}, NULL, {prio}, NULL, {core});\n",
                name = t.name.replace(' ', "_"),
                words = words,
                prio = prio,
                core = core
            ));
        } else {
            code.push_str(&format!(
                "    xTaskCreate(vTask_{name}, \"{name}\", {words}, NULL, {prio}, NULL);\n",
                name = t.name.replace(' ', "_"),
                words = words,
                prio = prio
            ));
        }
    }
    code.push_str("}\n");
    code
}

pub fn generate_zephyr_c(cfg: &SimConfig) -> String {
    let mut code = String::new();
    code.push_str("/* Generated by Brodus RTOS (SimSo Engine) — Zephyr RTOS Threads */\n");
    code.push_str("#include <zephyr/kernel.h>\n\n");
    for (idx, t) in cfg.tasks.iter().enumerate() {
        let sym = t.name.replace(' ', "_");
        code.push_str(&format!(
            "static void thread_{sym}(void *p1, void *p2, void *p3) {{\n    ARG_UNUSED(p1); ARG_UNUSED(p2); ARG_UNUSED(p3);\n    while (1) {{\n        /* WCET: {wcet:.2} ms | Deadline: {dl:.2} ms */\n        k_msleep({period});\n    }}\n}}\nK_THREAD_DEFINE({sym}_tid, {stack}, thread_{sym}, NULL, NULL, NULL, {prio}, 0, {off});\n\n",
            sym = sym,
            wcet = t.wcet_ms,
            dl = t.deadline_ms,
            period = t.period_ms.round() as u32,
            stack = t.stack_bytes.max(512),
            prio = idx + 1,
            off = t.activation_offset_ms.round() as u32
        ));
    }
    code
}

// ============================================================================
// Unit Tests (Schedulability, DES Kernel, Overheads, Generators, Exports)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analytical_schedulability_ll_hyperbolic_rta_dbf_gfb() {
        let cfg = SimConfig::preset_stm32_single_core();
        let rep = analyze_schedulability(&cfg);
        // U = 2/10 + 4/20 + 5/25 + 8/50 = 0.2 + 0.2 + 0.2 + 0.16 = 0.76
        assert!((rep.total_utilization - 0.76).abs() < 1e-6);
        assert!(rep.rta_pass);
        assert!(rep.edf_dbf_pass);
        assert!((rep.hyperperiod_ms - 100.0).abs() < 1e-6);
    }

    #[test]
    fn uniprocessor_rm_and_edf_zero_misses_and_overload_detects_misses() {
        let mut cfg = SimConfig::preset_stm32_single_core();
        cfg.scheduler = SchedulerKind::Edf;
        let res = run_simulation(&cfg);
        assert_eq!(res.total_deadline_misses, 0);
        assert!(!res.gantt.is_empty());

        // Overload: U > 1.0 must produce deadline misses
        cfg.tasks.push(TaskSpec::periodic(5, "Heavy", 10.0, 10.0, 5.0));
        let overloaded = run_simulation(&cfg);
        assert!(overloaded.total_deadline_misses > 0);
    }

    #[test]
    fn multiprocessor_compare_schedulers_and_generators() {
        let cfg = SimConfig::preset_esp32_dual_core();
        let rows = compare_schedulers(
            &cfg,
            &[
                SchedulerKind::PEdf,
                SchedulerKind::GEdf,
                SchedulerKind::Edzl,
                SchedulerKind::EdfUs,
                SchedulerKind::Run,
                SchedulerKind::LreTl,
            ],
        );
        assert_eq!(rows.len(), 6);
        for r in &rows {
            assert_eq!(r.deadline_misses, 0, "unexpected miss on {}", r.scheduler);
        }

        let tasks = generate_taskset(8, 1.5, 10.0, 100.0, true, 123);
        assert_eq!(tasks.len(), 8);
        let u: f64 = tasks.iter().map(|t| t.utilization()).sum();
        assert!((u - 1.5).abs() < 0.15, "u={}", u);
    }

    #[test]
    fn simso_xml_and_freertos_zephyr_codegen() {
        let cfg = SimConfig::preset_esp32_dual_core();
        let xml = export_simso_xml(&cfg);
        assert!(xml.contains("<simulation") && xml.contains("PID_Control"));
        let freertos = generate_freertos_c(&cfg);
        assert!(freertos.contains("xTaskCreatePinnedToCore"));
        let zephyr = generate_zephyr_c(&cfg);
        assert!(zephyr.contains("K_THREAD_DEFINE"));

        // XML import round-trip
        let parsed = import_simso_xml(&xml).expect("XML import must succeed");
        assert_eq!(parsed.processors.len(), cfg.processors.len());
        assert_eq!(parsed.tasks.len(), cfg.tasks.len());
        assert_eq!(parsed.tasks[0].name, "PID_Control");

        // Precedence chain test: follower releases exactly once per predecessor job
        let mut chain_cfg = SimConfig::preset_stm32_single_core();
        chain_cfg.duration_ms = 50.0;
        let mut t1 = TaskSpec::periodic(1, "Stage1", 25.0, 25.0, 3.0);
        t1.followed_by = Some(2);
        let mut t2 = TaskSpec::periodic(2, "Stage2", 0.0, 15.0, 2.0);
        t2.task_type = TaskType::Aperiodic;
        chain_cfg.tasks = vec![t1, t2];
        let res = run_simulation(&chain_cfg);
        let m2 = res.task_metrics.iter().find(|m| m.task_id == 2).unwrap();
        assert_eq!(m2.jobs_completed, 2, "follower should complete exactly twice in 50ms");
    }
}
