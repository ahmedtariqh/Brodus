use brodus_core::{Component, ComponentKind, CopperZone, Project, Wire};
use brodus_pcb::{
    autoroute_project, export_centroid_csv, export_excellon_drill, export_gerber_layer,
    export_kicad_pcb, generate_zone_fill, run_drc,
};
use brodus_sim::mcu::McuCore;
use brodus_sim::{
    simulate_ac, simulate_dc, simulate_dc_sweep, simulate_mixed_signal, simulate_transient,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};

struct McpState {
    project: Project,
}

impl Default for McpState {
    fn default() -> Self {
        Self {
            project: Project::demo_rc_filter(),
        }
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "catalog",
            "description": "Lists supported Brodus Rust EDA component kinds and built-in golden demo projects.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "project_load_demo",
            "description": "Loads a built-in golden demo project ('rc_filter', 'diode_rectifier', 'opamp_inverter', or 'mcu_blink_rc').",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "demo": { "type": "string", "enum": ["rc_filter", "diode_rectifier", "opamp_inverter", "mcu_blink_rc"] }
                },
                "required": ["demo"]
            }
        },
        {
            "name": "project_set",
            "description": "Replaces the active EDA project with a JSON Project payload.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "object" } },
                "required": ["project"]
            }
        },
        {
            "name": "project_inspect",
            "description": "Returns the active project, netlist, and summary counts.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "component_add",
            "description": "Adds a new component to both the schematic and PCB layout.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "kind": { "type": "string" },
                    "value": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "bx": { "type": "number" },
                    "by": { "type": "number" }
                },
                "required": ["id", "kind", "x", "y"]
            }
        },
        {
            "name": "component_move",
            "description": "Moves or rotates an existing component on schematic and/or PCB.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "angle": { "type": "number" },
                    "bx": { "type": "number" },
                    "by": { "type": "number" },
                    "boardAngle": { "type": "number" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "wire_add",
            "description": "Connects two component pins ('REF:PIN') with an optional net label.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "from": { "type": "string" },
                    "to": { "type": "string" },
                    "net": { "type": "string" }
                },
                "required": ["from", "to"]
            }
        },
        {
            "name": "design_erc",
            "description": "Runs Electrical Rules Check (ERC) on the active schematic.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "design_drc",
            "description": "Runs geometric PCB Design Rules Check (DRC) on the active board.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "design_autoroute",
            "description": "Runs the multi-layer 3D A* autorouter on the active PCB.",
            "inputSchema": {
                "type": "object",
                "properties": { "grid_mm": { "type": "number", "default": 1.0 } }
            }
        },
        {
            "name": "pcb_copper_pour",
            "description": "Generates a copper pour / GND zone fill with thermal reliefs on a specified layer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "net": { "type": "string", "default": "GND" },
                    "layer": { "type": "string", "default": "B.Cu" },
                    "clearance_mm": { "type": "number", "default": 0.3 },
                    "grid_mm": { "type": "number", "default": 1.0 }
                }
            }
        },
        {
            "name": "sim_dc",
            "description": "Runs nonlinear Newton-Raphson DC operating-point SPICE simulation.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "sim_transient",
            "description": "Runs nonlinear Backward-Euler transient SPICE simulation.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "step_s": { "type": "number", "default": 0.00001 },
                    "duration_s": { "type": "number", "default": 0.002 }
                }
            }
        },
        {
            "name": "sim_ac",
            "description": "Runs small-signal AC logarithmic frequency sweep linearized around DC bias.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "start_hz": { "type": "number", "default": 10.0 },
                    "stop_hz": { "type": "number", "default": 100000.0 },
                    "points": { "type": "integer", "default": 61 }
                }
            }
        },
        {
            "name": "sim_sweep",
            "description": "Runs DC parameter sweep over a list of component values.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "component_id": { "type": "string" },
                    "values": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["component_id", "values"]
            }
        },
        {
            "name": "sim_mcu",
            "description": "Runs the built-in AVR8 virtual microcontroller simulation (GPIO + UART).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cycles": { "type": "integer", "default": 45 },
                    "sample_every": { "type": "integer", "default": 1 }
                }
            }
        },
        {
            "name": "sim_mcu_hex",
            "description": "Loads an Intel HEX (.hex) AVR firmware image and executes it on the virtual AVR8 core.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hex": { "type": "string" },
                    "cycles": { "type": "integer", "default": 60 },
                    "sample_every": { "type": "integer", "default": 1 },
                    "clock_hz": { "type": "number", "default": 1000000.0 }
                },
                "required": ["hex"]
            }
        },
        {
            "name": "sim_mixed_signal",
            "description": "Runs mixed-signal AVR MCU + SPICE transient co-simulation on the active project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hex": { "type": "string" },
                    "step_s": { "type": "number", "default": 0.00001 },
                    "duration_s": { "type": "number", "default": 0.0006 },
                    "clock_hz": { "type": "number", "default": 100000.0 }
                }
            }
        },
        {
            "name": "export_spice",
            "description": "Exports a standard SPICE netlist (.cir).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "export_bom",
            "description": "Exports Bill of Materials (BOM) CSV.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "export_kicad",
            "description": "Exports a KiCad S-expression PCB file (.kicad_pcb).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "export_gerber",
            "description": "Exports an RS-274X Gerber file for a copper layer.",
            "inputSchema": {
                "type": "object",
                "properties": { "layer": { "type": "string", "default": "F.Cu" } }
            }
        },
        {
            "name": "export_excellon",
            "description": "Exports a metric Excellon NC Drill file (.drl).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "export_centroid",
            "description": "Exports a Pick-and-Place Centroid CSV file.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

fn call_tool(state: &mut McpState, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "catalog" => Ok(json!({
            "components": ["R","C","L","D","Q","M","U","MCU","GATE","V","P","S","I","J","G","N"],
            "demos": ["rc_filter", "diode_rectifier", "opamp_inverter", "mcu_blink_rc"]
        })),
        "project_load_demo" => {
            let demo = args
                .get("demo")
                .and_then(Value::as_str)
                .ok_or("Missing 'demo' string")?;
            state.project = match demo {
                "rc_filter" => Project::demo_rc_filter(),
                "diode_rectifier" => Project::demo_diode_rectifier(),
                "opamp_inverter" => Project::demo_opamp_inverter(),
                "mcu_blink_rc" => Project::demo_mcu_blink_rc(),
                other => return Err(format!("Unknown demo project: '{other}'")),
            };
            Ok(json!({ "loaded": demo, "title": state.project.title }))
        }
        "project_set" => {
            let raw = args.get("project").ok_or("Missing 'project' parameter")?;
            let proj: Project = serde_json::from_value(raw.clone())
                .map_err(|e| format!("Invalid project JSON: {e}"))?;
            state.project = proj;
            Ok(json!({ "ok": true, "title": state.project.title }))
        }
        "project_inspect" => {
            let netlist = state.project.build_netlist();
            Ok(json!({
                "title": state.project.title,
                "components": state.project.components.len(),
                "wires": state.project.wires.len(),
                "traces": state.project.traces.len(),
                "vias": state.project.vias.len(),
                "netlist": netlist,
                "project": state.project
            }))
        }
        "component_add" => {
            let id = args.get("id").and_then(Value::as_str).ok_or("Missing 'id'")?.to_string();
            if state.project.components.iter().any(|c| c.id == id) {
                return Err(format!("Component '{id}' already exists"));
            }
            let kind_val = args.get("kind").ok_or("Missing 'kind'")?;
            let kind: ComponentKind =
                serde_json::from_value(kind_val.clone()).map_err(|e| format!("Invalid kind: {e}"))?;
            let x = args.get("x").and_then(Value::as_f64).ok_or("Missing 'x'")?;
            let y = args.get("y").and_then(Value::as_f64).ok_or("Missing 'y'")?;
            let value = args
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or_else(|| kind.default_value())
                .to_string();
            let bx = args.get("bx").and_then(Value::as_f64).unwrap_or(20.0);
            let by = args.get("by").and_then(Value::as_f64).unwrap_or(20.0);
            state.project.components.push(Component {
                id: id.clone(),
                kind,
                value,
                x,
                y,
                angle: 0.0,
                bx,
                by,
                board_angle: 0.0,
                sheet: "Main".into(),
                dnp: false,
                parameters: BTreeMap::new(),
            });
            Ok(json!({ "ok": true, "id": id, "component_count": state.project.components.len() }))
        }
        "component_move" => {
            let id = args.get("id").and_then(Value::as_str).ok_or("Missing 'id'")?;
            let comp = state
                .project
                .components
                .iter_mut()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("Component '{id}' not found"))?;
            if let Some(x) = args.get("x").and_then(Value::as_f64) { comp.x = x; }
            if let Some(y) = args.get("y").and_then(Value::as_f64) { comp.y = y; }
            if let Some(a) = args.get("angle").and_then(Value::as_f64) { comp.angle = a; }
            if let Some(bx) = args.get("bx").and_then(Value::as_f64) { comp.bx = bx; }
            if let Some(by) = args.get("by").and_then(Value::as_f64) { comp.by = by; }
            if let Some(ba) = args.get("boardAngle").and_then(Value::as_f64) { comp.board_angle = ba; }
            Ok(json!({ "ok": true, "component": comp }))
        }
        "wire_add" => {
            let from = args.get("from").and_then(Value::as_str).ok_or("Missing 'from'")?.to_string();
            let to = args.get("to").and_then(Value::as_str).ok_or("Missing 'to'")?.to_string();
            let net = args.get("net").and_then(Value::as_str).map(String::from);
            state.project.wires.push(Wire { from, to, net });
            Ok(json!({ "ok": true, "wire_count": state.project.wires.len(), "netlist": state.project.build_netlist() }))
        }
        "design_erc" => Ok(json!({ "findings": state.project.run_erc() })),
        "design_drc" => Ok(json!({ "findings": run_drc(&state.project) })),
        "design_autoroute" => {
            let grid = args.get("grid_mm").and_then(Value::as_f64).unwrap_or(1.0);
            if !grid.is_finite() || grid <= 0.0 {
                return Err("grid_mm must be a positive finite number".into());
            }
            let report = autoroute_project(&mut state.project, grid);
            Ok(json!({ "report": report, "drc": run_drc(&state.project) }))
        }
        "pcb_copper_pour" => {
            let net = args.get("net").and_then(Value::as_str).unwrap_or("GND").to_string();
            let layer = args.get("layer").and_then(Value::as_str).unwrap_or("B.Cu").to_string();
            let clearance = args.get("clearance_mm").and_then(Value::as_f64).unwrap_or(0.3);
            let grid = args.get("grid_mm").and_then(Value::as_f64).unwrap_or(1.0);
            let zone = CopperZone {
                net,
                layer,
                x: state.project.clearance,
                y: state.project.clearance,
                width: (state.project.width - 2.0 * state.project.clearance).max(1.0),
                height: (state.project.height - 2.0 * state.project.clearance).max(1.0),
                clearance,
                thermal_gap: 0.3,
                thermal_spoke_width: 0.4,
                hatch_step_mm: None,
            };
            let filled = generate_zone_fill(&state.project, &zone, grid);
            state.project.zones.push(zone);
            Ok(json!({
                "cell_strips": filled.cells.len(),
                "thermal_spokes": filled.thermals.len(),
                "drc": run_drc(&state.project)
            }))
        }
        "sim_dc" => {
            let res = simulate_dc(&state.project).map_err(|e| e.to_string())?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "sim_transient" => {
            let step = args.get("step_s").and_then(Value::as_f64).unwrap_or(10e-6);
            let dur = args.get("duration_s").and_then(Value::as_f64).unwrap_or(2e-3);
            let res = simulate_transient(&state.project, step, dur).map_err(|e| e.to_string())?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "sim_ac" => {
            let start = args.get("start_hz").and_then(Value::as_f64).unwrap_or(10.0);
            let stop = args.get("stop_hz").and_then(Value::as_f64).unwrap_or(100_000.0);
            let pts = args.get("points").and_then(Value::as_u64).unwrap_or(61) as usize;
            let res = simulate_ac(&state.project, start, stop, pts).map_err(|e| e.to_string())?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "sim_sweep" => {
            let cid = args
                .get("component_id")
                .and_then(Value::as_str)
                .ok_or("Missing 'component_id'")?;
            let vals: Vec<String> = args
                .get("values")
                .and_then(Value::as_array)
                .ok_or("Missing 'values' array")?
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            let res = simulate_dc_sweep(&state.project, cid, &vals).map_err(|e| e.to_string())?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "sim_mcu" => {
            let cycles = args.get("cycles").and_then(Value::as_u64).unwrap_or(45);
            let sample_every = args.get("sample_every").and_then(Value::as_u64).unwrap_or(1);
            let mut mcu = McuCore::demo_blink_uart(10);
            let res = mcu.run(cycles, sample_every);
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "sim_mcu_hex" => {
            let hex = args.get("hex").and_then(Value::as_str).ok_or("Missing 'hex'")?;
            let cycles = args.get("cycles").and_then(Value::as_u64).unwrap_or(60);
            let sample_every = args.get("sample_every").and_then(Value::as_u64).unwrap_or(1);
            let clock_hz = args.get("clock_hz").and_then(Value::as_f64).unwrap_or(1_000_000.0);
            let mut mcu = McuCore::from_intel_hex(hex, clock_hz)?;
            let res = mcu.run(cycles, sample_every);
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "sim_mixed_signal" => {
            let hex = args
                .get("hex")
                .and_then(Value::as_str)
                .unwrap_or_else(|| McuCore::demo_avr_hex());
            let step_s = args.get("step_s").and_then(Value::as_f64).unwrap_or(10e-6);
            let dur_s = args.get("duration_s").and_then(Value::as_f64).unwrap_or(600e-6);
            let clock_hz = args.get("clock_hz").and_then(Value::as_f64).unwrap_or(100_000.0);
            let mut mcu = McuCore::from_intel_hex(hex, clock_hz)?;
            let res = simulate_mixed_signal(&state.project, &mut mcu, step_s, dur_s)
                .map_err(|e| e.to_string())?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "export_spice" => Ok(json!({ "spice": state.project.export_spice() })),
        "export_bom" => Ok(json!({ "bom_csv": state.project.export_bom_csv() })),
        "export_kicad" => Ok(json!({ "kicad_pcb": export_kicad_pcb(&state.project) })),
        "export_gerber" => {
            let layer = args.get("layer").and_then(Value::as_str).unwrap_or("F.Cu");
            if !state.project.layers.iter().any(|l| l == layer) {
                return Err(format!("Layer '{layer}' is not in project stackup"));
            }
            Ok(json!({ "layer": layer, "gerber": export_gerber_layer(&state.project, layer) }))
        }
        "export_excellon" => Ok(json!({ "excellon": export_excellon_drill(&state.project) })),
        "export_centroid" => Ok(json!({ "centroid_csv": export_centroid_csv(&state.project) })),
        _ => Err(format!("Unknown tool: {name}")),
    }
}

fn handle_request(state: &mut McpState, req: &Value) -> Option<Value> {
    let Some(obj) = req.as_object() else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32600, "message": "Invalid Request" }
        }));
    };
    let has_id = obj.contains_key("id");
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return if has_id {
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32600, "message": "Invalid Request: missing method" }
            }))
        } else {
            None
        };
    };
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    if !has_id {
        // JSON-RPC 2.0 notifications never receive a response
        return None;
    }

    match method {
        "initialize" => {
            let req_ver = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            let ver = match req_ver {
                "2024-11-05" | "2025-03-26" | "2025-06-18" => req_ver,
                _ => "2024-11-05",
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": ver,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "brodus-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }))
        }
        "ping" => Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_definitions() }
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(state, name, &args) {
                Ok(payload) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                        }]
                    }
                })),
                Err(err) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": true,
                        "content": [{ "type": "text", "text": err }]
                    }
                })),
            }
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        })),
    }
}

