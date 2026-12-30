# Brodus

[![Release](https://img.shields.io/github/v/release/ahmedtariqh/Brodus?style=flat-square&color=22c55e)](https://github.com/ahmedtariqh/Brodus/releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/built%20with-Rust-orange?style=flat-square)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-475569?style=flat-square)](https://github.com/ahmedtariqh/Brodus/releases/latest)

**Brodus** is a fast, Apache-2.0 licensed **Rust desktop EDA & Embedded Systems workbench** combining **Altium Designer**-style schematic capture and 4-layer PCB layout, **Proteus VSM**-style live mixed-signal multi-MCU simulation, an **Animated Hardware Register Configurator**, a **PlatformIO-compatible Embedded IDE**, a **BYOK Embedded AI Copilot with Datasheet Pulling**, and a **49-tool MCP server** — all in a single native binary with zero cloud lock-in.

---

## Table of Contents

- [Features](#features)
- [Latest Features / What's New (v0.10.0)](#latest-features--whats-new-v090)
- [Folder & Architecture Structure](#folder--architecture-structure)
- [Getting Started](#getting-started)
- [Documentation](#documentation)
- [Contributing](#contributing)
- [Support & Donation](#support--donation)
- [License](#license)

---

## Features

- **Altium & Proteus-Inspired Native Desktop Workbench**: Classic menu bar (`File`, `Edit`, `View`, `Place`, `Design`, `Route`, `Simulate`, `Tools`, `Window`, `Help`), single-row vector icon toolbar, colored document tabs (`SCH`, `PCB`, `3D`, `SIM`, `REG`, `IDE`, `OUT`), dockable `Projects` / `Devices (P)` navigator, live editable `Properties` inspector, collapsible `Messages` / `ERC` / `DRC` / `UART` dock, and always-visible simulation VCR transport bar.
- **IEEE/IEC Multi-Sheet Schematic Capture**: Vector symbols for all 19 component kinds, Manhattan orthogonal routing with junction dots, `Altium Dark` and `Proteus Light Paper` themes, dynamic title block with zone grid (`A–D`, `1–6`), multi-sheet tabs (`Main`, `+ Sheet`), live pin logic state dots (red HIGH / blue LOW), hover voltage probes, ghost placement preview, and interactive push-buttons right on the sheet.
- **4-Layer PCB Editor with Push-and-Shove Routing**: Bottom layer stack tabs (`F.Cu`, `In1.Cu`, `In2.Cu`, `B.Cu`), Single-Layer Mode (`Shift+S`), interactive push-and-shove trace routing (`T`, 45° chamfer / 90° orthogonal), via placement (`V`), keepout zones, copper pours with thermal reliefs, rounded-square Pin-1 ENIG pads, mechanical dimension callouts, DRC violation markers, and A* autorouting.
- **Z-Layered Live Interactive 3D PCB View**: Physically layered FR-4 board with mounting holes, solder mask presets (Green, Matte Black, Blue, Red, Purple, White), copper voltage heat-map (`0V` → `Vdd`), animated current-flow pulses, axial resistor color bands, IC leads & live GPIO dots, glowing domed LEDs, clickable 3D push-buttons, camera presets (`Top`/`Bottom`/`Iso`/`Front`), and docked live oscilloscope + UART console.
- **6 Virtual MCU Architectures & Nonlinear SPICE**: ARM Cortex-M (Thumb-16), AVR8 (`ATmega328P`), Arduino (`.ino`), PIC14 (`PIC16F877A`), ESP32-C3 (`RV32I`), and ESP-IDF coupled to a Newton-Raphson MNA SPICE engine (R, C, L, Diodes, LEDs, NPN BJTs, Level-1 NMOS/PMOS MOSFETs, Op-Amps, Logic Gates, `.subckt` import).
- **Virtual Instruments Suite**: Multi-channel phosphor-grid Oscilloscope with hover crosshair cursor & Min/Max/Vpp/RMS measurements, dual-pane AC Bode Plot (Magnitude dB & Phase° with `-3 dB` corner detection), DC Operating Point table, interactive DC Sweep plotter, stacked Logic Analyzer (`PB0..PB7`), and Firmware / UART console.
- **Animated Hardware Register Configurator**: 60fps bit-level register maps and enum decoders for ARM Cortex-M, AVR8/Arduino, PIC14, and ESP32-C3 with bidirectional live simulation sync and one-click C code generation.
- **PlatformIO-Style Embedded IDE**: `platformio.ini` parser/serializer, 10-board registry, library manager (`lib_deps`), Flash/RAM usage bars, `pio check` static safety analyzer, `pio test` Unity runner, Serial Monitor, and step debugging.
- **BYOK Embedded AI Assistant & Datasheet Puller**: Supports OpenAI, Anthropic, Google Gemini, OpenRouter, Ollama/Local, and custom compatible endpoints with 16 built-in MCU/component datasheets plus live HTTP fetching.
- **39-Tool MCP Server (`brodus-mcp`)**: JSON-RPC 2.0 stdio server (`Content-Length` and NDJSON framing) exposing schematic, simulation, register, IDE, datasheet, PCB, and manufacturing tools.

---

## Latest Features / What's New (v0.10.0)

- **Complete Altium + Proteus Desktop Shell Overhaul**: Replaced the flat button strip and bare default `egui` panels with a cohesive dark-slate CAD UI, vector icon toolbar (zero emoji chrome), full menu bar with shortcuts, document tabs, cross-probing `Projects` / `Devices (P)` navigator, editable `Properties` inspector (Designator rename with wire cascade, Value, Sheet, DNP, SCH/PCB coords, key/value Parameters), collapsible `Messages` / `ERC` / `DRC` / `UART` dock, and always-visible Proteus VCR simulation transport bar (`F12`/`F10`).
- **Fixed Z-Layered 3D PCB Renderer**: Eliminated the painter-sorting bug where the FR-4 substrate could cover traces and components; added axial resistor color bands, IC gull-wing leads + pin-1 dimple, blue electrolytic capacitors, glowing LED domes, mounting holes, voltage legend, 6 solder mask colors, camera presets, and gridded live scope footer.
- **IEEE/IEC Schematic Symbols & Multi-Sheet Tabs**: Replaced placeholder rectangles with 19 crisp rotated vector symbols, DIP-notched MCU packages (`PB0..PB3` aligned for clean left-to-right demo flow), multi-sheet tabs (`+ Sheet`), improved `RC_NODE` / `PB1_BTN` Manhattan wire label placement, dynamic title block spacing, live pin logic dots, and `Proteus Light Paper` / `Altium Dark` theme toggle.
- **Interactive Push-and-Shove PCB Editor**: Wired `brodus_pcb::shove_route_segment` into interactive routing (`T`), added bottom layer stack tabs, Single-Layer Mode (`Shift+S`), via/keepout placement, and DRC markers.
- **Virtual Instruments Upgrade**: Added dual-pane AC Bode Plot (with `-100 dB` floor clamping and excitation hint), interactive DC Sweep plotter, hover oscilloscope cursors & measurements, and stacked `PB0..PB7` Logic Analyzer.
- **Native Windows PE Icon & Version Info**: Added multi-resolution `crates/brodus-app/assets/brodus.ico` (16–256 px) plus `crates/brodus-app/build.rs` to embed `RT_GROUP_ICON` and `VS_VERSION_INFO` directly into `brodus-app.exe`, alongside an in-window procedural icon.

---

## Folder & Architecture Structure

```text
.
├── .github/
│   └── workflows/
│       └── rust-release.yml      # Cross-platform CI tests & release packaging (MSI/DMG/DEB/tar/zip)
├── crates/
│   ├── brodus-app/               # Native eframe/egui desktop workbench
│   │   ├── assets/brodus.ico     # Multi-resolution Windows app icon (16..256 px)
│   │   ├── build.rs              # Windows PE RT_GROUP_ICON & VERSIONINFO embedder
│   │   └── src/
│   │       ├── main.rs           # App shell, menus, docks, schematic canvas, shortcuts, AI bridge
│   │       ├── theme.rs          # Dark-slate palette, visuals, vector CAD icons, procedural icon
│   │       ├── symbols.rs        # IEEE/IEC vector schematic symbols, frame/title block, logic dots
│   │       ├── pcb_view.rs       # 2D PCB editor, layer tabs, push-and-shove routing, DRC markers
│   │       ├── pcb_3d.rs         # Z-layered live 3D PCB viewer & mini oscilloscope
│   │       ├── sim_view.rs       # Oscilloscope, AC Bode plot, DC Op-Point/Sweep, Logic Analyzer
│   │       └── panels.rs         # Registers configurator, PlatformIO IDE & AI Copilot panels
│   ├── brodus-core/              # Shared project graph, ERC, netlist, demos & exporters
│   ├── brodus-sim/               # Nonlinear MNA SPICE solver, 6-arch MultiMcu & register maps
│   ├── brodus-pcb/               # 4-layer DRC, A* autorouter, push-shove router & CAM exports
│   ├── brodus-ide/               # PlatformIO-compatible INI, boards, libs, build/check/test
│   ├── brodus-ai/                # BYOK/Custom AI client, datasheet KB + live puller & worker
│   └── brodus-mcp/               # 49-tool MCP JSON-RPC 2.0 stdio server
├── docs/                         # Architecture, MCP, integrations & parity roadmap docs
├── examples/                     # Sample MCP and job specification files
├── scripts/                      # Helper Node.js / Python scripts for legacy web workbench
├── src/                          # Legacy browser prototype source
├── test/                         # Legacy Node.js test suite
├── Cargo.toml                    # Rust workspace manifest (v0.10.0)
├── index.html                    # Legacy browser prototype entry
├── package.json                  # Legacy web scripts & test runner
├── LICENSE                       # Apache-2.0 license
└── README.md                     # Project documentation
```

---

## Getting Started

### Download Pre-Built Binaries

Pre-built native installers and portable archives for **Windows**, **macOS (Apple Silicon)**, and **Linux** are published on every [GitHub Release](https://github.com/ahmedtariqh/Brodus/releases/latest):

| Platform | Native Installer | Portable Archive |
| :--- | :--- | :--- |
| **Windows (x86_64)** | `Brodus-vX.Y.Z-windows-x86_64.msi` | `brodus-vX.Y.Z-windows-x86_64.zip` |
| **macOS (arm64)** | `Brodus-vX.Y.Z-macos-arm64.dmg` | `brodus-vX.Y.Z-macos-arm64.tar.gz` |
| **Linux (x86_64)** | `brodus_X.Y.Z_amd64.deb` | `brodus-vX.Y.Z-linux-x86_64.tar.gz` |

Verify downloads against the `SHA256SUMS.txt` file attached to each release.

### Prerequisites

- **Rust 1.75+** (2021 edition) via `rustup`
- **Linux GUI build deps** (Debian/Ubuntu): `libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev libgtk-3-dev`
- **Windows**: MSVC toolchain (Windows SDK `rc.exe` is auto-detected for embedding the `.exe` icon)
- **Node.js** (optional, for running legacy `npm test` checks)

### Installation

```bash
git clone https://github.com/ahmedtariqh/Brodus.git
cd Brodus
```

### Environment Configuration

No environment variables are required to run Brodus. AI Copilot API keys and custom endpoints are configured locally inside the app (**AI Copilot → BYOK / Provider**) and saved only in your OS config directory (`ai_config.json`, `0600` on Unix).

### Running Locally

```bash
# Launch the native Brodus desktop workbench
cargo run --release -p brodus-app

# Run the 49-tool MCP stdio server
cargo run --release -p brodus-mcp
```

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

### Building / Production

```bash
cargo build --release -p brodus-app -p brodus-mcp
```

### Running Tests

```bash
# Run all Rust workspace unit & integration tests
cargo test --workspace

# Run legacy Node.js regression tests
npm test
```

---

## Documentation

- [Rust Architecture](docs/rust-architecture.md)
- [Automation & MCP](docs/automation-and-mcp.md)
- [Cowork & Integrations](docs/cowork-and-integrations.md)
- [Feature Coverage & Parity Roadmap](docs/parity-roadmap.md)
- [Reuse, Import, Pricing & Routing](docs/reuse-import-pricing-routing.md)
- [Verification Notes](docs/verification.md)

---

## Contributing

Contributions are welcome:

1. Fork the repository.
2. Create a feature or fix branch (`git checkout -b feature/amazing-feature` or `fix/issue-description`).
3. Commit changes following Conventional Commits (e.g. `feat: ...`, `fix: ...`).
4. Ensure tests pass (`cargo test --workspace` and `npm test`).
5. Push to your branch and open a Pull Request with a clear description.

---

## Support & Donation

If Brodus helps your electronics, PCB, or firmware projects, consider supporting ongoing development:

[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20a%20Coffee-ffdd00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/ahmedtariqh)
[![Donate with PayPal](https://img.shields.io/badge/Support%20via%20PayPal-ahmedtariq2009%40gmail.com-0070BA?style=for-the-badge&logo=paypal&logoColor=white)](https://www.paypal.com/donate/?business=ahmedtariq2009%40gmail.com&no_recurring=0&currency_code=USD)

- **Buy Me a Coffee:** [Support the project on Buy Me a Coffee](https://buymeacoffee.com/ahmedtariqh)
- **PayPal Direct Link:** [Donate via PayPal](https://www.paypal.com/donate/?business=ahmedtariq2009%40gmail.com&no_recurring=0&currency_code=USD)
- **PayPal Account:** `ahmedtariq2009@gmail.com`

---

## License

Licensed under the [Apache License 2.0](LICENSE).


## Saturn PCB Toolkit (`brodus-saturn`) & SimSo RTOS Simulator (`brodus-rtos`) — New in v0.10.0

- **Saturn PCB Engineering Toolkit (`brodus-saturn`)**: All 20 Saturn PCB v8.48 calculators in pure Rust — IPC-2152 & IPC-2221A/B conductor properties, Hammerstad-Jensen microstrip/stripline/CPW impedance + inverse target $Z_0$ width solver, 6-topology differential pairs & crosstalk (NEXT/FEXT/$L_{sat}$), via & differential via parasitics + thermal arrays, IPC-2221B/C Table 6-1 spacing, IPC-7351A padstack & BGA escape routing, PDN target impedance & plane capacitance, planar spiral inductors (Modified Wheeler & Mohan), bandwidth/wavelength, Onderdonk fusing current, thermal management, embedded resistors, PPM/XTAL, Pi/T pad attenuators, reactance, and AWG wire gauge tables.
- **SimSo Multiprocessor RTOS Simulator (`brodus-rtos`)**: Deterministic discrete-event scheduling kernel with 20 real-time schedulers (`RM`, `DM`, `FP`, `EDF`, `P-RM`, `P-DM`, `P-FP`, `P-EDF`, `G-RM`, `G-DM`, `G-FP`, `G-EDF`, `G-FL`, `EDZL`, `EDF-US`, `LLF`, `M-LLF`, `RUN`, `LRE-TL`, `BF`), bin-packing heuristics, context-switch/migration overheads, PIP & PCP/SRP resource locking, UUniFast & RandFixedSum task generators, exact analytical schedulability tests (Liu-Layland, Hyperbolic, RTA, EDF-DBF, GFB, Baker), 60fps zoomable Gantt chart, SimSo `.xml` export, and FreeRTOS / Zephyr C code generation.
