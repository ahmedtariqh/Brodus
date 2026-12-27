use brodus_core::Project;
use brodus_pcb::{autoroute_project, export_gerber_layer, export_kicad_pcb, run_drc};
use brodus_sim::mcu::McuCore;
use brodus_sim::{simulate_ac, simulate_dc, simulate_transient};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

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
            "description": "Loads a built-in golden demo project ('rc_filter' or 'diode_rectifier').",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "demo": { "type": "string", "enum": ["rc_filter", "diode_rectifier"] }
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
            "description": "Runs small-signal AC logarithmic frequency sweep.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "start_hz": { "type": "number", "default": 10.0 },
                    "stop_hz": { "type": "number", "default": 100000.0 },
                    "points": { "type": "integer", "default": 41 }
                }
            }
        },
        {
            "name": "sim_mcu",
            "description": "Runs the virtual AVR microcontroller co-simulation (GPIO + UART).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cycles": { "type": "integer", "default": 80 },
                    "sample_every": { "type": "integer", "default": 5 },
                    "blink_period": { "type": "integer", "default": 10 }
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
            "description": "Exports an RS-274X Gerber file for a copper layer ('F.Cu' or 'B.Cu').",
            "inputSchema": {
                "type": "object",
                "properties": { "layer": { "type": "string", "default": "F.Cu" } }
            }
        }
    ])
}

fn call_tool(state: &mut McpState, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "catalog" => Ok(json!({
            "components": ["R","C","L","D","Q","M","U","MCU","GATE","V","P","S","I","J","G","N"],
            "demos": ["rc_filter", "diode_rectifier"]
        })),
        "project_load_demo" => {
            let demo = args.get("demo").and_then(Value::as_str).unwrap_or("rc_filter");
            state.project = match demo {
                "diode_rectifier" => Project::demo_diode_rectifier(),
                _ => Project::demo_rc_filter(),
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
        "design_erc" => Ok(json!({ "findings": state.project.run_erc() })),
        "design_drc" => Ok(json!({ "findings": run_drc(&state.project) })),
        "design_autoroute" => {
            let grid = args.get("grid_mm").and_then(Value::as_f64).unwrap_or(1.0);
            let report = autoroute_project(&mut state.project, grid);
            Ok(json!({ "report": report, "drc": run_drc(&state.project) }))
        }
        "sim_dc" => {
            let res = simulate_dc(&state.project).map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(res).unwrap())
        }
        "sim_transient" => {
            let step = args.get("step_s").and_then(Value::as_f64).unwrap_or(10e-6);
            let dur = args.get("duration_s").and_then(Value::as_f64).unwrap_or(2e-3);
            let res = simulate_transient(&state.project, step, dur).map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(res).unwrap())
        }
        "sim_ac" => {
            let start = args.get("start_hz").and_then(Value::as_f64).unwrap_or(10.0);
            let stop = args.get("stop_hz").and_then(Value::as_f64).unwrap_or(100_000.0);
            let pts = args.get("points").and_then(Value::as_u64).unwrap_or(41) as usize;
            let res = simulate_ac(&state.project, start, stop, pts).map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(res).unwrap())
        }
        "sim_mcu" => {
            let cycles = args.get("cycles").and_then(Value::as_u64).unwrap_or(80) as usize;
            let sample_every = args.get("sample_every").and_then(Value::as_u64).unwrap_or(5) as usize;
            let blink_period = args.get("blink_period").and_then(Value::as_u64).unwrap_or(10) as u16;
            let mut mcu = McuCore::demo_blink_uart(blink_period);
            let res = mcu.run(cycles, sample_every);
            Ok(serde_json::to_value(res).unwrap())
        }
        "export_spice" => Ok(json!({ "spice": state.project.export_spice() })),
        "export_bom" => Ok(json!({ "bom_csv": state.project.export_bom_csv() })),
        "export_kicad" => Ok(json!({ "kicad_pcb": export_kicad_pcb(&state.project) })),
        "export_gerber" => {
            let layer = args.get("layer").and_then(Value::as_str).unwrap_or("F.Cu");
            Ok(json!({ "layer": layer, "gerber": export_gerber_layer(&state.project, layer) }))
        }
        _ => Err(format!("Unknown tool: {name}")),
    }
}

fn handle_request(state: &mut McpState, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "brodus-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        })),
        "notifications/initialized" => None,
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
        _ => id.map(|req_id| {
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            })
        }),
    }
}

fn main() {
    let mut state = McpState::default();
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(resp) = handle_request(&mut state, &req) {
            if let Ok(out) = serde_json::to_string(&resp) {
                let _ = writeln!(stdout, "{out}");
                let _ = stdout.flush();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_initialize_and_list_tools() {
        let mut state = McpState::default();
        let init = handle_request(&mut state, &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize"
        })).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "brodus-mcp");

        let list = handle_request(&mut state, &json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/list"
        })).unwrap();
        assert!(list["result"]["tools"].as_array().unwrap().len() >= 14);
    }

    #[test]
    fn mcp_autoroute_and_sim_calls() {
        let mut state = McpState::default();
        let route = handle_request(&mut state, &json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "design_autoroute", "arguments": { "grid_mm": 1.0 } }
        })).unwrap();
        assert!(route["result"]["isError"].is_null());

        let mcu = handle_request(&mut state, &json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": { "name": "sim_mcu", "arguments": { "cycles": 80 } }
        })).unwrap();
        let txt = mcu["result"]["content"][0]["text"].as_str().unwrap();
        assert!(txt.contains("BRODUS"));
    }
}
