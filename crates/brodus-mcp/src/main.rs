#![recursion_limit = "512"]
use brodus_core::{Component, ComponentKind, CopperZone, Point, Project, Wire};
use brodus_rtos::{
    analyze_schedulability, compare_schedulers, export_simso_xml, generate_freertos_c,
    generate_taskset, generate_zephyr_c, run_simulation, ProcessorSpec, SchedulerKind, SimConfig,
};
use brodus_saturn::{
    calc_bandwidth_and_wavelength, calc_conductor_impedance, calc_conductor_properties,
    calc_conductor_spacing, calc_differential_pair, calc_padstack_bga, calc_pdn_impedance,
    calc_planar_inductor, calc_via_properties, ConductorInput, DiffPairInput, ImpedanceInput,
    SpacingClass, SpiralShape, ViaInput,
};
use brodus_pcb::{
    autoroute_project, export_centroid_csv, export_excellon_drill, export_gerber_layer,
    export_kicad_pcb, generate_zone_fill, run_drc, shove_route_segment, ShoveRequest, ShoveStyle,
};
use brodus_sim::mcu::McuCore;
use brodus_ai::DatasheetManager;
use brodus_ide::{
    build_project, check_project, run_tests, scaffold_project, BoardRegistry, IdeProject,
    LibraryRegistry, LibrarySpec,
};
use brodus_sim::mcu_multi::{McuArch, MultiMcu};
use brodus_sim::registers::{find_register, generate_register_code, registers_for_arch};
use brodus_sim::spice_parser::parse_spice_netlist;
use brodus_sim::{
    simulate_ac, simulate_dc, simulate_dc_sweep, simulate_mixed_signal,
    simulate_mixed_signal_multi, simulate_transient, MixedSignalSession,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Write};

struct LiveMcpSession {
    session: MixedSignalSession,
    mcu: MultiMcu,
    last_uart_len: usize,
}

struct McpState {
    project: Project,
    live_session: Option<LiveMcpSession>,
    ide_project: IdeProject,
    datasheets: DatasheetManager,
    rtos_cfg: SimConfig,
}

