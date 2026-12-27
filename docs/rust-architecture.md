# Brodus v0.6.0 — Native Rust EDA Architecture (Proteus VSM + Altium Designer REA Parity)

Brodus v0.6.0 delivers a lightweight, high-performance, cross-platform **Rust EDA workspace** alongside the existing JavaScript/Node.js suite (which remains 100% intact with `npm test` passing).

## REA Evidence-Gated Capability Matrix
Every subsystem is audited and verified against deterministic golden fixtures following the [Reverse Engineer Anything (REA)](https://github.com/morluto/rea/blob/main/.agents/skills/reverse-engineer-anything/SKILL.md) methodology:

| Target Capability (Proteus VSM / Altium Designer) | Rust Crate | Verified Golden Fixtures & Tests |
| :--- | :--- | :--- |
| Multi-sheet Schematic, Netlist Label Merging, ERC, BOM, SPICE | `brodus-core` | Strict engineering value parser, Union-Find netlist with label merging, unrotated local pad offsets, ERC |
| Nonlinear SPICE (Diodes, Ebers-Moll NPN BJT, NMOS, Op-Amp, Logic Gates, DC/AC/Transient/Sweep) | `brodus-sim` | Silicon diode forward drop, DC-linearized AC diode small-signal, RC `-3.01 dB` cutoff, NPN CE bias, Inverting Op-Amp `-2.0 V`, DC resistor sweep |
| Proteus VSM Real Intel HEX AVR8 Core + Mixed-Signal Co-Simulation | `brodus-sim::ihex`, `brodus-sim::mcu` | Checksum-verified Intel HEX loader + 16-bit AVR8 ISA (`LDI`/`OUT`/`IN`/`EOR`/`ADD`/`SUBI`/`CPI`/`BRNE`/`RJMP`/`SBI`/`CBI`/`LDS`/`STS`), Norton 25 Ω D/A + CMOS Schmitt A/D bridge |
| Altium-style 4-Layer PCB, Copper Pour, Diff-Pair Skew DRC, 3D A* Autorouter, Manufacturing Exports | `brodus-pcb` | Layer-aware copper connectivity, pad/trace/via/keepout/diff-pair skew DRC, obstacle-inflated 3D A* autorouter, GND copper pour with thermal reliefs, KiCad `.kicad_pcb` (4-layer, no double-rotation), dynamic-aperture RS-274X Gerber, Excellon `.drl`, Pick-and-Place Centroid `.csv` |
| Native Dual-Framing MCP Server (24 Tools) | `brodus-mcp` | Auto-detected `Content-Length` + NDJSON JSON-RPC 2.0 transport, strict `-32700`/`-32600`/`-32601` error codes, full editing/sim/PCB/export toolset |
| Native Desktop Workbench + Interactive 3D PCB Viewer | `brodus-app` | Interactive Schematic & PCB drag/wire/rotate/delete/zoom/pan, Parts Palette, Undo/Redo stack, pure-Rust 3D orbit PCB viewer, live Intel HEX MCU console |

## Quick Start
```bash
cargo test --workspace
cargo run --release -p brodus-app
cargo run --release -p brodus-mcp
```
