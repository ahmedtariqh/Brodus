use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("Invalid engineering value: {0}")]
    InvalidValue(String),
    #[error("Invalid project: {0}")]
    InvalidProject(String),
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn dist(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ComponentKind {
    #[serde(rename = "R")]
    Resistor,
    #[serde(rename = "C")]
    Capacitor,
    #[serde(rename = "L")]
    Inductor,
    #[serde(rename = "D")]
    Diode,
    #[serde(rename = "Q")]
    BjtNpn,
    #[serde(rename = "M")]
    MosfetN,
    #[serde(rename = "MP")]
    MosfetP,
    #[serde(rename = "LED")]
    Led,
    #[serde(rename = "SW")]
    PushButton,
    #[serde(rename = "U")]
    OpAmp,
    #[serde(rename = "MCU")]
    Mcu,
    #[serde(rename = "GATE")]
    LogicGate,
    #[serde(rename = "V")]
    DcVoltage,
    #[serde(rename = "P")]
    PulseVoltage,
    #[serde(rename = "S")]
    SineVoltage,
    #[serde(rename = "I")]
    DcCurrent,
    #[serde(rename = "J")]
    Connector,
    #[serde(rename = "G")]
    Ground,
    #[serde(rename = "N")]
    Junction,
}

impl ComponentKind {
    pub fn all() -> &'static [ComponentKind] {
        &[
            Self::Resistor,
            Self::Capacitor,
            Self::Inductor,
            Self::Diode,
            Self::BjtNpn,
            Self::MosfetN,
            Self::MosfetP,
            Self::Led,
            Self::PushButton,
            Self::OpAmp,
            Self::Mcu,
            Self::LogicGate,
            Self::DcVoltage,
            Self::PulseVoltage,
            Self::SineVoltage,
            Self::DcCurrent,
            Self::Connector,
            Self::Ground,
            Self::Junction,
        ]
    }

    pub fn prefix(&self) -> &'static str {
        match self {
            Self::Resistor => "R",
            Self::Capacitor => "C",
            Self::Inductor => "L",
            Self::Diode => "D",
            Self::BjtNpn => "Q",
            Self::MosfetN => "M",
            Self::MosfetP => "MP",
            Self::Led => "LED",
            Self::PushButton => "SW",
            Self::OpAmp => "U",
            Self::Mcu => "MCU",
            Self::LogicGate => "G",
            Self::DcVoltage | Self::PulseVoltage | Self::SineVoltage => "V",
            Self::DcCurrent => "I",
            Self::Connector => "J",
            Self::Ground => "GND",
            Self::Junction => "N",
        }
    }

    pub fn default_value(&self) -> &'static str {
        match self {
            Self::Resistor => "1k",
            Self::Capacitor => "100n",
            Self::Inductor => "10u",
            Self::Diode => "1N4148",
            Self::BjtNpn => "2N2222",
            Self::MosfetN => "2N7000",
            Self::MosfetP => "BS250",
            Self::Led => "RED_LED",
            Self::PushButton => "TACT_SW",
            Self::OpAmp => "TL072",
            Self::Mcu => "ATMEGA328P",
            Self::LogicGate => "AND",
            Self::DcVoltage | Self::PulseVoltage | Self::SineVoltage => "5",
            Self::DcCurrent => "1m",
            Self::Connector => "HDR2",
            Self::Ground | Self::Junction => "",
        }
    }

    pub fn pin_count(&self) -> usize {
        match self {
            Self::Ground | Self::Junction => 1,
            Self::BjtNpn | Self::MosfetN | Self::MosfetP | Self::OpAmp | Self::LogicGate => 3,
            Self::Mcu => 8,
            _ => 2,
        }
    }

    pub fn is_physical(&self) -> bool {
        !matches!(
            self,
            Self::DcVoltage
                | Self::PulseVoltage
                | Self::SineVoltage
                | Self::DcCurrent
                | Self::Ground
                | Self::Junction
        )
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Resistor => "Resistor",
            Self::Capacitor => "Capacitor",
            Self::Inductor => "Inductor",
            Self::Diode => "Silicon Diode",
            Self::BjtNpn => "NPN BJT",
            Self::MosfetN => "NMOS MOSFET",
            Self::MosfetP => "PMOS MOSFET",
            Self::Led => "Indicator LED",
            Self::PushButton => "Push Button",
            Self::OpAmp => "Op-Amp",
            Self::Mcu => "Virtual Multi-MCU",
            Self::LogicGate => "Logic Gate",
            Self::DcVoltage => "DC Voltage Source",
            Self::PulseVoltage => "Pulse / PWM Source",
            Self::SineVoltage => "AC Sine Source",
            Self::DcCurrent => "DC Current Source",
            Self::Connector => "Connector",
            Self::Ground => "Ground",
            Self::Junction => "Junction",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Component {
    pub id: String,
    pub kind: ComponentKind,
    #[serde(default)]
    pub value: String,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub angle: f64,
    #[serde(default = "default_board_coord")]
    pub bx: f64,
    #[serde(default = "default_board_coord")]
    pub by: f64,
    #[serde(default, rename = "boardAngle")]
    pub board_angle: f64,
    #[serde(default = "default_sheet")]
    pub sheet: String,
    #[serde(default)]
    pub dnp: bool,
    #[serde(default)]
    pub parameters: BTreeMap<String, String>,
}

fn default_board_coord() -> f64 {
    10.0
}
fn default_sheet() -> String {
    "Main".to_string()
}

impl Component {
    /// Unrotated footprint-local pad offsets `(pin, local_pt, diameter_mm, drill_mm)`.
    /// Used by KiCad export to avoid double-rotating pads inside a rotated footprint.
    pub fn local_pad_offsets(&self) -> Vec<(usize, Point, f64, f64)> {
        if !self.kind.is_physical() {
            return Vec::new();
        }
        match self.kind.pin_count() {
            2 => {
                let pitch = match self.kind {
                    ComponentKind::Resistor | ComponentKind::Diode | ComponentKind::Inductor => {
                        7.62
                    }
                    _ => 2.54,
                };
                vec![
                    (1, Point::new(-pitch / 2.0, 0.0), 1.7, 0.85),
                    (2, Point::new(pitch / 2.0, 0.0), 1.7, 0.85),
                ]
            }
            3 => vec![
                (1, Point::new(-2.54, 0.0), 1.6, 0.8),
                (2, Point::new(0.0, 0.0), 1.6, 0.8),
                (3, Point::new(2.54, 0.0), 1.6, 0.8),
            ],
            8 => {
                let mut pads = Vec::with_capacity(8);
                for i in 0..4 {
                    let y = (i as f64 - 1.5) * 2.54;
                    pads.push((i + 1, Point::new(-3.81, y), 1.6, 0.8));
                }
                for i in 0..4 {
                    let y = (1.5 - i as f64) * 2.54;
                    pads.push((i + 5, Point::new(3.81, y), 1.6, 0.8));
                }
                pads
            }
            _ => Vec::new(),
        }
    }

    /// World-space PCB pad positions `(pin, board_pt, diameter_mm, drill_mm)`.
    pub fn pad_positions(&self) -> Vec<(usize, Point, f64, f64)> {
        let rad = self.board_angle.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        self.local_pad_offsets()
            .into_iter()
            .map(|(pin, loc, dia, drill)| {
                let pt = Point::new(
                    self.bx + loc.x * cos_a - loc.y * sin_a,
                    self.by + loc.x * sin_a + loc.y * cos_a,
                );
                (pin, pt, dia, drill)
            })
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Wire {
    pub from: String, // "R1:1"
    pub to: String,   // "C1:1"
    #[serde(default)]
    pub net: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trace {
    pub net: String,
    pub layer: String,
    pub width: f64,
    pub points: Vec<Point>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Via {
    pub net: String,
    pub x: f64,
    pub y: f64,
    #[serde(default = "default_via_dia")]
    pub diameter: f64,
    #[serde(default = "default_via_drill")]
    pub drill: f64,
}

fn default_via_dia() -> f64 {
    0.8
}
fn default_via_drill() -> f64 {
    0.4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetRule {
    pub name: String,
    #[serde(default, rename = "minWidth")]
    pub min_width: Option<f64>,
    #[serde(default)]
    pub clearance: Option<f64>,
    #[serde(default)]
    pub layer: Option<String>,
    #[serde(default, rename = "diffPair")]
    pub diff_pair: Option<String>,
    #[serde(default, rename = "maxSkew")]
    pub max_skew_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeepoutZone {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub layer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopperZone {
    pub net: String,
    pub layer: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default = "default_zone_clearance")]
    pub clearance: f64,
    #[serde(default = "default_thermal_gap")]
    pub thermal_gap: f64,
    #[serde(default = "default_thermal_spoke")]
    pub thermal_spoke_width: f64,
    #[serde(default)]
    pub hatch_step_mm: Option<f64>,
}

fn default_zone_clearance() -> f64 {
    0.3
}
fn default_thermal_gap() -> f64 {
    0.3
}
fn default_thermal_spoke() -> f64 {
    0.4
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DesignRules {
    #[serde(default)]
    pub nets: Vec<NetRule>,
    #[serde(default)]
    pub keepouts: Vec<KeepoutZone>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    #[serde(default = "default_version")]
    pub version: u32,
    pub title: String,
    #[serde(default = "default_width")]
    pub width: f64,
    #[serde(default = "default_height")]
    pub height: f64,
    #[serde(default = "default_clearance")]
    pub clearance: f64,
    #[serde(default = "default_min_width", rename = "minWidth")]
    pub min_width: f64,
    #[serde(default = "default_layers")]
    pub layers: Vec<String>,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub wires: Vec<Wire>,
    #[serde(default)]
    pub traces: Vec<Trace>,
    #[serde(default)]
    pub vias: Vec<Via>,
    #[serde(default)]
    pub zones: Vec<CopperZone>,
    #[serde(default)]
    pub rules: DesignRules,
}

fn default_version() -> u32 {
    2
}
fn default_width() -> f64 {
    60.0
}
fn default_height() -> f64 {
    40.0
}
fn default_clearance() -> f64 {
    0.2
}
fn default_min_width() -> f64 {
    0.25
}
pub fn default_layers() -> Vec<String> {
    vec!["F.Cu".to_string(), "B.Cu".to_string()]
}
pub fn default_layers_4() -> Vec<String> {
    vec![
        "F.Cu".to_string(),
        "In1.Cu".to_string(),
        "In2.Cu".to_string(),
        "B.Cu".to_string(),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Netlist {
    pub pin_to_net: BTreeMap<String, String>,
    pub net_to_pins: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckFinding {
    pub severity: String, // "error" | "warning"
    pub code: String,
    pub message: String,
}

/// Parses engineering values such as "10k", "4.7u", "100n", "2.2M", "330p", "5V".
/// Rejects malformed repeated units ("10FF"), NaN, and infinity.
pub fn parse_eng_value(raw: &str) -> Result<f64, CoreError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(CoreError::InvalidValue(raw.to_string()));
    }
    // Strip at most ONE trailing unit token (prevents "10FF" / "5VV" acceptance)
    let unit_suffixes = ["Ohm", "ohm", "Hz", "hz", "Ω", "V", "v", "A", "F", "H"];
    let mut s_unit = s;
    for suf in unit_suffixes {
        if let Some(stripped) = s_unit.strip_suffix(suf) {
            s_unit = stripped.trim();
            break;
        }
    }

    let (num_part, mult) = if let Some(n) = s_unit.strip_suffix("Meg").or_else(|| s_unit.strip_suffix('M')) {
        (n, 1e6)
    } else if let Some(n) = s_unit.strip_suffix('T') {
        (n, 1e12)
    } else if let Some(n) = s_unit.strip_suffix('G') {
        (n, 1e9)
    } else if let Some(n) = s_unit.strip_suffix('k').or_else(|| s_unit.strip_suffix('K')) {
        (n, 1e3)
    } else if let Some(n) = s_unit.strip_suffix('m') {
        (n, 1e-3)
    } else if let Some(n) = s_unit.strip_suffix('u').or_else(|| s_unit.strip_suffix('µ')) {
        (n, 1e-6)
    } else if let Some(n) = s_unit.strip_suffix('n') {
        (n, 1e-9)
    } else if let Some(n) = s_unit.strip_suffix('p') {
        (n, 1e-12)
    } else if let Some(n) = s_unit.strip_suffix('f') {
        (n, 1e-15)
    } else {
        (s_unit, 1.0)
    };

    let base: f64 = num_part
        .trim()
        .parse()
        .map_err(|_| CoreError::InvalidValue(raw.to_string()))?;
    let val = base * mult;
    if !val.is_finite() {
        return Err(CoreError::InvalidValue(raw.to_string()));
    }
    Ok(val)
}

impl Project {
    /// Extracts electrical connectivity using union-find over wires, shared ground symbols,
    /// AND shared explicit net labels (so disconnected wires labeled "VCC" merge properly).
    pub fn build_netlist(&self) -> Netlist {
        let mut parent: HashMap<String, String> = HashMap::new();
        let mut explicit_names: HashMap<String, BTreeSet<String>> = HashMap::new();

        for c in &self.components {
            for p in 1..=c.kind.pin_count() {
                let k = format!("{}:{p}", c.id);
                parent.insert(k.clone(), k);
            }
        }

        fn find(parent: &mut HashMap<String, String>, x: &str) -> String {
            let p = parent
                .get(x)
                .cloned()
                .unwrap_or_else(|| x.to_string());
            if p == x {
                return p;
            }
            let root = find(parent, &p);
            parent.insert(x.to_string(), root.clone());
            root
        }

        fn union(parent: &mut HashMap<String, String>, a: &str, b: &str) {
            parent.entry(a.to_string()).or_insert_with(|| a.to_string());
            parent.entry(b.to_string()).or_insert_with(|| b.to_string());
            let ra = find(parent, a);
            let rb = find(parent, b);
            if ra != rb {
                parent.insert(rb, ra);
            }
        }

        // Tie all Ground symbols together
        let grounds: Vec<String> = self
            .components
            .iter()
            .filter(|c| c.kind == ComponentKind::Ground)
            .map(|c| format!("{}:1", c.id))
            .collect();
        for g in grounds.iter().skip(1) {
            union(&mut parent, &grounds[0], g);
        }

        // Union wired endpoints
        for w in &self.wires {
            union(&mut parent, &w.from, &w.to);
        }

        // Union any wires sharing an identical explicit net label (including "GND")
        let mut first_pin_for_label: HashMap<String, String> = HashMap::new();
        for w in &self.wires {
            if let Some(name) = &w.net {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    if trimmed.eq_ignore_ascii_case("GND") {
                        if let Some(g0) = grounds.first() {
                            union(&mut parent, g0, &w.from);
                        }
                    }
                    if let Some(prev_pin) = first_pin_for_label.get(trimmed) {
                        union(&mut parent, prev_pin, &w.from);
                    } else {
                        first_pin_for_label.insert(trimmed.to_string(), w.from.clone());
                    }
                }
            }
        }

        for w in &self.wires {
            if let Some(name) = &w.net {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    let root = find(&mut parent, &w.from);
                    explicit_names
                        .entry(root)
                        .or_default()
                        .insert(trimmed.to_string());
                }
            }
        }

        let gnd_root = grounds.first().map(|g| find(&mut parent, g));
        let keys: Vec<String> = parent.keys().cloned().collect();
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for k in keys {
            let r = find(&mut parent, &k);
            groups.entry(r).or_default().push(k);
        }
        for pins in groups.values_mut() {
            pins.sort();
            pins.dedup();
        }

        let mut pin_to_net = BTreeMap::new();
        let mut net_to_pins: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut auto_idx = 1usize;

        for (root, pins) in groups {
            let is_gnd = gnd_root.as_deref() == Some(root.as_str())
                || explicit_names
                    .get(&root)
                    .map(|s| s.iter().any(|n| n.eq_ignore_ascii_case("GND")))
                    .unwrap_or(false);
            let net_name = if is_gnd {
                "GND".to_string()
            } else if let Some(names) = explicit_names.get(&root) {
                names.iter().next().cloned().unwrap_or_else(|| {
                    let n = format!("N{auto_idx:03}");
                    auto_idx += 1;
                    n
                })
            } else {
                let n = format!("N{auto_idx:03}");
                auto_idx += 1;
                n
            };
            for p in &pins {
                pin_to_net.insert(p.clone(), net_name.clone());
            }
            let entry = net_to_pins.entry(net_name).or_default();
            entry.extend(pins);
            entry.sort();
            entry.dedup();
        }

        Netlist {
            pin_to_net,
            net_to_pins,
        }
    }

    /// Generates the next available reference designator for a component kind.
    pub fn next_refdes(&self, kind: ComponentKind) -> String {
        let pref = kind.prefix();
        let mut n = 1usize;
        loop {
            let cand = format!("{pref}{n}");
            if !self.components.iter().any(|c| c.id == cand) {
                return cand;
            }
            n += 1;
        }
    }

    /// Runs Electrical Rules Check (ERC).
    pub fn run_erc(&self) -> Vec<CheckFinding> {
        let mut findings = Vec::new();
        let netlist = self.build_netlist();

        if !netlist.net_to_pins.contains_key("GND") {
            findings.push(CheckFinding {
                severity: "error".into(),
                code: "ERC_NO_GND".into(),
                message: "Circuit has no Ground (GND) reference node.".into(),
            });
        }

        for (net, pins) in &netlist.net_to_pins {
            if pins.len() == 1 && net != "GND" {
                findings.push(CheckFinding {
                    severity: "warning".into(),
                    code: "ERC_UNCONNECTED_PIN".into(),
                    message: format!("Pin {} is unconnected.", pins[0]),
                });
            }
        }

        for c in &self.components {
            if c.dnp {
                continue;
            }
            if matches!(
                c.kind,
                ComponentKind::DcVoltage
                    | ComponentKind::PulseVoltage
                    | ComponentKind::SineVoltage
            ) {
                let p1 = netlist.pin_to_net.get(&format!("{}:1", c.id));
                let p2 = netlist.pin_to_net.get(&format!("{}:2", c.id));
                if p1.is_some() && p1 == p2 {
                    findings.push(CheckFinding {
                        severity: "error".into(),
                        code: "ERC_SOURCE_SHORT".into(),
                        message: format!("Voltage source {} is shorted across the same net.", c.id),
                    });
                }
            }
        }

        findings
    }

    /// Exports a standard SPICE netlist (.cir).
    pub fn export_spice(&self) -> String {
        let netlist = self.build_netlist();
        let node = |id: &str, pin: usize| -> String {
            match netlist.pin_to_net.get(&format!("{id}:{pin}")).map(String::as_str) {
                Some("GND") | None => "0".to_string(),
                Some(n) => n.to_string(),
            }
        };

        let mut out = format!("* Brodus Rust SPICE Export: {}\n", self.title);
        for c in &self.components {
            if c.dnp {
                continue;
            }
            match c.kind {
                ComponentKind::Resistor | ComponentKind::Capacitor | ComponentKind::Inductor => {
                    out.push_str(&format!(
                        "{} {} {} {}\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2),
                        c.value
                    ));
                }
                ComponentKind::Diode => {
                    out.push_str(&format!(
                        "{} {} {} DMOD\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2)
                    ));
                }
                ComponentKind::Led => {
                    out.push_str(&format!(
                        "D{} {} {} LEDMOD\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2)
                    ));
                }
                ComponentKind::PushButton => {
                    let r_sw = if c.parameters.get("pressed").map(|v| v == "1").unwrap_or(false) {
                        "1"
                    } else {
                        "10Meg"
                    };
                    out.push_str(&format!(
                        "R{} {} {} {}\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2),
                        r_sw
                    ));
                }
                ComponentKind::BjtNpn => {
                    out.push_str(&format!(
                        "{} {} {} {} QNPN\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2),
                        node(&c.id, 3)
                    ));
                }
                ComponentKind::MosfetN => {
                    out.push_str(&format!(
                        "{} {} {} {} {} NMOS\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2),
                        node(&c.id, 3),
                        node(&c.id, 3)
                    ));
                }
                ComponentKind::MosfetP => {
                    out.push_str(&format!(
                        "{} {} {} {} {} PMOS\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2),
                        node(&c.id, 3),
                        node(&c.id, 3)
                    ));
                }
                ComponentKind::OpAmp => {
                    out.push_str(&format!(
                        "E{} {} 0 {} {} 1e5\n",
                        c.id,
                        node(&c.id, 3),
                        node(&c.id, 1),
                        node(&c.id, 2)
                    ));
                }
                ComponentKind::DcVoltage => {
                    out.push_str(&format!(
                        "{} {} {} DC {}\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2),
                        c.value
                    ));
                }
                ComponentKind::PulseVoltage => {
                    out.push_str(&format!(
                        "{} {} {} PULSE(0 {} 100u 1u 1u 450u 1m)\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2),
                        c.value
                    ));
                }
                ComponentKind::SineVoltage => {
                    out.push_str(&format!(
                        "{} {} {} SIN(0 {} 1k)\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2),
                        c.value
                    ));
                }
                ComponentKind::DcCurrent => {
                    out.push_str(&format!(
                        "{} {} {} DC {}\n",
                        c.id,
                        node(&c.id, 1),
                        node(&c.id, 2),
                        c.value
                    ));
                }
                _ => {}
            }
        }
        out.push_str(".model DMOD D(IS=1e-14 N=1.0)\n.model QNPN NPN(IS=1e-14 BF=100)\n.model NMOS NMOS(VTO=1.5 KP=2m)\n.op\n.tran 10u 5m\n.end\n");
        out
    }

    /// Exports Bill of Materials (BOM) CSV omitting DNP parts.
    pub fn export_bom_csv(&self) -> String {
        let mut out = String::from("Designator,Kind,Value,Quantity,MPN\n");
        for c in &self.components {
            if !c.kind.is_physical() || c.dnp {
                continue;
            }
            let mpn = c.parameters.get("MPN").map(String::as_str).unwrap_or("");
            out.push_str(&format!(
                "\"{}\",\"{}\",\"{}\",1,\"{}\"\n",
                c.id.replace('"', "\"\""),
                c.kind.display_name(),
                c.value.replace('"', "\"\""),
                mpn.replace('"', "\"\"")
            ));
        }
        out
    }

    /// Demo 1: RC Low-Pass Pulse Filter.
    pub fn demo_rc_filter() -> Self {
        Self {
            version: 2,
            title: "RC Pulse Filter".into(),
            width: 60.0,
            height: 40.0,
            clearance: 0.2,
            min_width: 0.25,
            layers: default_layers(),
            components: vec![
                Component {
                    id: "V1".into(),
                    kind: ComponentKind::PulseVoltage,
                    value: "5".into(),
                    x: 80.0,
                    y: 160.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 20.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "R1".into(),
                    kind: ComponentKind::Resistor,
                    value: "1k".into(),
                    x: 200.0,
                    y: 120.0,
                    angle: 0.0,
                    bx: 22.0,
                    by: 16.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::from([("MPN".into(), "RC0805FR-071KL".into())]),
                },
                Component {
                    id: "C1".into(),
                    kind: ComponentKind::Capacitor,
                    value: "100n".into(),
                    x: 320.0,
                    y: 160.0,
                    angle: 90.0,
                    bx: 38.0,
                    by: 20.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::from([("MPN".into(), "CL21B104KBCNNNC".into())]),
                },
                Component {
                    id: "G1".into(),
                    kind: ComponentKind::Ground,
                    value: String::new(),
                    x: 200.0,
                    y: 260.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 30.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
            ],
            wires: vec![
                Wire {
                    from: "V1:1".into(),
                    to: "R1:1".into(),
                    net: Some("VIN".into()),
                },
                Wire {
                    from: "R1:2".into(),
                    to: "C1:1".into(),
                    net: Some("VOUT".into()),
                },
                Wire {
                    from: "V1:2".into(),
                    to: "G1:1".into(),
                    net: Some("GND".into()),
                },
                Wire {
                    from: "C1:2".into(),
                    to: "G1:1".into(),
                    net: Some("GND".into()),
                },
            ],
            traces: vec![],
            vias: vec![],
            zones: vec![],
            rules: DesignRules::default(),
        }
    }

    /// Demo 2: Nonlinear Silicon Diode Forward-Drop Circuit.
    pub fn demo_diode_rectifier() -> Self {
        Self {
            version: 2,
            title: "Silicon Diode Circuit".into(),
            width: 60.0,
            height: 40.0,
            clearance: 0.2,
            min_width: 0.25,
            layers: default_layers(),
            components: vec![
                Component {
                    id: "V1".into(),
                    kind: ComponentKind::DcVoltage,
                    value: "5".into(),
                    x: 80.0,
                    y: 160.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 20.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "R1".into(),
                    kind: ComponentKind::Resistor,
                    value: "1k".into(),
                    x: 200.0,
                    y: 120.0,
                    angle: 0.0,
                    bx: 22.0,
                    by: 16.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "D1".into(),
                    kind: ComponentKind::Diode,
                    value: "1N4148".into(),
                    x: 320.0,
                    y: 160.0,
                    angle: 90.0,
                    bx: 38.0,
                    by: 20.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "G1".into(),
                    kind: ComponentKind::Ground,
                    value: String::new(),
                    x: 200.0,
                    y: 260.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 30.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
            ],
            wires: vec![
                Wire {
                    from: "V1:1".into(),
                    to: "R1:1".into(),
                    net: Some("VCC".into()),
                },
                Wire {
                    from: "R1:2".into(),
                    to: "D1:1".into(),
                    net: Some("VD".into()),
                },
                Wire {
                    from: "D1:2".into(),
                    to: "G1:1".into(),
                    net: Some("GND".into()),
                },
                Wire {
                    from: "V1:2".into(),
                    to: "G1:1".into(),
                    net: Some("GND".into()),
                },
            ],
            traces: vec![],
            vias: vec![],
            zones: vec![],
            rules: DesignRules::default(),
        }
    }

    /// Demo 3: Inverting Op-Amp Amplifier (-10x gain, V_in = 0.2V -> V_out = -2.0V).
    pub fn demo_opamp_inverter() -> Self {
        Self {
            version: 2,
            title: "Inverting Op-Amp (-10x)".into(),
            width: 70.0,
            height: 45.0,
            clearance: 0.2,
            min_width: 0.25,
            layers: default_layers_4(),
            components: vec![
                Component {
                    id: "V1".into(),
                    kind: ComponentKind::DcVoltage,
                    value: "0.2".into(),
                    x: 60.0,
                    y: 160.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 20.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "R1".into(),
                    kind: ComponentKind::Resistor,
                    value: "1k".into(),
                    x: 160.0,
                    y: 160.0,
                    angle: 0.0,
                    bx: 22.0,
                    by: 20.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "R2".into(),
                    kind: ComponentKind::Resistor,
                    value: "10k".into(),
                    x: 280.0,
                    y: 90.0,
                    angle: 0.0,
                    bx: 35.0,
                    by: 12.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "U1".into(),
                    kind: ComponentKind::OpAmp,
                    value: "TL072".into(),
                    x: 280.0,
                    y: 170.0,
                    angle: 0.0,
                    bx: 35.0,
                    by: 25.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::from([("vrail".into(), "15".into())]),
                },
                Component {
                    id: "G1".into(),
                    kind: ComponentKind::Ground,
                    value: String::new(),
                    x: 180.0,
                    y: 260.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 35.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
            ],
            wires: vec![
                Wire { from: "V1:1".into(), to: "R1:1".into(), net: Some("VIN".into()) },
                Wire { from: "R1:2".into(), to: "U1:2".into(), net: Some("VINV".into()) },
                Wire { from: "R2:1".into(), to: "U1:2".into(), net: Some("VINV".into()) },
                Wire { from: "R2:2".into(), to: "U1:3".into(), net: Some("VOUT".into()) },
                Wire { from: "U1:1".into(), to: "G1:1".into(), net: Some("GND".into()) },
                Wire { from: "V1:2".into(), to: "G1:1".into(), net: Some("GND".into()) },
            ],
            traces: vec![],
            vias: vec![],
            zones: vec![],
            rules: DesignRules::default(),
        }
    }

    /// Demo 4: Mixed-Signal Virtual AVR MCU driving an RC load with feedback on PB1.
    pub fn demo_mcu_blink_rc() -> Self {
        Self {
            version: 2,
            title: "AVR MCU Mixed-Signal RC".into(),
            width: 70.0,
            height: 45.0,
            clearance: 0.2,
            min_width: 0.25,
            layers: default_layers_4(),
            components: vec![
                Component {
                    id: "MCU1".into(),
                    kind: ComponentKind::Mcu,
                    value: "ATMEGA328P".into(),
                    x: 100.0,
                    y: 160.0,
                    angle: 0.0,
                    bx: 18.0,
                    by: 22.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "R1".into(),
                    kind: ComponentKind::Resistor,
                    value: "1k".into(),
                    x: 240.0,
                    y: 140.0,
                    angle: 0.0,
                    bx: 36.0,
                    by: 18.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "C1".into(),
                    kind: ComponentKind::Capacitor,
                    value: "100n".into(),
                    x: 340.0,
                    y: 180.0,
                    angle: 90.0,
                    bx: 50.0,
                    by: 22.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "G1".into(),
                    kind: ComponentKind::Ground,
                    value: String::new(),
                    x: 240.0,
                    y: 260.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 35.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
            ],
            wires: vec![
                Wire { from: "MCU1:1".into(), to: "R1:1".into(), net: Some("PB0_OUT".into()) },
                Wire { from: "R1:2".into(), to: "C1:1".into(), net: Some("RC_NODE".into()) },
                Wire { from: "MCU1:2".into(), to: "C1:1".into(), net: Some("RC_NODE".into()) },
                Wire { from: "C1:2".into(), to: "G1:1".into(), net: Some("GND".into()) },
            ],
            traces: vec![],
            vias: vec![],
            zones: vec![],
            rules: DesignRules::default(),
        }
    }
    /// Demo 5: Live 3D Multi-MCU Board (MCU + LED + RC Filter + Tactile Push Button + Pre-routed PCB).
    pub fn demo_mcu_3d_live() -> Self {
        Self {
            version: 2,
            title: "Multi-MCU Live 3D Board".into(),
            width: 80.0,
            height: 50.0,
            clearance: 0.25,
            min_width: 0.25,
            layers: default_layers_4(),
            components: vec![
                Component {
                    id: "MCU1".into(),
                    kind: ComponentKind::Mcu,
                    value: "ATMEGA328P".into(),
                    x: 110.0,
                    y: 170.0,
                    angle: 0.0,
                    bx: 22.0,
                    by: 25.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::from([("arch".into(), "avr8".into())]),
                },
                Component {
                    id: "R1".into(),
                    kind: ComponentKind::Resistor,
                    value: "220".into(),
                    x: 240.0,
                    y: 120.0,
                    angle: 0.0,
                    bx: 42.0,
                    by: 14.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "LED1".into(),
                    kind: ComponentKind::Led,
                    value: "RED_LED".into(),
                    x: 340.0,
                    y: 120.0,
                    angle: 0.0,
                    bx: 60.0,
                    by: 14.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::from([("color".into(), "red".into()), ("vf".into(), "1.8".into())]),
                },
                Component {
                    id: "R2".into(),
                    kind: ComponentKind::Resistor,
                    value: "1k".into(),
                    x: 240.0,
                    y: 210.0,
                    angle: 0.0,
                    bx: 42.0,
                    by: 26.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "C1".into(),
                    kind: ComponentKind::Capacitor,
                    value: "100n".into(),
                    x: 340.0,
                    y: 230.0,
                    angle: 90.0,
                    bx: 60.0,
                    by: 26.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "SW1".into(),
                    kind: ComponentKind::PushButton,
                    value: "BTN_PB1".into(),
                    x: 240.0,
                    y: 300.0,
                    angle: 0.0,
                    bx: 42.0,
                    by: 38.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::from([("mcu_bit".into(), "1".into())]),
                },
                Component {
                    id: "G1".into(),
                    kind: ComponentKind::Ground,
                    value: String::new(),
                    x: 340.0,
                    y: 320.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 42.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
            ],
            wires: vec![
                Wire { from: "MCU1:1".into(), to: "R1:1".into(), net: Some("PB0_OUT".into()) },
                Wire { from: "MCU1:1".into(), to: "R2:1".into(), net: Some("PB0_OUT".into()) },
                Wire { from: "R1:2".into(), to: "LED1:1".into(), net: Some("LED_ANODE".into()) },
                Wire { from: "LED1:2".into(), to: "G1:1".into(), net: Some("GND".into()) },
                Wire { from: "R2:2".into(), to: "C1:1".into(), net: Some("RC_NODE".into()) },
                Wire { from: "C1:2".into(), to: "G1:1".into(), net: Some("GND".into()) },
                Wire { from: "MCU1:2".into(), to: "SW1:1".into(), net: Some("PB1_BTN".into()) },
                Wire { from: "SW1:2".into(), to: "G1:1".into(), net: Some("GND".into()) },
            ],
            traces: vec![
                Trace {
                    net: "PB0_OUT".into(),
                    layer: "F.Cu".into(),
                    width: 0.5,
                    points: vec![Point::new(18.19, 21.19), Point::new(28.0, 14.0), Point::new(38.19, 14.0)],
                },
                Trace {
                    net: "PB0_OUT".into(),
                    layer: "F.Cu".into(),
                    width: 0.45,
                    points: vec![Point::new(28.0, 14.0), Point::new(32.0, 26.0), Point::new(38.19, 26.0)],
                },
                Trace {
                    net: "LED_ANODE".into(),
                    layer: "F.Cu".into(),
                    width: 0.5,
                    points: vec![Point::new(45.81, 14.0), Point::new(58.73, 14.0)],
                },
                Trace {
                    net: "RC_NODE".into(),
                    layer: "F.Cu".into(),
                    width: 0.4,
                    points: vec![Point::new(45.81, 26.0), Point::new(58.73, 26.0)],
                },
                Trace {
                    net: "PB1_BTN".into(),
                    layer: "F.Cu".into(),
                    width: 0.4,
                    points: vec![Point::new(18.19, 23.73), Point::new(28.0, 38.0), Point::new(40.73, 38.0)],
                },
                Trace {
                    net: "GND".into(),
                    layer: "B.Cu".into(),
                    width: 0.6,
                    points: vec![Point::new(61.27, 14.0), Point::new(61.27, 26.0), Point::new(43.27, 38.0)],
                },
            ],
            vias: vec![],
            zones: vec![],
            rules: DesignRules::default(),
        }
    }

    /// Demo 6: Complementary CMOS / NMOS Switch Circuit (Level-1 MOSFET test fixture).
    pub fn demo_mosfet_switch() -> Self {
        Self {
            version: 2,
            title: "NMOS Common-Source Switch".into(),
            width: 60.0,
            height: 40.0,
            clearance: 0.25,
            min_width: 0.25,
            layers: default_layers_4(),
            components: vec![
                Component {
                    id: "VDD".into(),
                    kind: ComponentKind::DcVoltage,
                    value: "5".into(),
                    x: 80.0,
                    y: 120.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 10.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "VG".into(),
                    kind: ComponentKind::DcVoltage,
                    value: "3.3".into(),
                    x: 80.0,
                    y: 220.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 25.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "RD".into(),
                    kind: ComponentKind::Resistor,
                    value: "1k".into(),
                    x: 240.0,
                    y: 120.0,
                    angle: 0.0,
                    bx: 30.0,
                    by: 14.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
                Component {
                    id: "M1".into(),
                    kind: ComponentKind::MosfetN,
                    value: "2N7000".into(),
                    x: 240.0,
                    y: 220.0,
                    angle: 0.0,
                    bx: 30.0,
                    by: 26.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::from([("vto".into(), "1.5".into()), ("kp".into(), "0.02".into())]),
                },
                Component {
                    id: "G1".into(),
                    kind: ComponentKind::Ground,
                    value: String::new(),
                    x: 240.0,
                    y: 310.0,
                    angle: 0.0,
                    bx: 10.0,
                    by: 35.0,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: BTreeMap::new(),
                },
            ],
            wires: vec![
                Wire { from: "VDD:1".into(), to: "RD:1".into(), net: Some("VDD".into()) },
                Wire { from: "RD:2".into(), to: "M1:1".into(), net: Some("VDRAIN".into()) },
                Wire { from: "VG:1".into(), to: "M1:2".into(), net: Some("VGATE".into()) },
                Wire { from: "M1:3".into(), to: "G1:1".into(), net: Some("GND".into()) },
                Wire { from: "VDD:2".into(), to: "G1:1".into(), net: Some("GND".into()) },
                Wire { from: "VG:2".into(), to: "G1:1".into(), net: Some("GND".into()) },
            ],
            traces: vec![],
            vias: vec![],
            zones: vec![],
            rules: DesignRules::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eng_value_parsing_and_rejection() {
        assert!((parse_eng_value("10k").unwrap() - 10_000.0).abs() < 1e-6);
        assert!((parse_eng_value("100nF").unwrap() - 100e-9).abs() < 1e-15);
        assert!((parse_eng_value("4.7u").unwrap() - 4.7e-6).abs() < 1e-12);
        assert!((parse_eng_value("2.2M").unwrap() - 2.2e6).abs() < 1e-3);
        assert!(parse_eng_value("10FF").is_err());
        assert!(parse_eng_value("NaN").is_err());
        assert!(parse_eng_value("inf").is_err());
    }

    #[test]
    fn netlist_merges_disconnected_wires_with_same_label() {
        let mut proj = Project::demo_rc_filter();
        proj.components.push(Component {
            id: "R2".into(),
            kind: ComponentKind::Resistor,
            value: "2k".into(),
            x: 400.0,
            y: 120.0,
            angle: 0.0,
            bx: 48.0,
            by: 16.0,
            board_angle: 0.0,
            sheet: "Main".into(),
            dnp: false,
            parameters: BTreeMap::new(),
        });
        proj.wires.push(Wire {
            from: "R2:1".into(),
            to: "R2:2".into(),
            net: Some("VIN".into()),
        });
        let nl = proj.build_netlist();
        assert_eq!(nl.net_to_pins["VIN"].len(), 4);
    }

    #[test]
    fn local_pad_offsets_unrotated_for_kicad() {
        let mut c = Project::demo_rc_filter().components[1].clone();
        c.board_angle = 90.0;
        let loc = c.local_pad_offsets();
        assert!((loc[0].1.x - (-3.81)).abs() < 1e-6);
        assert!(loc[0].1.y.abs() < 1e-6);
        let world = c.pad_positions();
        assert!((world[0].1.x - c.bx).abs() < 1e-6);
        assert!((world[0].1.y - (c.by - 3.81)).abs() < 1e-6);
    }
}
