//! SPICE `.cir` / `.subckt` Netlist Importer with Recursive Flattening.
//!
//! Supports `R`, `C`, `L`, `D`, `Q`, `M` (NMOS/PMOS), `V`, `I`, `.SUBCKT`/`.ENDS`,
//! `X` subcircuit instantiations (cycle-guarded up to depth 32), `*` comments,
//! and `+` line continuations.

use brodus_core::{Component, ComponentKind, DesignRules, Project, Wire};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

const MAX_SUBCKT_DEPTH: usize = 32;

#[derive(Debug, Clone)]
struct SubcktDef {
    ports: Vec<String>,
    body: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpiceImportSummary {
    pub project: Project,
    pub components_added: usize,
    pub wires_added: usize,
    pub subckts: Vec<String>,
}

fn preprocess_lines(spice: &str) -> Vec<String> {
    let mut joined: Vec<String> = Vec::new();
    for raw in spice.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('*') {
            continue;
        }
        // Strip inline ';' comments
        let clean = trimmed.split(';').next().unwrap_or("").trim();
        if clean.is_empty() {
            continue;
        }
        if let Some(rest) = clean.strip_prefix('+') {
            if let Some(prev) = joined.last_mut() {
                prev.push(' ');
                prev.push_str(rest.trim());
            }
        } else {
            joined.push(clean.to_string());
        }
    }
    joined
}

fn is_ground(net: &str) -> bool {
    net == "0" || net.eq_ignore_ascii_case("GND")
}

fn map_node(raw: &str, prefix: &str, port_map: &HashMap<String, String>) -> String {
    if is_ground(raw) {
        return "GND".to_string();
    }
    if let Some(mapped) = port_map.get(&raw.to_ascii_uppercase()) {
        return mapped.clone();
    }
    if prefix.is_empty() {
        raw.to_string()
    } else {
        format!("{prefix}_{raw}")
    }
}

