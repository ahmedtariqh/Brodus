# Brodus 0.4 cowork and integrations

## Start the workbench

Open `dist/Brodus.html` for the offline editor, route drafts, alerts, simulation, and editable imports. Start the local server for live model requests or native CAD integration.

```sh
npm start
```

Open `http://127.0.0.1:4173`. The server uses Node.js 20.3+ and binds to loopback. On narrow screens, use **Tools**, **Inspector**, and **Cowork** to open the panels. In **Pan** mode, drag with one finger or pinch with two. Use **Fit** to return to the full design. Native conversion requires KiCad CLI. Third-party board conversion prefers the KiCad 10 import command and can use KiCad 9's `pcbnew` Python module. Set `KICAD_CLI` or `KICAD_PYTHON` if these executables are installed outside their default locations.

For phone access to the live server, use a private HTTPS reverse proxy that reaches the desktop's loopback server and preserves the public Host header. Set `BRODUS_WEB_ORIGIN` to the exact HTTPS origin and set a random `BRODUS_WEB_TOKEN` of 32 or more characters. Sign in with user name `brodus` and that token. The browser and MCP maintain separate project stores. Use editor JSON and MCP import or replace to exchange revisions.

## Sketch and route with a model

Configure an OpenAI-compatible Chat Completions endpoint, with a specific model and an optional key. The URL can be the API base or the full Chat Completions URL. Loopback model hosts may use HTTP. A remote model requires HTTPS.

```sh
export BRODUS_LLM_URL=http://127.0.0.1:11434/v1
export BRODUS_LLM_MODEL=your-installed-model
# For a hosted provider, set BRODUS_LLM_KEY in the server environment.
npm start
```

If the provider lacks JSON mode, set `BRODUS_LLM_JSON_MODE=off`. The server still requires valid JSON. Keys stay in the server environment. The user approves sharing per request. The provider receives the prompt, board bounds and rules, symbol references and values, placement coordinates, and connected nets. Project names, custom component parameters, and unrelated documents are excluded from the model payload.

1. In **Schematic** or **PCB layout**, open **Cowork**.
2. Enter a sketch or routing request, enable sharing for that request, and select **Ask model**. The workbench reports drafting and validation progress. You can cancel while waiting.
3. Select **View draft on canvas** to inspect the proposed geometry. Hide the preview to edit the current design. Select **Apply reviewed edits** to commit the proposal or discard it.
4. Use **Preview unrouted nets** for offline route proposals. This uses the same deterministic routing and approval flow.

The model proposes supported symbols and wires, or requests connections between pads. The router generates tracks using bounded A* search on the two existing copper layers, with a spatial obstacle index. It can choose either allowed layer for each route and can route to an existing via. The router can insert plated vias within a configured budget. Push-and-shove, route length matching, differential pair routing, and stackups beyond two copper layers remain outside the cowork router. Unsolved connections are reported individually.

## Constraints and alerts

The board inspector accepts per-net minimum width and layer rules and rectangular track keepouts. For example, the following configuration limits the `IN` net to back copper and defines a keepout on both layers.

```json
{
  "nets": [{ "name": "IN", "minWidth": 0.55, "layer": "B.Cu" }],
  "keepouts": [{ "x": 13, "y": 11.5, "width": 3, "height": 3 }]
}
```

All board measurements are in millimeters. Keepouts can name a single layer. Net names match exactly. Brodus checks the project-wide clearance, board edges, same-net connectivity, per-net width and layer, and track keepouts. The proposal gate also rejects new blocking errors, overlapping symbols, and merges of previously connected nets. It rechecks the same snapshot when applying. Open nets may remain after a partial sketch or route proposal. The fabrication job performs separate checks and KiCad DRC.

Use **Alert preferences** to show or hide electrical, routing, layout, and efficiency advice and adjust the detour ratio. A detour suggestion compares the routed length with the straight-line distance. An obstacle or signal constraint may justify that length. Preferences affect advice and do not weaken fabrication or cowork gates.

Applicable design standards depend on the product, board stackup, use environment, voltage, fabrication capabilities, and governing standards. Enter independently established numeric constraints. The cowork gate does not calculate creepage, impedance, thermal margin, EMC, safety isolation, or general IPC and IEC compliance. Use the board's independent engineering review and release checks for those decisions.

For project ZIPs, native libraries, and advanced routing, see [Reuse, imports, pricing and routing](reuse-import-pricing-routing.md).

## Import and integration matrix

