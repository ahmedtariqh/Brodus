# Brodus v0.5.0 — Native Rust EDA Architecture (REA Parity Foundation)

Brodus v0.5.0 introduces a lightweight, high-performance, zero-runtime-overhead **Rust workspace** alongside the existing JavaScript/Node.js prototype (which remains intact with `npm test` passing).

## REA Evidence-Gated Methodology
Following the [Reverse Engineer Anything (REA)](https://github.com/morluto/rea/blob/main/.agents/skills/reverse-engineer-anything/SKILL.md) workflow, every subsystem is built against deterministic, verifiable golden fixtures rather than unchecked claims:

| Target Capability (Proteus / Altium) | Rust Crate | Verification / Golden Fixture |
| :--- | :--- | :--- |
| Multi-sheet Schematic, Netlist, ERC, BOM, SPICE | `brodus-core` | Engineering value parser, Union-Find netlist extraction, ERC rule checks |
| Nonlinear SPICE (Diodes, MOSFETs, DC/AC/Transient) | `brodus-sim` | Silicon diode forward drop (~0.68 V), RC `-3.01 dB` cutoff at $f_c = \frac{1}{2\pi RC}$, transient pulse peak, DC voltage divider |
| Proteus VSM-style Virtual MCU Co-Simulation | `brodus-sim::mcu` | Virtual AVR core (`DDRB`/`PORTB`/`PINB`, UART TX, A/D-D/A bridges) emitting `BRODUS\n` and toggling `PORTB.0` |
| Altium-style Multi-Layer PCB DRC & 3D Autorouter | `brodus-pcb` | Track width, edge clearance, keepouts, segment-to-segment clearance, Prim's MST ratsnest, 3D A* router with automatic vias, KiCad `.kicad_pcb` & Gerber RS-274X export |
| Native AI/Automation MCP Connector | `brodus-mcp` | JSON-RPC 2.0 stdio server exposing 15 EDA, ERC/DRC, autoroute, SPICE, MCU, and export tools |
| Native Cross-Platform Desktop Workbench | `brodus-app` | Single-binary `eframe`/`egui` app (Schematic, PCB Layout, Oscilloscope + MCU Console, Manufacturing) for Linux, Windows, and macOS |

## Quick Start

```bash
# Run all Rust unit & golden-fixture tests
cargo test --workspace

# Launch the native desktop EDA workbench
cargo run --release -p brodus-app

# Run the native MCP stdio server
cargo run --release -p brodus-mcp
```

## MCP Client Configuration
```json
{
  "mcpServers": {
    "brodus-rust": {
      "command": "/path/to/brodus-mcp",
      "args": []
    }
  }
}
```