fn parse_kv_params(tokens: &[&str]) -> BTreeMap<String, String> {
    let mut params = BTreeMap::new();
    for tok in tokens {
        if let Some((k, v)) = tok.split_once('=') {
            params.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    params
}

fn expand_lines(
    lines: &[String],
    subckts: &HashMap<String, SubcktDef>,
    prefix: &str,
    port_map: &HashMap<String, String>,
    depth: usize,
    out_components: &mut Vec<Component>,
    pin_nets: &mut Vec<(String, String)>,
) -> Result<(), String> {
    if depth > MAX_SUBCKT_DEPTH {
        return Err("SPICE .subckt recursion depth exceeded (possible cyclic definition)".into());
    }

    for line in lines {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let head = tokens[0];
        if head.starts_with('.') {
            continue;
        }
        let first_char = head.chars().next().unwrap_or(' ').to_ascii_uppercase();
        let comp_id = if prefix.is_empty() {
            head.to_string()
        } else {
            format!("{prefix}_{head}")
        };

        let idx = out_components.len();
        let col = (idx % 4) as f64;
        let row = (idx / 4) as f64;
        let x = 90.0 + col * 110.0;
        let y = 90.0 + row * 80.0;
        let bx = 12.0 + col * 14.0;
        let by = 12.0 + row * 12.0;

        match first_char {
            'R' | 'C' | 'L' => {
                if tokens.len() < 4 {
                    return Err(format!("Malformed passive element: '{line}'"));
                }
                let kind = match first_char {
                    'R' => ComponentKind::Resistor,
                    'C' => ComponentKind::Capacitor,
                    _ => ComponentKind::Inductor,
                };
                let n1 = map_node(tokens[1], prefix, port_map);
                let n2 = map_node(tokens[2], prefix, port_map);
                out_components.push(Component {
                    id: comp_id.clone(),
                    kind,
                    value: tokens[3].to_string(),
                    x,
                    y,
                    angle: 0.0,
                    bx,
                    by,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: parse_kv_params(&tokens[4..]),
                });
                pin_nets.push((format!("{comp_id}:1"), n1));
                pin_nets.push((format!("{comp_id}:2"), n2));
            }
            'D' => {
                if tokens.len() < 4 {
                    return Err(format!("Malformed diode element: '{line}'"));
                }
                let n1 = map_node(tokens[1], prefix, port_map);
                let n2 = map_node(tokens[2], prefix, port_map);
                let is_led = tokens[3].to_ascii_uppercase().contains("LED");
                out_components.push(Component {
                    id: comp_id.clone(),
                    kind: if is_led {
                        ComponentKind::Led
                    } else {
                        ComponentKind::Diode
                    },
                    value: tokens[3].to_string(),
                    x,
                    y,
                    angle: 0.0,
                    bx,
                    by,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: parse_kv_params(&tokens[4..]),
                });
                pin_nets.push((format!("{comp_id}:1"), n1));
                pin_nets.push((format!("{comp_id}:2"), n2));
            }
            'Q' => {
                if tokens.len() < 5 {
                    return Err(format!("Malformed BJT element: '{line}'"));
                }
                let nc = map_node(tokens[1], prefix, port_map);
                let nb = map_node(tokens[2], prefix, port_map);
                let ne = map_node(tokens[3], prefix, port_map);
                out_components.push(Component {
                    id: comp_id.clone(),
                    kind: ComponentKind::BjtNpn,
                    value: tokens[4].to_string(),
                    x,
                    y,
                    angle: 0.0,
                    bx,
                    by,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: parse_kv_params(&tokens[5..]),
                });
                pin_nets.push((format!("{comp_id}:1"), nc));
                pin_nets.push((format!("{comp_id}:2"), nb));
                pin_nets.push((format!("{comp_id}:3"), ne));
            }
            'M' => {
                // M<name> D G S [B] <model> [W=.. L=.. VTO=.. KP=..]
                if tokens.len() < 5 {
                    return Err(format!("Malformed MOSFET element: '{line}'"));
                }
                let nd = map_node(tokens[1], prefix, port_map);
                let ng = map_node(tokens[2], prefix, port_map);
                let ns = map_node(tokens[3], prefix, port_map);
                // Detect 4-terminal (D G S B model) vs 3-terminal (D G S model)
                let (model, param_start) = if tokens.len() >= 6 && !tokens[5].contains('=') {
                    (tokens[5], 6)
                } else {
                    (tokens[4], 5)
                };
                let is_pmos = model.to_ascii_uppercase().contains("PMOS")
                    || model.to_ascii_uppercase().starts_with("BS250")
                    || model.to_ascii_uppercase().starts_with("IRF9");
                out_components.push(Component {
                    id: comp_id.clone(),
                    kind: if is_pmos {
                        ComponentKind::MosfetP
                    } else {
                        ComponentKind::MosfetN
                    },
                    value: model.to_string(),
                    x,
                    y,
                    angle: 0.0,
                    bx,
                    by,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: parse_kv_params(&tokens[param_start..]),
                });
                pin_nets.push((format!("{comp_id}:1"), nd));
                pin_nets.push((format!("{comp_id}:2"), ng));
                pin_nets.push((format!("{comp_id}:3"), ns));
            }
            'V' | 'I' => {
                if tokens.len() < 4 {
                    return Err(format!("Malformed source element: '{line}'"));
                }
                let n1 = map_node(tokens[1], prefix, port_map);
                let n2 = map_node(tokens[2], prefix, port_map);
                let mut val = tokens[3].to_string();
                if val.eq_ignore_ascii_case("DC") && tokens.len() >= 5 {
                    val = tokens[4].to_string();
                }
                let kind = if first_char == 'I' {
                    ComponentKind::DcCurrent
                } else if tokens.iter().any(|t| t.to_ascii_uppercase().starts_with("SIN")) {
                    ComponentKind::SineVoltage
                } else if tokens.iter().any(|t| t.to_ascii_uppercase().starts_with("PULSE")) {
                    ComponentKind::PulseVoltage
                } else {
                    ComponentKind::DcVoltage
                };
                out_components.push(Component {
                    id: comp_id.clone(),
                    kind,
                    value: val,
                    x,
                    y,
                    angle: 0.0,
                    bx,
                    by,
                    board_angle: 0.0,
                    sheet: "Main".into(),
                    dnp: false,
                    parameters: parse_kv_params(&tokens[4..]),
                });
                pin_nets.push((format!("{comp_id}:1"), n1));
                pin_nets.push((format!("{comp_id}:2"), n2));
            }
            'X' => {
                // X<name> node1 node2 ... subckt_name [params...]
                let non_kv: Vec<&str> = tokens[1..]
                    .iter()
                    .copied()
                    .take_while(|t| !t.contains('='))
                    .collect();
                if non_kv.len() < 2 {
                    return Err(format!("Malformed subcircuit instance: '{line}'"));
                }
                let sub_name = non_kv[non_kv.len() - 1].to_ascii_uppercase();
                let actual_nodes = &non_kv[..non_kv.len() - 1];
                let def = subckts
                    .get(&sub_name)
                    .ok_or_else(|| format!("Undefined .subckt '{sub_name}' in '{line}'"))?;
                if def.ports.len() != actual_nodes.len() {
                    return Err(format!(
                        "Subcircuit '{sub_name}' expects {} ports, got {}",
                        def.ports.len(),
                        actual_nodes.len()
                    ));
                }
                let mut child_map = HashMap::new();
                for (formal, actual) in def.ports.iter().zip(actual_nodes.iter()) {
                    let resolved = map_node(actual, prefix, port_map);
                    child_map.insert(formal.to_ascii_uppercase(), resolved);
                }
                expand_lines(
                    &def.body,
                    subckts,
                    &comp_id,
                    &child_map,
                    depth + 1,
                    out_components,
                    pin_nets,
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Parse a SPICE `.cir` / `.subckt` netlist into a ready-to-simulate Brodus `Project`.
pub fn parse_spice_netlist(spice: &str) -> Result<SpiceImportSummary, String> {
    let lines = preprocess_lines(spice);
    if lines.is_empty() {
        return Err("SPICE netlist is empty".into());
    }

    let mut subckts: HashMap<String, SubcktDef> = HashMap::new();
    let mut top_lines: Vec<String> = Vec::new();
    let mut current_sub: Option<(String, SubcktDef)> = None;

    for line in lines {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let kw = tokens[0].to_ascii_uppercase();
        if kw == ".SUBCKT" {
            if tokens.len() < 3 {
                return Err(format!("Malformed .SUBCKT header: '{line}'"));
            }
            let name = tokens[1].to_ascii_uppercase();
            let ports: Vec<String> = tokens[2..]
                .iter()
                .take_while(|t| !t.contains('='))
                .map(|s| (*s).to_string())
                .collect();
            current_sub = Some((
                name,
                SubcktDef {
                    ports,
                    body: Vec::new(),
                },
            ));
        } else if kw == ".ENDS" {
            if let Some((name, def)) = current_sub.take() {
                subckts.insert(name, def);
            }
        } else if let Some((_, ref mut def)) = current_sub {
            def.body.push(line);
        } else {
            top_lines.push(line);
        }
    }

    let mut components = Vec::new();
    let mut pin_nets: Vec<(String, String)> = Vec::new();
    expand_lines(
        &top_lines,
        &subckts,
        "",
        &HashMap::new(),
        0,
        &mut components,
        &mut pin_nets,
    )?;

    if components.is_empty() {
        return Err("No circuit elements found in SPICE netlist".into());
    }

    // Add Ground symbol if any pin connects to GND
    let has_gnd = pin_nets.iter().any(|(_, n)| n == "GND");
    if has_gnd {
        components.push(Component {
            id: "G1".into(),
            kind: ComponentKind::Ground,
            value: String::new(),
            x: 90.0,
            y: 340.0,
            angle: 0.0,
            bx: 10.0,
            by: 36.0,
            board_angle: 0.0,
            sheet: "Main".into(),
            dnp: false,
            parameters: BTreeMap::new(),
        });
        pin_nets.push(("G1:1".into(), "GND".into()));
    }

    // Group pins by net and emit daisy-chained wires
    let mut net_groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (pin, net) in pin_nets {
        net_groups.entry(net).or_default().push(pin);
    }
    let mut wires = Vec::new();
    for (net, pins) in net_groups {
        for pair in pins.windows(2) {
            wires.push(Wire {
                from: pair[0].clone(),
                to: pair[1].clone(),
                net: Some(net.clone()),
            });
        }
    }

    let comp_count = components.len();
    let wire_count = wires.len();
    let mut sub_names: Vec<String> = subckts.keys().cloned().collect();
    sub_names.sort();

    let project = Project {
        version: 2,
        title: "Imported SPICE Netlist".into(),
        width: 80.0,
        height: 50.0,
        clearance: 0.25,
        min_width: 0.25,
        layers: brodus_core::default_layers_4(),
        components,
        wires,
        traces: vec![],
        vias: vec![],
        zones: vec![],
        rules: DesignRules::default(),
    };

    Ok(SpiceImportSummary {
        project,
        components_added: comp_count,
        wires_added: wire_count,
        subckts: sub_names,
    })
}
