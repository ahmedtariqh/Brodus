# Brodus feature coverage and parity roadmap

The target is a unified workflow for professional PCB design and firmware-aware virtual prototyping. Brodus 0.4 shows a single project can drive schematic connectivity, board routing, analog simulation, and fabrication exports. Full parity requires more engines, data, and acceptance fixtures.

## Evidence and scope

The public product documentation below establishes feature families. No shipped Altium or Proteus artifact was available for binary or runtime analysis. The design is an independent implementation. Vendor libraries, models, UI assets, and internal code are outside this release. Each future compatibility claim should specify the vendor version, the input, the observable behavior, and a reproducible comparison fixture. Treat licensed model and part coverage as a separately tracked data problem.

| Capability | Brodus 0.4 | Required for broader parity |
| --- | --- | --- |
| Schematic capture | One sheet, component placement, explicit wires and junctions, net labels, rotation, net highlighting, basic electrical checks | Hierarchical and multi-sheet designs, ports and buses, variants, reusable blocks, pin electrical types, constraint classes, annotations and cross-probing |
| Libraries | Built-ins, custom named-pin devices, portable snippet/module/device libraries, KiCad library import subset | Search, library management and versioning, custom multi-unit parts, SMD footprints, 3D and simulation model associations, documented metadata and library provenance |
| PCB placement and routing | Two-layer rectangular board, via-aware autorouting, trace optimization, copper visibility, ratsnest and keepouts | Polygon outlines, flex regions and bends, arbitrary stackups, pads and via stacks, blind/buried and microvias, zone fill, teardrops, keepouts, push-and-shove routing, autorouting, tuning and routing groups |
| Electrical and board rules | Basic ERC and geometric PCB checks. KiCad DRC gates fabrication | Net classes and conditional rules, design variants, fabrication profiles, impedance and differential pair constraints, path-based timing, creepage, assembly constraints, electrical parity and DFM |
| Analog simulation | RLC and independent sources, operating point, transient, AC response, plots, waveform CSV, SPICE deck export | Full SPICE backend, nonlinear components, model libraries and subcircuits, sweeps, noise, Monte Carlo and convergence diagnostics, advanced graph and probe controls |
| Mixed signal and virtual hardware | Analog voltage plots | Event-driven logic, analog/digital bridges, virtual oscilloscope and logic analyzer, signal generation and protocol decoding, interactive controls, displays, motors, sensors and peripheral models |
| Firmware and debugging | Open | Emulator-backed execution, initially AVR GPIO and timers. Then cycle-level scheduling, interrupts, ADC/PWM, UART/I²C/SPI, breakpoints, watchpoints, firmware ELF/HEX loading and device families |
| High-speed and power | Open | Differential-pair routing, length and skew matching, signal paths through series components, transmission-line models, signal and power integrity, and PDN analysis |
| Mechanical and assemblies | 2D board view | Board and component 3D, STEP interchange, mechanical collision and enclosure checks, multi-board interconnects, harness design and assembly documentation |
| Manufacturing | Output jobs, assembly variants, release manifests, KiCad board, BOM, placement CSV, Gerber and Excellon drill | Repeatable outputs per variant, assembly drawings, placement files, test points and test data, ODB++ and IPC-2581 workflows, panels and complete fabrication release jobs |
| Interoperability | Editable Brodus and linear SPICE imports, native KiCad schematic and PCB, Altium PcbDoc and EAGLE BRD conversion adapters, STEP and IPC-2581 | Loss-aware KiCad import and round trips, documented interchange formats, and compatibility tests for authorized Altium and Proteus fixtures |
| Team and lifecycle | Local MCP revision history, change preview, atomic commit, and release bundles | Libraries with review and provenance, revisions and diffs, shared review, permissions, release approvals, traceability, and scripting/automation APIs |
| Embedded systems and IoT | Open | Visual embedded workflows, remote front panels, runtime dashboards, and device/network models where engines and licenses permit them |

For automation and scripting coverage, see [Automation and MCP](automation-and-mcp.md). For the importer and agent architecture, see [Cowork and integrations](cowork-and-integrations.md).

## Build order and acceptance gates

1. **Project and interchange.** Add stable IDs for sheets, instances, nets, board objects, and revision migrations. Build editable custom parts and a small licensed library. Gate each supported import format on golden projects and explicit diagnostics for dropped data.
2. **Production PCB workflows.** Use KiCad as the reference for file and fabrication interoperability. Evaluate its routing and checking engines behind an explicit process boundary. Add zones, rule scopes, stackups, multi-layer routing, and full manufacturing outputs. Gate with independent geometry comparisons, known failing fixtures, and DRC-clean boards with known reference netlists.
3. **Full SPICE and instruments.** Integrate an isolated ngspice runner with a bounded job protocol. Model selection, pin mappings and resource limits belong in the project and runner contracts. Gate on reference waveforms, mixed-signal event ordering, instrument measurements, and clear convergence failures.
4. **Firmware co-simulation.** Start with one AVR device and observable GPIO, timers, and serial I/O. Define a scheduler for MCU cycle events and analog integration boundaries. Gate with a compiled blink and interrupt fixture, UART timing, and analog threshold transitions. Add peripheral models and more chip families individually.
5. **Advanced design and release.** Add tuned routing, RF/high-speed rules, flex and multi-board modeling, ECAD/MCAD exchange, variants, assembly data, and team releases. Add a representative fixture for each workflow, including documentation, external export verification, and regression limits.

## References

- [Reverse Engineer Anything](https://github.com/morluto/rea/blob/main/.agents/skills/reverse-engineer-anything/SKILL.md)
- [Altium Designer documentation](https://www.altium.com/documentation/altium-designer)
- [Altium interactive routing](https://www.altium.com/documentation/altium-designer/pcb/routing/interactive)
- [Altium xSignals](https://www.altium.com/documentation/altium-designer/pcb/high-speed-design/xsignals)
- [Altium rigid-flex](https://www.altium.com/documentation/altium-designer/pcb/rigid-flex-design)
- [Altium multi-board design](https://www.altium.com/documentation/altium-designer/multi-board-design)
- [Altium harness design](https://www.altium.com/documentation/altium-designer/harness-design)
- [Altium manufacturing output jobs](https://www.altium.com/documentation/altium-designer/preparing-for-manufacture/output-jobs)
- [Labcenter Proteus product overview](https://www.labcenter.com/)
- [Labcenter VSM microcontroller families](https://www.labcenter.com/microprocessors/)
- [Labcenter Proteus VSM technical overview](https://www.labcenter.com/downloads/proteusVsm.pdf)
- [KiCad board file format](https://dev-docs.kicad.org/en/file-formats/sexpr-pcb/index.html)
- [KiCad command-line interface](https://docs.kicad.org/9.0/en/cli/cli.pdf)
- [ngspice documentation](https://ngspice.sourceforge.io/docs/ngspice-manual.pdf)
