# Brodus — High-Performance Rust EDA, Live 3D Multi-MCU Simulator & Embedded IDE

[![Release](https://img.shields.io/github/v/release/ahmedtariqh/Brodus?style=flat-square&color=22c55e)](https://github.com/ahmedtariqh/Brodus/releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/built%20with-Rust-orange?style=flat-square)](https://www.rust-lang.org/)
[![Donate via PayPal](https://img.shields.io/badge/Donate-PayPal-00457C?style=flat-square&logo=paypal&logoColor=white)](https://www.paypal.com/donate/?business=ahmedtariq2009%40gmail.com&no_recurring=0&currency_code=USD)

**Brodus** is a lightweight, high-performance, Apache-2.0 licensed **Rust desktop EDA & Embedded Systems workbench** combining **Proteus VSM**-style live mixed-signal MCU simulation, **Altium Designer**-class 4-layer PCB layout & manufacturing, a **PlatformIO-compatible Embedded Systems IDE**, an **Animated Hardware Register Configurator**, a **BYOK Embedded AI Copilot with Datasheet Pulling**, and a **39-tool Model Context Protocol (MCP) server** — all in a single fast native binary with zero cloud lock-in.

---

## Support Brodus

If Brodus helps your electronics, PCB, or firmware projects, consider supporting ongoing development:

[![Donate with PayPal](https://img.shields.io/badge/Support%20via%20PayPal-ahmedtariq2009%40gmail.com-0070BA?style=for-the-badge&logo=paypal&logoColor=white)](https://www.paypal.com/donate/?business=ahmedtariq2009%40gmail.com&no_recurring=0&currency_code=USD)

- **PayPal Direct Link:** [Donate via PayPal](https://www.paypal.com/donate/?business=ahmedtariq2009%40gmail.com&no_recurring=0&currency_code=USD)
- **PayPal Account:** `ahmedtariq2009@gmail.com`

---

## Download & Install

Pre-built native installers and portable archives for **Windows**, **macOS (Apple Silicon)**, and **Linux** are published on every [GitHub Release](https://github.com/ahmedtariqh/Brodus/releases/latest):

| Platform | Native Installer | Portable Archive |
| :--- | :--- | :--- |
| **Windows (x86_64)** | `Brodus-vX.Y.Z-windows-x86_64.msi` | `brodus-vX.Y.Z-windows-x86_64.zip` |
| **macOS (arm64)** | `Brodus-vX.Y.Z-macos-arm64.dmg` | `brodus-vX.Y.Z-macos-arm64.tar.gz` |
| **Linux (x86_64)** | `brodus_X.Y.Z_amd64.deb` | `brodus-vX.Y.Z-linux-x86_64.tar.gz` |

Verify downloads against the `SHA256SUMS.txt` file attached to each release.

---

## Core Features

### 1. Live Interactive 3D PCB & Multi-MCU Co-Simulation
- **6 Virtual MCU Architectures** coupled to the nonlinear SPICE solver via Norton D/A and CMOS Schmitt-trigger A/D boundaries:
  - **ARM Cortex-M** (Thumb-16 ISA with STM32-style GPIO/USART MMIO via Intel HEX)
  - **AVR8** (`ATmega328P` 16-bit ISA via Intel HEX)
  - **Arduino** (`.ino` `setup()` / `loop()` cooperative runtime)
  - **PIC14** (`PIC16F877A` 14-bit banked SFR ISA via INHX32)
  - **ESP32-C3** (RISC-V `RV32I` 32-bit ISA via Intel HEX)
  - **ESP-IDF** (`app_main()` FreeRTOS/GPIO/UART cooperative runtime)
- **Real-Time 3D PCB View**: Orbitable 3D board showing live copper voltage heat-maps (`0V` cool blue → `Vdd` warm orange-red), animated current-flow pulses, glowing 3D LEDs with current-scaled radial halos, clickable 3D push-buttons, live MCU pin-state dots, floating voltage/current probe badges, mini-oscilloscope, and live UART console.

### 2. Animated Hardware Register Configuration Panel
- Interactive 60fps bit-level register configurator available standalone (**Registers** tab) and docked live while editing firmware (**Embedded IDE** tab).
- Datasheet-verified register maps & bit-field enum decoders for **ARM Cortex-M (STM32F4)**, **AVR8 / Arduino (ATmega328P)**, **PIC14 (PIC16F877A)**, and **ESP32-C3 (RISC-V)**.
- Smooth flip-card & rising/falling glow animations when bits change, live Hex/Dec input bar, hover tooltips with datasheet descriptions & reset values, **bidirectional live sync** (toggling `GPIOA_ODR.0`, `PORTB.0`, or `GPIO_OUT_REG.0` immediately lights up the 3D LED!), and one-click C / CMSIS / AVR / XC8 / ESP-IDF code generation injected directly into the IDE editor.

### 3. PlatformIO-Style End-to-End Embedded Systems IDE
- Full **`platformio.ini`** parser/serializer with `[platformio]`, `[env]` inheritance, `board_build.mcu`, `board_build.f_cpu`, `build_flags`, and `lib_deps`.
- **Board Registry** (10 boards: STM32F407VG Discovery, STM32F103C8 BluePill, Arduino Uno, Arduino Mega 2560, ESP32-C3-DevKitM-1, ESP32-S3-DevKitC-1, PIC16F877A, PIC16F84A, Raspberry Pi Pico RP2040, Nordic nRF52840 DK).
- **Library Manager** (`lib_deps` search/add/remove for Wire, SPI, FreeRTOS, ArduinoJson, Adafruit SSD1306, FastLED, STM32HAL, ESP-IDF-WiFi, CMSIS-DSP).
- **Build, Upload, Check & Test**: Built-in simulator compiler bridge with Flash/RAM usage progress bars, optional host toolchain detection (`pio`, `arm-none-eabi-gcc`, `avr-gcc`, `riscv32-esp-elf-gcc`), `pio check` static safety analyzer (`CHK001`–`CHK004`), `pio test` Unity unit test runner, Serial Monitor & Plotter, and breakpoints/step debugging.

### 4. Embedded AI Assistant (BYOK + Custom Providers + Datasheet Puller)
- Always-accessible **🤖 AI Assistant** dock panel supporting **BYOK** and **Custom Providers**:
  - **OpenAI**, **Anthropic (Claude)**, **Google Gemini**, **OpenRouter**, **Ollama / Local**, and any **Custom OpenAI/Anthropic/Gemini-compatible endpoint**.
  - API keys are stored strictly locally in your OS config directory (`ai_config.json`, `0600` on Unix) and never committed to repositories.
- **Component & MCU Datasheet Puller**: Built-in offline-first database of 16 core MCUs and discrete/analog components (STM32F407VG, STM32F103C8, ATmega328P, ESP32-C3, PIC16F877A, PIC16F84A, RP2040, NE555, LM358, 2N7000, IRF540N, 1N4148, 2N2222, L7805, AMS1117-3.3, SSD1306) plus live HTTP datasheet fetching & local caching.
- **Full App Control**: Multi-turn tool-calling agent running on a background thread that can inspect/edit schematics, load demos, run SPICE simulations, control Live 3D simulation & MCU architectures, autoroute/DRC PCBs, toggle live MCU register bits, build/check/test PlatformIO projects, and pull datasheets.

### 5. Nonlinear SPICE Solver, Altium-Class PCB Layout & Manufacturing
- **SPICE Engine**: Modified Nodal Analysis (MNA) with Newton-Raphson nonlinear solver supporting Resistors, Capacitors, Inductors, Diodes, LEDs, NPN BJTs, Level-1 Shichman-Hodges NMOS/PMOS MOSFETs, Op-Amps, Logic Gates, Push-Buttons, DC/AC/Transient/DC-Sweep analyses, and recursive **SPICE `.subckt` netlist import**.
- **PCB Layout**: 2-layer & 4-layer stackups (`F.Cu`, `In1.Cu`, `In2.Cu`, `B.Cu`), A* autorouter, **interactive Push-and-Shove trace routing**, GND copper pour with thermal reliefs, differential-pair length & skew DRC, and ratsnest airwires.
- **Manufacturing Exports**: KiCad `.kicad_pcb`, RS-274X Gerber layers, Excellon NC Drill (`.drl`), Pick-and-Place Centroid (`.csv`), BOM CSV, and SPICE `.cir` netlists.

### 6. Model Context Protocol (MCP) Server — 39 Tools
`brodus-mcp` exposes **39 JSON-RPC 2.0 stdio tools** (supporting both `Content-Length` and NDJSON framing) for external AI agents (Claude Desktop, Cursor, Gemini CLI, etc.):
- **Schematic & Project**: `catalog`, `project_load_demo`, `project_set`, `project_inspect`, `component_add`, `component_move`, `wire_add`, `design_erc`
- **SPICE & Multi-MCU Simulation**: `sim_dc`, `sim_transient`, `sim_ac`, `sim_dc_sweep`, `sim_mcu_hex`, `sim_mixed_signal`, `sim_mcu_multi`, `sim_live_step`, `spice_import_subckt`
- **Hardware Registers**: `reg_list`, `reg_read`, `reg_write`, `reg_generate_code`
- **PlatformIO Embedded IDE**: `ide_init_project`, `ide_build`, `ide_check`, `ide_test`, `ide_list_boards`, `ide_manage_lib`
- **Datasheets**: `datasheet_lookup`
- **PCB & Manufacturing**: `pcb_drc`, `pcb_autoroute`, `pcb_shove_route`, `pcb_copper_pour`, `pcb_set_stackup`, `pcb_set_net_rule`, `export_kicad`, `export_gerber`, `export_excellon`, `export_centroid`, `export_bom`, `export_spice`

Example MCP client configuration:

```json
{
  "mcpServers": {
    "brodus": {
      "command": "/path/to/brodus-mcp"
    }
  }
}
```

---

## Workspace Architecture

| Crate | Purpose |
| :--- | :--- |
| `crates/brodus-core` | Shared Schematic/PCB project graph, ERC, SPICE netlist export, and golden demos |
| `crates/brodus-sim` | Nonlinear MNA SPICE solver, 6-architecture `MultiMcu` engine, `.subckt` parser, and hardware register maps |
| `crates/brodus-pcb` | 4-layer DRC, A* autorouter, push-and-shove router, copper pour, KiCad/Gerber/Excellon/Centroid exporters |
| `crates/brodus-ide` | PlatformIO-style `platformio.ini`, board/library registries, project scaffolder, build/check/test, monitor & debugger |
| `crates/brodus-ai` | BYOK/Custom AI provider engine (OpenAI, Anthropic, Gemini, OpenRouter, Ollama), datasheet KB + live puller, async worker |
| `crates/brodus-mcp` | 39-tool Model Context Protocol (MCP) stdio server |
| `crates/brodus-app` | Cross-platform `eframe`/`egui` native desktop workbench |

---

## Build from Source

Requires Rust 1.75+ (2021 edition):

```bash
# Run all Rust workspace unit & integration tests
cargo test --workspace

# Launch the native Brodus desktop app
cargo run --release -p brodus-app

# Run the 39-tool MCP stdio server
cargo run --release -p brodus-mcp
```

Legacy browser prototype tests:

```bash
npm test
```

---

## License

Licensed under the [Apache License 2.0](LICENSE).
