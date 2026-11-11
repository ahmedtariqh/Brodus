# Brodus 0.4.0

Brodus is an Apache-2.0 licensed workbench for schematic capture, PCB layout, and analog circuit simulation. The editor runs locally in your browser and includes a routed RC pulse filter example.

## Open the app

Extract the release ZIP and open **dist/Brodus.html** in a browser. The standalone build includes the editor and solver. It needs no installation, account, server, or internet connection.

1. Select **Example** to load the RC pulse filter.
2. In **Schematic**, select a component to edit its value. Use **Wire** to connect two pins. Place a junction when three or more wires should connect. Press Enter to commit an inspector field.
3. In **Simulation**, choose **Transient**, **AC sweep**, or **DC operating point**, then select **Run analysis**. Toggle traces in the legend or download the waveform CSV.
4. In **PCB layout**, move footprints and route between pads on the same net. Click open board space to add bends. While routing, use **Add via and switch layer** to place a plated through via and continue on the other side.
5. Use **Save project** to download the editable project JSON. **Open** loads a saved file. The app also attempts to save the active project in browser storage.

**Keyboard** · W switches to Wire or Route, R rotates a selected part, V arms a via during routing, Esc cancels the current tool, Delete removes the selection, and Ctrl/Cmd+Z undoes an edit. Use the mouse wheel or toolbar to zoom and the Pan tool to move the view.

## Automation and MCP

Use **Automation** in the editor to define and preview reusable output jobs. The command line can run those jobs across assembly variants, check designs, and package releases with a file manifest. MCP clients can edit and check projects, simulate designs, and generate or retrieve releases through 36 tools.

See [Automation and MCP](docs/automation-and-mcp.md) for client configuration, the tools, examples, and Altium feature coverage.

## Cowork and design integration

Open **Cowork** from the schematic or PCB editor for rule-checked routing drafts and configurable alerts. Run the local server with a compatible model endpoint to add live sketching. Use **Integrations** for editable SPICE import, native CAD conversion, and STEP or IPC-2581 exports.

See [Cowork and integrations](docs/cowork-and-integrations.md) for setup, the supported formats, design-rule configuration, mobile controls, and the architecture decision.

## Reuse, project packages, BOM cost and routing

Use **Library** to capture snippets and modules or create a device from named pins. Use **Integrations** to open a full project ZIP or library, and **BOM cost** to estimate orders from price breaks. **Cowork** can route across both copper layers and shorten a selected trace.

See [Reuse, imports, pricing and routing](docs/reuse-import-pricing-routing.md) for the workflows, server settings, and supported formats.

## Manufacturing files

The browser exports a KiCad PCB, BOM CSV, and SPICE deck. Fabrication packaging uses **Node.js 20.3+** and **KiCad CLI 9+**. Run from the extracted Brodus directory.

```sh
npm run fab -- --demo rc-filter-fab
npm run fab -- path/to/project.copperlab.json my-board-fab
```

Each destination must be a new directory. The command runs Brodus's checks and then KiCad DRC before producing the board, JSON DRC report, Gerber layers, plated and non-plated Excellon drills, and BOM. Set `KICAD_CLI` if the executable is outside your PATH. The browser's direct PCB export is also suitable for further editing and DRC in KiCad. Compare the included generic footprint dimensions with your actual component datasheets before fabrication.

## Scope

The schematic library includes resistors, capacitors, inductors, independent DC voltage and current sources, a pulse source, two-pin connectors, ground, and junctions. The resistor, capacitor, inductor, and connector have simple through-hole footprints. Sources and schematic markers are simulation-only. Net labels name wired nets. All ground symbols share the same net.

PCB layout supports one rectangular two-layer board with manual tracks and plated vias. The built-in checks cover net validity, explicit route connectivity, minimum track width, and basic copper and board-edge clearance. Electrical checks cover unconnected pins, source shorts, missing ground, and label conflicts. The exported board uses a fixed 1.6 mm thickness.

The built-in solver covers linear circuits. It uses modified nodal analysis and fixed-step backward Euler for transients, with zero initial capacitor voltage and inductor current. Use a shorter step for faster dynamics. In AC analysis, voltage and current sources use their configured value as the real stimulus. The pulse source has a 100 µs delay, 1 µs rise and fall, 450 µs high time, and 1 ms period. The exported SPICE deck carries default analyses and can be edited in an external SPICE tool.

Advanced PCB constraints, native Altium and Proteus project import, nonlinear and mixed-signal simulation, MCU firmware execution, and commercial library coverage remain open work. See the [feature coverage and roadmap](docs/parity-roadmap.md).

## Develop

```sh
npm test
npm run build
npm start
```

The source development server listens at `http://127.0.0.1:4173`. The browser application and the test suite have no npm dependencies. The source is split into the project model, simulation, interchange, SVG rendering, and application controller. The same project graph drives the schematic, solver, and PCB. Source and license are included in the archive.