impl Default for McpState {
    fn default() -> Self {
        Self {
            project: Project::demo_rc_filter(),
            live_session: None,
            ide_project: scaffold_project("BrodusFirmware", "disco_f407vg", Some("stm32cube"), Some(115200)).unwrap_or_else(|_| IdeProject { name: "BrodusFirmware".into(), active_env: "uno".into(), config: Default::default(), files: BTreeMap::new() }),
            datasheets: DatasheetManager::new(),
            rtos_cfg: SimConfig::preset_esp32_dual_core(),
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
        },
        {
            "name": "spice_import_subckt",
            "description": "Parses SPICE .cir/.subckt netlist text into Brodus components, wires, and nets, then runs ERC and optional DC check.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "spice": { "type": "string" },
                    "replace": { "type": "boolean", "default": true },
                    "run_dc": { "type": "boolean", "default": true }
                },
                "required": ["spice"]
            }
        },
        {
            "name": "pcb_shove_route",
            "description": "Routes a PCB trace segment with interactive push-and-shove clearance resolution and returns updated traces plus DRC delta.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "net": { "type": "string" },
                    "layer": { "type": "string", "default": "F.Cu" },
                    "width_mm": { "type": "number", "default": 0.3 },
                    "x1": { "type": "number" },
                    "y1": { "type": "number" },
                    "x2": { "type": "number" },
                    "y2": { "type": "number" },
                    "style": { "type": "string", "enum": ["chamfer_45", "orthogonal"], "default": "chamfer_45" },
                    "max_displacement_mm": { "type": "number" },
                    "max_cascade_depth": { "type": "integer", "default": 1 }
                },
                "required": ["net", "x1", "y1", "x2", "y2"]
            }
        },
        {
            "name": "sim_mcu_multi",
            "description": "Runs mixed-signal MCU + SPICE simulation across AVR8, Arduino (.ino), ARM Cortex-M, PIC14, ESP32-C3 (RV32I), or ESP-IDF C.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "arch": {
                        "type": "string",
                        "enum": ["avr8", "arduino", "arm_cortex_m", "pic14", "esp32_rv32", "esp_idf"],
                        "default": "avr8"
                    },
                    "hex": { "type": "string" },
                    "source": { "type": "string" },
                    "clock_hz": { "type": "number", "default": 1000000.0 },
                    "step_s": { "type": "number", "default": 0.00001 },
                    "duration_s": { "type": "number", "default": 0.0004 }
                },
                "required": ["arch"]
            }
        },
        {
            "name": "sim_live_step",
            "description": "Advances a persistent live mixed-signal simulation session by N microseconds or milliseconds and returns node voltages, LED currents, GPIO states, and UART delta.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "delta_us": { "type": "number" },
                    "delta_ms": { "type": "number" },
                    "step_s": { "type": "number", "default": 0.00001 },
                    "reset": { "type": "boolean", "default": false },
                    "arch": { "type": "string", "default": "avr8" },
                    "hex": { "type": "string" },
                    "source": { "type": "string" },
                    "clock_hz": { "type": "number", "default": 1000000.0 },
                    "external_pin_b": { "type": "integer", "minimum": 0, "maximum": 255 },
                    "button_id": { "type": "string" },
                    "button_pressed": { "type": "boolean" }
                }
            }
        }
        ,
        {
            "name": "reg_list",
            "description": "Lists datasheet-verified hardware registers and current live values for an MCU architecture (arm_cortex_m, avr8, arduino, pic14, esp32_rv32, esp_idf).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "arch": { "type": "string" },
                    "category": { "type": "string" }
                }
            }
        },
        {
            "name": "reg_read",
            "description": "Reads a live MCU hardware register by name (e.g. 'GPIOA_MODER') or hex address and decodes all bit-fields.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "arch": { "type": "string" }
                },
                "required": ["target"]
            }
        },
        {
            "name": "reg_write",
            "description": "Writes a live MCU hardware register by name or hex address, immediately updating simulated GPIO/UART peripherals.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "value": { "type": "integer" },
                    "mask": { "type": "integer" },
                    "arch": { "type": "string" }
                },
                "required": ["target", "value"]
            }
        },
        {
            "name": "reg_generate_code",
            "description": "Generates idiomatic C/CMSIS/AVR/PIC/ESP-IDF initialization code for a register value.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "value": { "type": "integer" },
                    "arch": { "type": "string" }
                },
                "required": ["target"]
            }
        },
        {
            "name": "ide_init_project",
            "description": "Scaffolds a PlatformIO-compatible embedded project (platformio.ini, src/main.*, include/config.h, test/test_main.c) for a target board.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "board": { "type": "string" },
                    "framework": { "type": "string" },
                    "monitor_speed": { "type": "integer" }
                },
                "required": ["board"]
            }
        },
        {
            "name": "ide_build",
            "description": "Builds the active PlatformIO-style IDE project and reports Flash/RAM memory usage and compiler diagnostics.",
            "inputSchema": {
                "type": "object",
                "properties": { "env": { "type": "string" } }
            }
        },
        {
            "name": "ide_check",
            "description": "Runs PlatformIO-style static code analysis (pio check) catching missing volatile, unsafe strcpy/sprintf, and unconfigured GPIO writes.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ide_test",
            "description": "Runs Unity-style embedded unit tests (pio test) on the active IDE project.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ide_list_boards",
            "description": "Searches the PlatformIO board registry (STM32, Arduino, ESP32, PIC, RP2040, nRF52840).",
            "inputSchema": {
                "type": "object",
                "properties": { "query": { "type": "string" } }
            }
        },
        {
            "name": "ide_manage_lib",
            "description": "Searches, adds, or removes PlatformIO libraries in platformio.ini lib_deps.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["search", "add", "remove"] },
                    "query": { "type": "string" },
                    "spec": { "type": "string" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "datasheet_lookup",
            "description": "Pulls electrical specifications, pinout, register bases, and official datasheet URL for any MCU or electronic component (built-in DB + optional live HTTP pull).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "part": { "type": "string" },
                    "pull_live": { "type": "boolean" },
                    "url": { "type": "string" }
                },
                "required": ["part"]
            }
        },
        {
            "name": "saturn_conductor",
            "description": "Saturn PCB Conductor Properties (IPC-2152 / IPC-2221): max current, width solver, DC resistance, Vdrop, skin depth, Tg warning.",
            "inputSchema": { "type": "object", "properties": { "width_mm": { "type": "number" }, "copper_oz": { "type": "number" }, "temp_rise_c": { "type": "number" }, "target_current_a": { "type": "number" } } }
        },
        {
            "name": "saturn_impedance",
            "description": "Saturn PCB Conductor Impedance (Hammerstad-Jensen Microstrip, Stripline, CPW) with inverse target Z0 width solver.",
            "inputSchema": { "type": "object", "properties": { "width_mm": { "type": "number" }, "height_mm": { "type": "number" }, "er": { "type": "number" }, "target_z0_ohm": { "type": "number" } } }
        },
        {
            "name": "saturn_diff_pair",
            "description": "Saturn PCB Differential Pairs & Crosstalk (Zdiff, Zodd, Zeven, Zcomm, Kb, NEXT, FEXT, Lsat).",
            "inputSchema": { "type": "object", "properties": { "width_mm": { "type": "number" }, "spacing_mm": { "type": "number" }, "height_mm": { "type": "number" }, "er": { "type": "number" }, "target_zdiff_ohm": { "type": "number" } } }
        },
        {
            "name": "saturn_via",
            "description": "Saturn PCB Via Properties (Cvia, Lvia, Zvia, f_res, IPC-2152 current, Rth array, aspect ratio).",
            "inputSchema": { "type": "object", "properties": { "hole_diameter_mm": { "type": "number" }, "pad_diameter_mm": { "type": "number" }, "antipad_diameter_mm": { "type": "number" }, "via_height_mm": { "type": "number" }, "parallel_vias": { "type": "integer" } } }
        },
        {
            "name": "saturn_spacing_pdn_inductor",
            "description": "Saturn PCB IPC-2221B/C spacing, IPC-7351A Padstack/BGA escape, PDN impedance, Planar Spiral Inductor, and RF wavelength/bandwidth.",
            "inputSchema": { "type": "object", "properties": { "mode": { "type": "string", "enum": ["spacing", "padstack_bga", "pdn", "inductor", "rf_bandwidth"] }, "voltage": { "type": "number" }, "is_ac_rms": { "type": "boolean" }, "turns": { "type": "number" } }, "required": ["mode"] }
        },
        {
            "name": "rtos_simulate",
            "description": "SimSo discrete-event multiprocessor RTOS simulation returning Gantt timeline, deadline misses, preemptions, migrations, and CPU utilization.",
            "inputSchema": { "type": "object", "properties": { "scheduler": { "type": "string" }, "cpus": { "type": "integer" }, "duration_ms": { "type": "number" } } }
        },
        {
            "name": "rtos_analyze",
            "description": "Exact RTOS analytical schedulability tests (Liu-Layland, Hyperbolic Bound, Exact RTA, EDF-DBF, GFB, Baker density).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "rtos_compare_schedulers",
            "description": "Compare P-RM, P-EDF, G-RM, G-EDF, EDZL, and RUN side-by-side on the active RTOS task set.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "rtos_generate_taskset",
            "description": "Generate synthetic periodic task sets using Stafford RandFixedSum / UUniFast-Discard for a target total utilization U.",
            "inputSchema": { "type": "object", "properties": { "n_tasks": { "type": "integer" }, "utilization": { "type": "number" }, "seed": { "type": "integer" } } }
        },
        {
            "name": "rtos_export",
            "description": "Export the active SimSo RTOS task set to FreeRTOS C, Zephyr C, or SimSo XML.",
            "inputSchema": { "type": "object", "properties": { "format": { "type": "string", "enum": ["freertos", "zephyr", "xml"] } }, "required": ["format"] }
        }
    ])
}