| Format | Handling | Outputs and scope |
| --- | --- | --- |
| Brodus JSON | Opens directly in the editor | Full editable Brodus project |
| Linear SPICE deck | Converts to an editable schematic | RLC and supported independent sources, original references stored as parameters, import notes for analysis directives. Unsupported devices, includes, and expressions are rejected. |
| KiCad PCB | Retains the native board bytes | DRC report, SVG preview, board-only STEP, IPC-2581, manifest |
| KiCad schematic | Retains the native schematic bytes | ERC report, PDF, XML netlist, manifest. Supports a self-contained single schematic. |
| Altium Designer PcbDoc | Converts through the KiCad importer when available | Converted KiCad board, available diagnostics, DRC, SVG, board-only STEP, IPC-2581 |
| EAGLE XML BRD | Converts through the KiCad importer when available | Converted KiCad board, available diagnostics, DRC, SVG, board-only STEP, IPC-2581 |
| Brodus PCB to external systems | Select **Generate for current PCB** under Integrations | KiCad PCB, DRC, STEP envelope for MCAD, IPC-2581 for downstream manufacturing |

Native CAD imports stay native and can be edited in KiCad. This preserves the native representation and avoids flattening unsupported layers, footprints, zones, and other data into Brodus's two-layer workbench. Vendor conversion can lose data. Review the imported board, diagnostics, and original rules. Brodus accepts trusted design files from the local user. The browser retains up to eight native import results per server session. The CLI and MCP write persistent outputs. A preview or interchange artifact does not indicate that the design passed DRC.

For a one-off import or automated file intake:

```sh
npm run import -- path/to/design.PcbDoc imported-design
npm run import:watch -- ./inbox ./converted
```

The watcher scans a dedicated local inbox for supported extensions and waits for stable files before importing. Each output directory contains a name and content hash suffix. Source files stay in the inbox. Stop the watcher with Ctrl+C.

## MCP tools

The existing configuration remains valid. Set the model environment variables for the MCP process if agents need the provider. In addition to the project, editing, checking, simulation, and automation tools, Brodus exposes:

- `design_alerts` for configurable diagnostics and suggestions.
- `cowork_route` and `cowork_ask` for revision-based drafts. Provide `share: true` only after the user authorizes the model request.
- `cowork_apply` for reviewed drafts. Provide the original `baseRevision` and `reviewed: true` after human review.
- `integration_catalog`, `integration_import`, `integration_board`, and `integration_artifact_read` for native integration and artifact retrieval.

## Architecture decision

| Layer | Chosen approach |
| --- | --- |
| User interface | Touch-first, local-first browser UI with SVG editing and a standalone build |
| Design and rules | Shared JavaScript project model, typed edits, revision checks, and deterministic constraint validation |
| Routing | Bounded A* with a spatial obstacle index, using the same engine offline and through MCP |
| Agent | Node provider adapter and streamed workbench progress. The model emits typed intent and the shared engine validates geometry and connectivity. |
| Native interchange | KiCad CLI and its native importers and exporters for conversion, ERC, DRC, SVG, STEP, and IPC-2581 |
| Automation | Node output jobs, directory watcher, MCP, immutable revision records, and release manifests |

A 35-run benchmark of a five-connection example with a keepout and per-net rules measured approximately 8 ms median and 13 ms at the 95th percentile in this environment. This is a small-board benchmark. Reuse KiCad's native engines for formats and specialized outputs, and keep the offline editor and routing engine in shared JavaScript for this release. Profile dense boards, zone geometry, and multi-layer routing before selecting a Rust or WASM implementation. Use the existing typed edit and constraint boundary for any future geometry engine.

## Remaining Altium parity

The [parity roadmap](parity-roadmap.md) and [automation coverage](automation-and-mcp.md) track the larger scope. Outstanding areas include complete Altium project, schematic, and library import, editable high-fidelity round trips, other vendor formats, two-way ECAD/MCAD collaboration, managed components and supplier pricing, PLM/ERP, approvals, advanced stackups and rules, signal and power integrity, and mixed-signal or firmware co-simulation.

## References

- [Altium design interchange and Import Wizard](https://www.altium.com/documentation/altium-designer/design-tools-interfacing)
- [KiCad 10 command-line interface](https://docs.kicad.org/10.0/en/cli/cli.html)
- [KiCad PCB Editor and board import](https://docs.kicad.org/master/en/pcbnew/pcbnew.html)
- [IEC 60664-1 insulation coordination](https://webstore.iec.ch/en/publication/59671)
- [IPC standards](https://www.ipc.org/ipc-standards)