/// Reads next JSON-RPC message supporting both Content-Length framed and NDJSON stdio streams.
fn read_next_message<R: BufRead>(reader: &mut R) -> io::Result<Option<(String, bool)>> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.to_ascii_lowercase().starts_with("content-length:") {
            let len_str = trimmed.split(':').nth(1).unwrap_or("0").trim();
            let content_len: usize = len_str.parse().unwrap_or(0);
            // Consume remaining headers until blank line
            loop {
                line.clear();
                if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                    break;
                }
            }
            let mut buf = vec![0u8; content_len];
            reader.read_exact(&mut buf)?;
            return Ok(Some((String::from_utf8_lossy(&buf).to_string(), true)));
        }
        return Ok(Some((trimmed.to_string(), false)));
    }
}

fn write_response<W: Write>(writer: &mut W, resp: &Value, use_content_length: bool) -> io::Result<()> {
    let body = serde_json::to_string(resp).unwrap_or_default();
    if use_content_length {
        write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    } else {
        writeln!(writer, "{body}")?;
    }
    writer.flush()
}

fn main() {
    let mut state = McpState::default();
    let stdin = io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let mut stdout = io::stdout();

    while let Ok(Some((raw, framed))) = read_next_message(&mut reader) {
        let resp = match serde_json::from_str::<Value>(&raw) {
            Ok(req) => handle_request(&mut state, &req),
            Err(_) => Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": "Parse error" }
            })),
        };
        if let Some(r) = resp {
            let _ = write_response(&mut stdout, &r, framed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn mcp_framing_ndjson_and_content_length() {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#;
        let cl_stream = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
        let mut cur = Cursor::new(cl_stream.into_bytes());
        let (msg, framed) = read_next_message(&mut cur).unwrap().unwrap();
        assert!(framed);
        assert_eq!(msg, body);

        let nd_stream = format!("{body}\n");
        let mut cur2 = Cursor::new(nd_stream.into_bytes());
        let (msg2, framed2) = read_next_message(&mut cur2).unwrap().unwrap();
        assert!(!framed2);
        assert_eq!(msg2, body);
    }

    #[test]
    fn mcp_jsonrpc_error_codes_and_notifications() {
        let mut state = McpState::default();
        assert!(handle_request(&mut state, &json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let inv = handle_request(&mut state, &json!([])).unwrap();
        assert_eq!(inv["error"]["code"], -32600);
        let nf = handle_request(&mut state, &json!({"jsonrpc":"2.0","id":9,"method":"nope"})).unwrap();
        assert_eq!(nf["error"]["code"], -32601);
    }

    #[test]
    fn mcp_full_editing_sim_and_manufacturing_roundtrip() {
        let mut state = McpState::default();
        let list = handle_request(&mut state, &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 24);

        let add = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"component_add","arguments":{"id":"R9","kind":"R","value":"2.2k","x":120.0,"y":120.0}}
        })).unwrap();
        assert!(add["result"]["isError"].is_null());

        let hex_res = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"sim_mcu_hex","arguments":{"hex": McuCore::demo_avr_hex(), "cycles": 45}}
        })).unwrap();
        assert!(hex_res["result"]["content"][0]["text"].as_str().unwrap().contains("OK\\n"));

        let pour = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"pcb_copper_pour","arguments":{"net":"GND","layer":"B.Cu"}}
        })).unwrap();
        assert!(pour["result"]["isError"].is_null());

        let drl = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":5,"method":"tools/call",
            "params":{"name":"export_excellon","arguments":{}}
        })).unwrap();
        assert!(drl["result"]["content"][0]["text"].as_str().unwrap().contains("METRIC,TZ"));
    }
}
