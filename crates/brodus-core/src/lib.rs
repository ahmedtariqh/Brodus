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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub fn pin_count(&self) -> usize {
        match self {
            Self::Ground | Self::Junction => 1,
            Self::BjtNpn | Self::MosfetN | Self::OpAmp | Self::LogicGate => 3,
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
            Self::OpAmp => "Op-Amp",
            Self::Mcu => "Virtual AVR MCU",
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
    pub fn pad_positions(&self) -> Vec<(usize, Point, f64, f64)> {
        if !self.kind.is_physical() {
            return Vec::new();
        }
        let rad = self.board_angle.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let rot = |dx: f64, dy: f64| {
            Point::new(
                self.bx + dx * cos_a - dy * sin_a,
                self.by + dx * sin_a + dy * cos_a,
            )
        };
        match self.kind.pin_count() {
            2 => {
                let pitch = match self.kind {
                    ComponentKind::Resistor | ComponentKind::Diode | ComponentKind::Inductor => {
                        7.62
                    }
                    _ => 2.54,
                };
                vec![
                    (1, rot(-pitch / 2.0, 0.0), 1.7, 0.85),
                    (2, rot(pitch / 2.0, 0.0), 1.7, 0.85),
                ]
            }
            3 => vec![
                (1, rot(-2.54, 0.0), 1.6, 0.8),
                (2, rot(0.0, 0.0), 1.6, 0.8),
                (3, rot(2.54, 0.0), 1.6, 0.8),
            ],
            8 => {
                // Standard DIP-8 footprint (7.62mm row spacing, 2.54mm pin pitch)
                let mut pads = Vec::with_capacity(8);
                for i in 0..4 {
                    let y = (i as f64 - 1.5) * 2.54;
                    pads.push((i + 1, rot(-3.81, y), 1.6, 0.8));
                }
                for i in 0..4 {
                    let y = (1.5 - i as f64) * 2.54;
                    pads.push((i + 5, rot(3.81, y), 1.6, 0.8));
                }
                pads
            }
            _ => Vec::new(),
        }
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
fn default_layers() -> Vec<String> {
    vec!["F.Cu".to_string(), "B.Cu".to_string()]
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
pub fn parse_eng_value(raw: &str) -> Result<f64, CoreError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(CoreError::InvalidValue(raw.to_string()));
    }
    let s = s
        .trim_end_matches("Ohm")
        .trim_end_matches("ohm")
        .trim_end_matches('Ω')
        .trim_end_matches('V')
        .trim_end_matches('A')
        .trim_end_matches('F')
        .trim_end_matches('H')
        .trim_end_matches("Hz")
        .trim();

    let (num_part, mult) = if let Some(n) = s.strip_suffix("Meg").or_else(|| s.strip_suffix('M')) {
        (n, 1e6)
    } else if let Some(n) = s.strip_suffix('G') {
        (n, 1e9)
    } else if let Some(n) = s.strip_suffix('k').or_else(|| s.strip_suffix('K')) {
        (n, 1e3)
    } else if let Some(n) = s.strip_suffix('m') {
        (n, 1e-3)
    } else if let Some(n) = s.strip_suffix('u').or_else(|| s.strip_suffix('µ')) {
        (n, 1e-6)
    } else if let Some(n) = s.strip_suffix('n') {
        (n, 1e-9)
    } else if let Some(n) = s.strip_suffix('p') {
        (n, 1e-12)
    } else {
        (s, 1.0)
    };

    let base: f64 = num_part
        .trim()
        .parse()
        .map_err(|_| CoreError::InvalidValue(raw.to_string()))?;
    Ok(base * mult)
}

impl Project {
    /// Extracts electrical connectivity using union-find over wires and shared ground symbols.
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

        for w in &self.wires {
            union(&mut parent, &w.from, &w.to);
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
        }

        let mut pin_to_net = BTreeMap::new();
        let mut net_to_pins = BTreeMap::new();
        let mut auto_idx = 1usize;

        for (root, pins) in groups {
            let net_name = if gnd_root.as_deref() == Some(root.as_str()) {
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
            net_to_pins.insert(net_name, pins);
        }

        Netlist {
            pin_to_net,
            net_to_pins,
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
        out.push_str(".model DMOD D(IS=1e-14 N=1.0)\n.op\n.tran 10u 5m\n.end\n");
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
                c.id,
                c.kind.display_name(),
                c.value,
                mpn
            ));
        }
        out
    }

    /// Demo 1: RC Low-Pass Pulse Filter (matches Brodus 0.4 example).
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
            rules: DesignRules::default(),
        }
    }

    /// Demo 2: Nonlinear Silicon Diode Forward-Drop Circuit (Newton-Raphson test fixture).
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
            rules: DesignRules::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eng_value_parsing() {
        assert!((parse_eng_value("10k").unwrap() - 10_000.0).abs() < 1e-9);
        assert!((parse_eng_value("4.7u").unwrap() - 4.7e-6).abs() < 1e-12);
        assert!((parse_eng_value("100nF").unwrap() - 1e-7).abs() < 1e-13);
        assert!((parse_eng_value("2.2M").unwrap() - 2.2e6).abs() < 1e-6);
    }

    #[test]
    fn rc_filter_netlist_and_erc_clean() {
        let proj = Project::demo_rc_filter();
        let netlist = proj.build_netlist();
        assert_eq!(netlist.pin_to_net.get("R1:2").map(String::as_str), Some("VOUT"));
        assert_eq!(netlist.pin_to_net.get("C1:1").map(String::as_str), Some("VOUT"));
        assert_eq!(netlist.pin_to_net.get("C1:2").map(String::as_str), Some("GND"));
        assert!(proj.run_erc().is_empty());
        let spice = proj.export_spice();
        assert!(spice.contains("R1 VIN VOUT 1k"));
        let bom = proj.export_bom_csv();
        assert!(bom.contains("RC0805FR-071KL"));
    }
}