fn call_tool(state: &mut McpState, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "catalog" => Ok(json!({
            "components": ["R","C","L","D","LED","Q","M","MP","U","MCU","GATE","SW","V","P","S","I","J","G","N"],
            "demos": ["rc_filter", "diode_rectifier", "opamp_inverter", "mcu_blink_rc", "mcu_3d_live", "mosfet_switch"],
            "mcu_architectures": ["avr8", "arduino", "arm_cortex_m", "pic14", "esp32_rv32", "esp_idf"]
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
                "mcu_3d_live" => Project::demo_mcu_3d_live(),
                "mosfet_switch" => Project::demo_mosfet_switch(),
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
        "spice_import_subckt" => {
            let spice = args
                .get("spice")
                .and_then(Value::as_str)
                .ok_or("Missing 'spice' netlist string")?;
            let replace = args.get("replace").and_then(Value::as_bool).unwrap_or(true);
            let run_dc = args.get("run_dc").and_then(Value::as_bool).unwrap_or(true);
            let summary = parse_spice_netlist(spice)?;
            if replace {
                state.project = summary.project;
                state.live_session = None;
            } else {
                state.project.components.extend(summary.project.components);
                state.project.wires.extend(summary.project.wires);
                state.live_session = None;
            }
            let erc = state.project.run_erc();
            let dc = if run_dc {
                simulate_dc(&state.project).ok()
            } else {
                None
            };
            Ok(json!({
                "ok": true,
                "components_added": summary.components_added,
                "wires_added": summary.wires_added,
                "subckts": summary.subckts,
                "erc": erc,
                "dc": dc
            }))
        }
        "pcb_shove_route" => {
            let net = args
                .get("net")
                .and_then(Value::as_str)
                .ok_or("Missing 'net'")?
                .to_string();
            let layer = args
                .get("layer")
                .and_then(Value::as_str)
                .unwrap_or("F.Cu")
                .to_string();
            let width = args
                .get("width_mm")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(0.3);
            let x1 = args.get("x1").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or("Missing finite 'x1'")?;
            let y1 = args.get("y1").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or("Missing finite 'y1'")?;
            let x2 = args.get("x2").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or("Missing finite 'x2'")?;
            let y2 = args.get("y2").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or("Missing finite 'y2'")?;
            let style = match args.get("style").and_then(Value::as_str).unwrap_or("chamfer_45") {
                "orthogonal" => ShoveStyle::Orthogonal,
                _ => ShoveStyle::Chamfer45,
            };
            let max_displacement_mm = args
                .get("max_displacement_mm")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0);
            let max_cascade_depth = args
                .get("max_cascade_depth")
                .and_then(Value::as_u64)
                .unwrap_or(1) as usize;
            let req = ShoveRequest {
                net,
                layer,
                width,
                start: Point::new(x1, y1),
                end: Point::new(x2, y2),
                style,
                max_displacement_mm,
                max_cascade_depth,
            };
            let report = shove_route_segment(&mut state.project, &req);
            Ok(json!({
                "report": report,
                "traces": state.project.traces,
                "drc": run_drc(&state.project)
            }))
        }
        "sim_mcu_multi" => {
            let arch_str = args.get("arch").and_then(Value::as_str).unwrap_or("avr8");
            let arch = McuArch::from_name(arch_str)?;
            let clock_hz = args
                .get("clock_hz")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(1_000_000.0);
            let step_s = args
                .get("step_s")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(10e-6);
            let duration_s = args
                .get("duration_s")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(400e-6);
            let payload = args
                .get("hex")
                .and_then(Value::as_str)
                .or_else(|| args.get("source").and_then(Value::as_str));
            let mut mcu = MultiMcu::from_arch_and_input(arch, payload, clock_hz)?;
            let res = simulate_mixed_signal_multi(&state.project, &mut mcu, step_s, duration_s)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "arch": arch,
                "uart_output": res.uart_output,
                "total_ticks": mcu.ticks(),
                "gpio_out": mcu.gpio_out(),
                "gpio_dir": mcu.gpio_dir(),
                "port_b_history": res.port_b_history,
                "analog_nodes": res.traces
            }))
        }
        "sim_live_step" => {
            let delta_s = if let Some(us) = args.get("delta_us").and_then(Value::as_f64) {
                if !us.is_finite() || us <= 0.0 {
                    return Err("'delta_us' must be positive finite".into());
                }
                us * 1e-6
            } else if let Some(ms) = args.get("delta_ms").and_then(Value::as_f64) {
                if !ms.is_finite() || ms <= 0.0 {
                    return Err("'delta_ms' must be positive finite".into());
                }
                ms * 1e-3
            } else {
                100e-6
            };
            let delta_s = delta_s.min(0.5);
            let step_s = args
                .get("step_s")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(10e-6);
            let reset = args.get("reset").and_then(Value::as_bool).unwrap_or(false);
            if reset || state.live_session.is_none() {
                let arch_str = args.get("arch").and_then(Value::as_str).unwrap_or("avr8");
                let arch = McuArch::from_name(arch_str)?;
                let clock_hz = args
                    .get("clock_hz")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(1_000_000.0);
                let payload = args
                    .get("hex")
                    .and_then(Value::as_str)
                    .or_else(|| args.get("source").and_then(Value::as_str));
                let mcu = MultiMcu::from_arch_and_input(arch, payload, clock_hz)?;
                let session = MixedSignalSession::new(&state.project, step_s)
                    .map_err(|e| e.to_string())?;
                state.live_session = Some(LiveMcpSession {
                    session,
                    mcu,
                    last_uart_len: 0,
                });
            }
            let live = state
                .live_session
                .as_mut()
                .ok_or("Live simulation session unavailable")?;
            if let Some(ext) = args.get("external_pin_b").and_then(Value::as_u64) {
                live.mcu.set_external_port((ext & 0xFF) as u8);
            }
            if let (Some(bid), Some(pressed)) = (
                args.get("button_id").and_then(Value::as_str),
                args.get("button_pressed").and_then(Value::as_bool),
            ) {
                live.session.set_button_pressed(bid, pressed);
            }
            let n_steps = ((delta_s / live.session.step_s).ceil() as usize).clamp(1, 5000);
            for _ in 0..n_steps {
                live.session
                    .step_multi(&mut live.mcu)
                    .map_err(|e| e.to_string())?;
            }
            let uart_full = live.mcu.uart_string();
            let uart_delta = if live.last_uart_len <= uart_full.len() {
                uart_full[live.last_uart_len..].to_string()
            } else {
                uart_full.clone()
            };
            live.last_uart_len = uart_full.len();
            let led_currents_ma: BTreeMap<String, f64> = live
                .session
                .led_currents()
                .into_iter()
                .map(|(k, v)| (k, v * 1000.0))
                .collect();
            Ok(json!({
                "time_s": live.session.t_s,
                "arch": live.mcu.arch(),
                "node_voltages": live.session.node_voltages(),
                "led_currents_ma": led_currents_ma,
                "mcu_gpio": {
                    "dir": live.mcu.gpio_dir(),
                    "out": live.mcu.gpio_out(),
                    "in": live.mcu.gpio_in()
                },
                "uart_delta": uart_delta,
                "total_ticks": live.mcu.ticks()
            }))
        }
        "reg_list" => {
            let arch = match args.get("arch").and_then(|v| v.as_str()) {
                Some(a) => McuArch::from_name(a)?,
                None => state
                    .live_session
                    .as_ref()
                    .map(|l| l.mcu.arch())
                    .unwrap_or(McuArch::ArmCortexM),
            };
            let cat_filter = args.get("category").and_then(|v| v.as_str()).map(|c| c.to_ascii_lowercase());
            let regs: Vec<Value> = registers_for_arch(arch)
                .iter()
                .filter(|r| {
                    cat_filter
                        .as_ref()
                        .map(|f| format!("{:?}", r.category).to_ascii_lowercase().contains(f))
                        .unwrap_or(true)
                })
                .map(|r| {
                    let cur = state
                        .live_session
                        .as_ref()
                        .filter(|l| l.mcu.arch() == arch)
                        .map(|l| l.mcu.peek_register(r.addr))
                        .unwrap_or(r.reset_value);
                    json!({
                        "name": r.name,
                        "addr": format!("0x{:08X}", r.addr),
                        "width_bits": r.width_bits,
                        "category": r.category.label(),
                        "value_hex": format!("0x{:08X}", cur),
                        "value": cur,
                        "reset_hex": format!("0x{:08X}", r.reset_value),
                        "description": r.description,
                    })
                })
                .collect();
            Ok(json!({ "arch": arch.display_name(), "registers": regs }))
        }
        "reg_read" => {
            let target = args.get("target").and_then(|v| v.as_str()).ok_or("Missing 'target'")?;
            let arch = match args.get("arch").and_then(|v| v.as_str()) {
                Some(a) => McuArch::from_name(a)?,
                None => state.live_session.as_ref().map(|l| l.mcu.arch()).unwrap_or(McuArch::ArmCortexM),
            };
            let reg = find_register(arch, target).ok_or_else(|| format!("Register '{target}' not found for {}", arch.display_name()))?;
            let cur = state
                .live_session
                .as_ref()
                .filter(|l| l.mcu.arch() == arch)
                .map(|l| l.mcu.peek_register(reg.addr))
                .unwrap_or(reg.reset_value);
            let fields: Vec<Value> = reg.fields.iter().map(|f| json!({
                "name": f.name,
                "bits": format!("[{}:{}]", f.bit_high, f.bit_low),
                "access": f.access.short_label(),
                "value": f.extract(cur),
                "decoded": f.decode_label(cur),
                "description": f.description,
            })).collect();
            Ok(json!({
                "name": reg.name,
                "addr": format!("0x{:08X}", reg.addr),
                "value": cur,
                "hex": format!("0x{:08X}", cur),
                "bin": format!("0b{:0b}", cur),
                "fields": fields,
            }))
        }
        "reg_write" => {
            let target = args.get("target").and_then(|v| v.as_str()).ok_or("Missing 'target'")?;
            let raw_val = args.get("value").and_then(|v| v.as_u64()).ok_or("Missing integer 'value'")? as u32;
            let arch = match args.get("arch").and_then(|v| v.as_str()) {
                Some(a) => McuArch::from_name(a)?,
                None => state.live_session.as_ref().map(|l| l.mcu.arch()).unwrap_or(McuArch::ArmCortexM),
            };
            let reg = find_register(arch, target).ok_or_else(|| format!("Register '{target}' not found"))?;
            if state.live_session.is_none() || state.live_session.as_ref().map(|l| l.mcu.arch()) != Some(arch) {
                let session = MixedSignalSession::new(&state.project, 2e-6).map_err(|e| e.to_string())?;
                let mcu = MultiMcu::from_arch_and_input(arch, None, 1_000_000.0)?;
                state.live_session = Some(LiveMcpSession { session, mcu, last_uart_len: 0 });
            }
            let live = state.live_session.as_mut().ok_or("No live MCU session")?;
            let old_val = live.mcu.peek_register(reg.addr);
            let next_val = if let Some(mask) = args.get("mask").and_then(|v| v.as_u64()) {
                let m = mask as u32;
                (old_val & !m) | (raw_val & m)
            } else {
                raw_val
            };
            live.mcu.write_register(reg.addr, next_val);
            let new_val = live.mcu.peek_register(reg.addr);
            Ok(json!({
                "name": reg.name,
                "addr": format!("0x{:08X}", reg.addr),
                "old_hex": format!("0x{:08X}", old_val),
                "new_hex": format!("0x{:08X}", new_val),
                "gpio_out": live.mcu.gpio_out(),
                "gpio_dir": live.mcu.gpio_dir(),
            }))
        }
        "reg_generate_code" => {
            let target = args.get("target").and_then(|v| v.as_str()).ok_or("Missing 'target'")?;
            let arch = match args.get("arch").and_then(|v| v.as_str()) {
                Some(a) => McuArch::from_name(a)?,
                None => state.live_session.as_ref().map(|l| l.mcu.arch()).unwrap_or(McuArch::ArmCortexM),
            };
            let reg = find_register(arch, target).ok_or_else(|| format!("Register '{target}' not found"))?;
            let val = args
                .get("value")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32)
                .unwrap_or_else(|| {
                    state
                        .live_session
                        .as_ref()
                        .filter(|l| l.mcu.arch() == arch)
                        .map(|l| l.mcu.peek_register(reg.addr))
                        .unwrap_or(reg.reset_value)
                });
            let code = generate_register_code(arch, reg, val);
            Ok(json!({ "register": reg.name, "arch": arch.display_name(), "code": code }))
        }
        "ide_init_project" => {
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("BrodusFirmware");
            let board = args.get("board").and_then(|v| v.as_str()).ok_or("Missing 'board'")?;
            let fw = args.get("framework").and_then(|v| v.as_str());
            let speed = args.get("monitor_speed").and_then(|v| v.as_u64()).map(|n| n as u32);
            let proj = scaffold_project(name, board, fw, speed)?;
            state.ide_project = proj.clone();
            Ok(serde_json::to_value(&proj).map_err(|e| e.to_string())?)
        }
        "ide_build" => {
            let env = args.get("env").and_then(|v| v.as_str());
            let res = build_project(&state.ide_project, env);
            Ok(serde_json::to_value(&res).map_err(|e| e.to_string())?)
        }
        "ide_check" => {
            let findings = check_project(&state.ide_project);
            Ok(json!({ "env": state.ide_project.active_env, "count": findings.len(), "findings": findings }))
        }
        "ide_test" => {
            let report = run_tests(&state.ide_project);
            Ok(serde_json::to_value(&report).map_err(|e| e.to_string())?)
        }
        "ide_list_boards" => {
            let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let boards = BoardRegistry::search(q);
            Ok(serde_json::to_value(&boards).map_err(|e| e.to_string())?)
        }
        "ide_manage_lib" => {
            let action = args.get("action").and_then(|v| v.as_str()).ok_or("Missing 'action'")?;
            match action {
                "search" => {
                    let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                    let libs = LibraryRegistry::search(q, None);
                    Ok(serde_json::to_value(&libs).map_err(|e| e.to_string())?)
                }
                "add" => {
                    let spec_str = args.get("spec").and_then(|v| v.as_str()).ok_or("Missing 'spec'")?;
                    let spec = LibrarySpec::parse(spec_str)?;
                    let env = state.ide_project.active_env.clone();
                    LibraryRegistry::add_to_config(&mut state.ide_project.config, &env, &spec)?;
                    state.ide_project.sync_ini_from_config();
                    Ok(json!({ "added": spec.to_ini_string(), "platformio_ini": state.ide_project.files.get("platformio.ini") }))
                }
                "remove" => {
                    let needle = args.get("spec").or_else(|| args.get("query")).and_then(|v| v.as_str()).ok_or("Missing 'spec'")?;
                    let env = state.ide_project.active_env.clone();
                    let removed = LibraryRegistry::remove_from_config(&mut state.ide_project.config, &env, needle);
                    state.ide_project.sync_ini_from_config();
                    Ok(json!({ "removed": removed, "platformio_ini": state.ide_project.files.get("platformio.ini") }))
                }
                other => Err(format!("Unsupported ide_manage_lib action '{other}'")),
            }
        }
        "datasheet_lookup" => {
            let part = args.get("part").and_then(|v| v.as_str()).ok_or("Missing 'part'")?;
            let pull_live = args.get("pull_live").and_then(|v| v.as_bool()).unwrap_or(false);
            let url = args.get("url").and_then(|v| v.as_str());
            let ds = state.datasheets.lookup(part, pull_live, url)?;
            Ok(serde_json::to_value(&ds).map_err(|e| e.to_string())?)
        }
        "saturn_conductor" => {
            let mut inp = ConductorInput::default();
            if let Some(v) = args.get("width_mm").and_then(|v| v.as_f64()) { inp.width_mm = v; }
            if let Some(v) = args.get("copper_oz").and_then(|v| v.as_f64()) { inp.copper_oz = v; }
            if let Some(v) = args.get("temp_rise_c").and_then(|v| v.as_f64()) { inp.temp_rise_c = v; }
            if let Some(v) = args.get("target_current_a").and_then(|v| v.as_f64()) { inp.target_current_a = Some(v); }
            Ok(serde_json::to_value(calc_conductor_properties(&inp)).map_err(|e| e.to_string())?)
        }
        "saturn_impedance" => {
            let mut inp = ImpedanceInput::default();
            if let Some(v) = args.get("width_mm").and_then(|v| v.as_f64()) { inp.width_mm = v; }
            if let Some(v) = args.get("height_mm").and_then(|v| v.as_f64()) { inp.height_mm = v; }
            if let Some(v) = args.get("er").and_then(|v| v.as_f64()) { inp.er = v; }
            if let Some(v) = args.get("target_z0_ohm").and_then(|v| v.as_f64()) { inp.target_z0_ohm = Some(v); }
            Ok(serde_json::to_value(calc_conductor_impedance(&inp)).map_err(|e| e.to_string())?)
        }
        "saturn_diff_pair" => {
            let mut inp = DiffPairInput::default();
            if let Some(v) = args.get("width_mm").and_then(|v| v.as_f64()) { inp.width_mm = v; }
            if let Some(v) = args.get("spacing_mm").and_then(|v| v.as_f64()) { inp.spacing_mm = v; }
            if let Some(v) = args.get("height_mm").and_then(|v| v.as_f64()) { inp.height_mm = v; }
            if let Some(v) = args.get("er").and_then(|v| v.as_f64()) { inp.er = v; }
            if let Some(v) = args.get("target_zdiff_ohm").and_then(|v| v.as_f64()) { inp.target_zdiff_ohm = v; }
            Ok(serde_json::to_value(calc_differential_pair(&inp)).map_err(|e| e.to_string())?)
        }
        "saturn_via" => {
            let mut inp = ViaInput::default();
            if let Some(v) = args.get("hole_diameter_mm").and_then(|v| v.as_f64()) { inp.hole_diameter_mm = v; }
            if let Some(v) = args.get("pad_diameter_mm").and_then(|v| v.as_f64()) { inp.pad_diameter_mm = v; }
            if let Some(v) = args.get("antipad_diameter_mm").and_then(|v| v.as_f64()) { inp.antipad_diameter_mm = v; }
            if let Some(v) = args.get("via_height_mm").and_then(|v| v.as_f64()) { inp.via_height_mm = v; }
            if let Some(v) = args.get("parallel_vias").and_then(|v| v.as_u64()) { inp.parallel_vias = v as u32; }
            Ok(serde_json::to_value(calc_via_properties(&inp)).map_err(|e| e.to_string())?)
        }
        "saturn_spacing_pdn_inductor" => {
            let mode = args.get("mode").and_then(|v| v.as_str()).unwrap_or("spacing");
            match mode {
                "spacing" => {
                    let v = args.get("voltage").and_then(|v| v.as_f64()).unwrap_or(48.0);
                    let rms = args.get("is_ac_rms").and_then(|v| v.as_bool()).unwrap_or(false);
                    Ok(serde_json::to_value(calc_conductor_spacing(v, rms, SpacingClass::B2ExtBareLowAlt)).map_err(|e| e.to_string())?)
                }
                "padstack_bga" => Ok(serde_json::to_value(calc_padstack_bga(0.8, 0.5, true, 0.8, 0.1, 1, 0.8, 0.8)).map_err(|e| e.to_string())?),
                "pdn" => Ok(serde_json::to_value(calc_pdn_impedance(1.2, 10.0, 50.0, 5.0, 25.0, 0.1, 4.4, 100.0)).map_err(|e| e.to_string())?),
                "inductor" => {
                    let turns = args.get("turns").and_then(|v| v.as_f64()).unwrap_or(5.0);
                    Ok(serde_json::to_value(calc_planar_inductor(SpiralShape::Square, turns, 0.25, 0.25, 10.0)).map_err(|e| e.to_string())?)
                }
                _ => Ok(serde_json::to_value(calc_bandwidth_and_wavelength(150.0, 2.4, 3.4, 0.25, 7.0)).map_err(|e| e.to_string())?),
            }
        }
        "rtos_simulate" => {
            if let Some(s) = args.get("scheduler").and_then(|v| v.as_str()) {
                state.rtos_cfg.scheduler = match s.to_ascii_lowercase().as_str() {
                    "rm" => SchedulerKind::Rm,
                    "dm" => SchedulerKind::Dm,
                    "edf" => SchedulerKind::Edf,
                    "p-rm" | "prm" => SchedulerKind::PRm,
                    "p-edf" | "pedf" => SchedulerKind::PEdf,
                    "g-rm" | "grm" => SchedulerKind::GRm,
                    "g-edf" | "gedf" => SchedulerKind::GEdf,
                    "edzl" => SchedulerKind::Edzl,
                    "edf-us" => SchedulerKind::EdfUs,
                    "run" => SchedulerKind::Run,
                    "lre-tl" => SchedulerKind::LreTl,
                    _ => SchedulerKind::GEdf,
                };
            }
            if let Some(n) = args.get("cpus").and_then(|v| v.as_u64()) {
                state.rtos_cfg.processors = (0..n.clamp(1, 8) as u32).map(ProcessorSpec::standard).collect();
            }
            if let Some(d) = args.get("duration_ms").and_then(|v| v.as_f64()) {
                state.rtos_cfg.duration_ms = d.clamp(10.0, 2000.0);
            }
            Ok(serde_json::to_value(run_simulation(&state.rtos_cfg)).map_err(|e| e.to_string())?)
        }
        "rtos_analyze" => Ok(serde_json::to_value(analyze_schedulability(&state.rtos_cfg)).map_err(|e| e.to_string())?),
        "rtos_compare_schedulers" => Ok(serde_json::to_value(compare_schedulers(
            &state.rtos_cfg,
            &[SchedulerKind::PRm, SchedulerKind::PEdf, SchedulerKind::GRm, SchedulerKind::GEdf, SchedulerKind::Edzl, SchedulerKind::Run],
        )).map_err(|e| e.to_string())?),
        "rtos_generate_taskset" => {
            let n = args.get("n_tasks").and_then(|v| v.as_u64()).unwrap_or(6) as usize;
            let u = args.get("utilization").and_then(|v| v.as_f64()).unwrap_or(1.4);
            let seed = args.get("seed").and_then(|v| v.as_u64()).unwrap_or(42);
            state.rtos_cfg.tasks = generate_taskset(n, u, 10.0, 100.0, true, seed);
            Ok(serde_json::to_value(&state.rtos_cfg.tasks).map_err(|e| e.to_string())?)
        }
        "rtos_export" => {
            let fmt = args.get("format").and_then(|v| v.as_str()).unwrap_or("freertos");
            let code = match fmt {
                "zephyr" => generate_zephyr_c(&state.rtos_cfg),
                "xml" => export_simso_xml(&state.rtos_cfg),
                _ => generate_freertos_c(&state.rtos_cfg),
            };
            Ok(json!({ "format": fmt, "code": code }))
        }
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
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 49);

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

    #[test]
    fn mcp_v07_multi_mcu_spice_shove_and_live_step() {
        let mut state = McpState::default();
        // 1. Load live 3D board & run ARM Cortex-M multi-MCU sim
        let _ = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":10,"method":"tools/call",
            "params":{"name":"project_load_demo","arguments":{"demo":"mcu_3d_live"}}
        })).unwrap();
        let arm = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":11,"method":"tools/call",
            "params":{"name":"sim_mcu_multi","arguments":{"arch":"arm_cortex_m","duration_s":0.0002}}
        })).unwrap();
        assert!(arm["result"]["content"][0]["text"].as_str().unwrap().contains("ARM\\n"));

        // 2. Live step with ESP32-C3 RV32I
        let step = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":12,"method":"tools/call",
            "params":{"name":"sim_live_step","arguments":{"reset":true,"arch":"esp32_rv32","delta_us":200.0}}
        })).unwrap();
        assert!(step["result"]["content"][0]["text"].as_str().unwrap().contains("ESP\\n"));

        // 3. Push-and-shove route
        let shove = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":13,"method":"tools/call",
            "params":{"name":"pcb_shove_route","arguments":{"net":"SIG_X","layer":"F.Cu","width_mm":0.3,"x1":10.0,"y1":5.0,"x2":25.0,"y2":5.0}}
        })).unwrap();
        assert!(shove["result"]["isError"].is_null());

        // 4. SPICE .subckt import
        let imp = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":14,"method":"tools/call",
            "params":{"name":"spice_import_subckt","arguments":{"spice":".SUBCKT D1 A B\nR1 A B 1k\n.ENDS\nV1 IN 0 DC 5\nX1 IN OUT D1\nR2 OUT 0 1k\n"}}
        })).unwrap();
        assert!(imp["result"]["content"][0]["text"].as_str().unwrap().contains("D1"));
    }

    #[test]
    fn mcp_v08_registers_ide_and_datasheets() {
        let mut state = McpState::default();
        let _ = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":20,"method":"tools/call",
            "params":{"name":"project_load_demo","arguments":{"demo":"mcu_3d_live"}}
        })).unwrap();

        // Register write + read + codegen
        let w = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":21,"method":"tools/call",
            "params":{"name":"reg_write","arguments":{"arch":"arm_cortex_m","target":"GPIOA_ODR","value":1}}
        })).unwrap();
        assert!(w["result"]["isError"].is_null());
        let cg = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":22,"method":"tools/call",
            "params":{"name":"reg_generate_code","arguments":{"arch":"arm_cortex_m","target":"GPIOA_ODR"}}
        })).unwrap();
        assert!(cg["result"]["content"][0]["text"].as_str().unwrap().contains("GPIOA->ODR"));

        // PlatformIO IDE init + build + check + test
        let init = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":23,"method":"tools/call",
            "params":{"name":"ide_init_project","arguments":{"name":"MotorCtrl","board":"esp32-c3-devkitm-1","framework":"espidf"}}
        })).unwrap();
        assert!(init["result"]["isError"].is_null());
        let bld = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":24,"method":"tools/call",
            "params":{"name":"ide_build","arguments":{}}
        })).unwrap();
        assert!(bld["result"]["content"][0]["text"].as_str().unwrap().contains(r#""ok": true"#));

        // Datasheet lookup
        let ds = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":25,"method":"tools/call",
            "params":{"name":"datasheet_lookup","arguments":{"part":"STM32F407VG","pull_live":false}}
        })).unwrap();
        assert!(ds["result"]["content"][0]["text"].as_str().unwrap().contains("STMicroelectronics"));
    }

    #[test]
    fn mcp_v09_saturn_pcb_and_simso_rtos() {
        let mut state = McpState::default();
        let imp = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":30,"method":"tools/call",
            "params":{"name":"saturn_impedance","arguments":{"width_mm":0.28,"height_mm":0.15,"er":4.4,"target_z0_ohm":50.0}}
        })).unwrap();
        assert!(imp["result"]["content"][0]["text"].as_str().unwrap().contains("z0_ohm"));

        let sim = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":31,"method":"tools/call",
            "params":{"name":"rtos_simulate","arguments":{"scheduler":"g-edf","cpus":2,"duration_ms":100.0}}
        })).unwrap();
        assert!(sim["result"]["content"][0]["text"].as_str().unwrap().contains("total_deadline_misses"));

        let exp = handle_request(&mut state, &json!({
            "jsonrpc":"2.0","id":32,"method":"tools/call",
            "params":{"name":"rtos_export","arguments":{"format":"freertos"}}
        })).unwrap();
        assert!(exp["result"]["content"][0]["text"].as_str().unwrap().contains("xTaskCreatePinnedToCore"));
    }
}
